//! Asset blobs — images dropped on a drawing canvas, pasted into a markdown
//! note, or the bytes behind an imported PDF.
//!
//! Each asset is the raw byte payload of a file. The frontend stores
//! `mindstream-asset://<id>` URLs inside drawing records and
//! `asset:mindstream/<id>` URLs inside markdown bodies, then calls
//! `fetch_drawing_asset` to materialise those into blob URLs at render time.
//!
//! # Ownership and lifetime
//!
//! An asset's lifetime is driven by the `asset_refs` table — the set of notes
//! that reference it — and NOT by `owning_note_id`. That distinction is the
//! whole point of the design: until migration 26 the owning note cascaded the
//! blob away on delete, so an image pasted into two notes died with the first
//! one purged.
//!
//! `owning_note_id` survives as a nullable *creator anchor*. It still rides
//! the sync wire (`AssetPayload`), still decides `share_scope_id` inheritance,
//! and is re-pointed at a surviving referrer when the creator is purged — but
//! it never decides when bytes are freed.
//!
//! Reference bookkeeping differs by note kind, matching where the reference
//! actually lives:
//!   - **markdown / pdf** notes reference assets from their body text, so
//!     [`register_body_refs`] adds rows on save and the reconciliation sweep
//!     ([`sweep_unreferenced_markdown_assets_inner`]) is authoritative.
//!   - **ink** pages reference PDF assets in `yrs_state`; their page maps are
//!     collected on save/pull, including deleted pages retained for undo.
//!   - **freeform / ink** references remain additive. Reconciliation never
//!     frees their assets based only on the note body, preserving undo/history.
//!
//! # Deduplication
//!
//! Uploads are content-addressed on `content_hash` (sha256). Re-uploading
//! identical bytes reuses the existing row and just adds a reference, so an
//! import that sees the same attachment in fifty notes stores it once.
//!
//! The lookup key is `(share_scope_id, content_hash)`, never the hash alone:
//! reusing across scopes would let a vault-local blob be pulled into a shared
//! collection and pushed to that scope's recipients, which crosses an E2EE
//! boundary.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{AppError, AppResult};
use crate::notes::{self, CreateNote, Note, NoteKind};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetSummary {
    pub id: String,
    /// The note that created this asset. `None` once that note has been
    /// deleted while another note still references the blob — see the module
    /// docs; this is an anchor, not a lifetime.
    pub owning_note_id: Option<String>,
    pub mime_type: String,
    pub size: i64,
    pub created: String,
    pub modified: String,
    /// True once the asset's been pushed to the remote (i.e. has an
    /// `etebase_uid`). Mirrors the same field on `NoteSummary`.
    pub pushed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asset {
    #[serde(flatten)]
    pub summary: AssetSummary,
    /// Raw file bytes. JS receives this as a number array (Tauri's
    /// default Vec<u8> serialisation) and reassembles a `Blob` from it
    /// client-side.
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UploadAsset {
    pub owning_note_id: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImportPdfNote {
    pub title: Option<String>,
    pub parent_collection_id: Option<String>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImportInkPdfNote {
    pub title: Option<String>,
    pub parent_collection_id: Option<String>,
    pub bytes: Vec<u8>,
    pub asset_id: String,
    pub yrs_state: Vec<u8>,
}

pub fn import_ink_pdf_note_inner(conn: &Connection, input: ImportInkPdfNote) -> AppResult<Note> {
    if !input.asset_id.starts_with("asset_")
        || !crate::yrs_doc::ink_asset_ids(&input.yrs_state).contains(&input.asset_id)
    {
        return Err(AppError::InvalidArg(
            "Invalid PDF-backed ink document".into(),
        ));
    }
    let tx = conn.unchecked_transaction()?;
    let note = notes::create(
        &tx,
        CreateNote {
            title: input.title,
            body: Some(String::new()),
            parent_collection_id: input.parent_collection_id,
            note_kind: Some(NoteKind::Ink),
        },
    )?;
    if input.bytes.is_empty() {
        let asset = load_summary(&tx, &input.asset_id)?;
        let scope: Option<String> = tx.query_row(
            "SELECT share_scope_id FROM assets WHERE id = ?1",
            params![input.asset_id],
            |row| row.get(0),
        )?;
        if !matches!(asset.mime_type.as_str(), "application/pdf" | "image/jpeg")
            || scope != crate::sharing::note_scope(&tx, &note.summary.id)?
        {
            return Err(AppError::InvalidArg(
                "PDF source must be in the same share scope".into(),
            ));
        }
        add_ref(&tx, &input.asset_id, &note.summary.id)?;
    } else {
        store_with_id(
            &tx,
            &input.asset_id,
            UploadAsset {
                owning_note_id: note.summary.id.clone(),
                mime_type: "application/pdf".into(),
                bytes: input.bytes,
            },
        )?;
    }
    tx.execute(
        "UPDATE notes SET yrs_state = ?2 WHERE id = ?1",
        params![note.summary.id, input.yrs_state],
    )?;
    register_body_refs(&tx, &note.summary.id, "")?;
    let result = notes::load(&tx, &note.summary.id)?;
    tx.commit()?;
    Ok(result)
}

pub fn row_to_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssetSummary> {
    let etebase_uid: Option<String> = row.get("etebase_uid")?;
    Ok(AssetSummary {
        id: row.get("id")?,
        owning_note_id: row.get("owning_note_id")?,
        mime_type: row.get("mime_type")?,
        size: row.get("size")?,
        created: crate::time::column(row, "created")?,
        modified: crate::time::column(row, "modified")?,
        pushed: etebase_uid.is_some(),
    })
}

pub use crate::asset_hash::content_hash;

/// Outcome of a content-addressed store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAsset {
    /// The id to embed in the note body — freshly minted, or the existing
    /// row's if the bytes were already stored.
    pub id: String,
    /// True when no new blob was written. Import surfaces this as a count so
    /// the user can see how much a vault of repeated images saved.
    pub deduplicated: bool,
}

/// Store `bytes` on behalf of `note_id` and return the asset id to embed in
/// that note's body.
///
/// Content-addressed: if an asset with identical bytes already exists **in
/// the same share scope**, its id comes back and only a reference row is
/// added. So a vault where the same image appears in fifty notes holds one
/// blob and fifty rows in `asset_refs`.
pub fn store_deduped(
    conn: &Connection,
    note_id: &str,
    mime_type: &str,
    bytes: &[u8],
) -> AppResult<StoredAsset> {
    crate::sharing::ensure_note_writable(conn, note_id)?;
    require_note(conn, note_id)?;

    // Inherit the owning note's share scope so an image dropped into a shared
    // note is routed into that scope's asset collection (and pulled by
    // recipients) rather than the vault.
    let share_scope_id = crate::sharing::note_scope(conn, note_id)?;
    let hash = content_hash(bytes);

    // Scope-local dedup only. Matching on the hash alone would let a
    // vault-local blob be adopted into a shared scope (and pushed to that
    // scope's recipients), or a shared blob be reused vault-side — either
    // direction crosses the E2EE boundary the scopes exist to draw.
    let existing: Option<String> = match &share_scope_id {
        Some(scope) => conn
            .query_row(
                "SELECT id FROM assets
                 WHERE share_scope_id = ?1 AND content_hash = ?2
                 LIMIT 1",
                params![scope, hash],
                |r| r.get(0),
            )
            .optional()?,
        None => conn
            .query_row(
                "SELECT id FROM assets
                 WHERE share_scope_id IS NULL AND content_hash = ?1
                 LIMIT 1",
                params![hash],
                |r| r.get(0),
            )
            .optional()?,
    };

    if let Some(asset_id) = existing {
        add_ref(conn, &asset_id, note_id)?;
        return Ok(StoredAsset {
            id: asset_id,
            deduplicated: true,
        });
    }

    let id = format!("asset_{}", uuid::Uuid::new_v4());
    insert_asset(conn, &id, note_id, mime_type, bytes, &hash, share_scope_id)?;
    Ok(StoredAsset {
        id,
        deduplicated: false,
    })
}

pub fn upload(conn: &Connection, input: UploadAsset) -> AppResult<Asset> {
    let stored = store_deduped(conn, &input.owning_note_id, &input.mime_type, &input.bytes)?;
    load(conn, &stored.id)
}

/// Insert an asset under a caller-chosen id, skipping dedup.
///
/// Used where the id is baked into the note body *before* the bytes land —
/// [`import_pdf_note_inner`] writes `{"pdfAssetId": …}` first — so returning a
/// different (deduped) id would leave the body pointing at nothing. Callers
/// that can accept any id should use [`store_deduped`] instead.
pub fn upload_with_id(conn: &Connection, id: String, input: UploadAsset) -> AppResult<Asset> {
    store_with_id(conn, &id, input)?;
    load(conn, &id)
}

pub fn store_with_id(conn: &Connection, id: &str, input: UploadAsset) -> AppResult<()> {
    crate::sharing::ensure_note_writable(conn, &input.owning_note_id)?;
    require_note(conn, &input.owning_note_id)?;
    let share_scope_id = crate::sharing::note_scope(conn, &input.owning_note_id)?;
    let hash = content_hash(&input.bytes);
    insert_asset(
        conn,
        id,
        &input.owning_note_id,
        &input.mime_type,
        &input.bytes,
        &hash,
        share_scope_id,
    )
}

/// Confirm the note exists before an FK write.
///
/// The constraint would surface as a generic SQLite error otherwise; a
/// targeted NotFound gives the JS side something useful to relay if the user
/// trashes the note between the drop and the upload landing.
pub fn require_note(conn: &Connection, note_id: &str) -> AppResult<()> {
    let exists: bool = conn
        .query_row(
            "SELECT 1 FROM notes WHERE id = ?1",
            params![note_id],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    if !exists {
        return Err(AppError::NotFound(format!("note {note_id} (asset upload)")));
    }
    Ok(())
}

pub fn insert_asset(
    conn: &Connection,
    id: &str,
    note_id: &str,
    mime_type: &str,
    bytes: &[u8],
    content_hash: &str,
    share_scope_id: Option<String>,
) -> AppResult<()> {
    let now = crate::time::now_ms();
    conn.execute(
        "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size,
                            created, modified, share_scope_id, content_hash)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8)",
        params![
            id,
            note_id,
            mime_type,
            bytes,
            bytes.len() as i64,
            now,
            share_scope_id,
            content_hash,
        ],
    )?;
    add_ref(conn, id, note_id)?;
    Ok(())
}

/// Record that `note_id` references `asset_id`. Idempotent.
pub fn add_ref(conn: &Connection, asset_id: &str, note_id: &str) -> AppResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO asset_refs(asset_id, note_id) VALUES (?1, ?2)",
        params![asset_id, note_id],
    )?;
    Ok(())
}

/// Add reference rows for every asset `body` mentions.
///
/// Purely additive, and deliberately so: this runs on every note save, where
/// the authoritative alternative — also diffing the note's history snapshots
/// — would mean decompressing every version on every save. Stale rows are
/// cleaned up by the reconciliation sweep, which is also the only place
/// assets are actually deleted, so an over-broad ref set costs nothing but a
/// row.
///
/// Ids referencing assets that don't exist (a body pasted in from another
/// vault) are skipped rather than failing the save.
pub fn register_body_refs(conn: &Connection, note_id: &str, body: &str) -> AppResult<()> {
    let mut counts = HashMap::new();
    count_asset_refs(body, &mut counts);
    let state: Option<Vec<u8>> = conn
        .query_row(
            "SELECT yrs_state FROM notes WHERE id = ?1 AND note_kind IN ('ink', 'pdf')",
            params![note_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    if let Some(state) = &state {
        for id in crate::yrs_doc::ink_asset_ids(state) {
            counts.entry(id).or_insert(1);
        }
        let signature = crate::yrs_doc::ink_background_signature(state);
        conn.execute("UPDATE notes SET pdf_text = NULL, pdf_text_signature = NULL WHERE id = ?1 AND note_kind = 'ink' AND COALESCE(pdf_text_signature, '') != ?2", params![note_id, signature])?;
    }
    for asset_id in counts.keys() {
        let exists: bool = conn
            .query_row(
                "SELECT 1 FROM assets WHERE id = ?1",
                params![asset_id],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        if exists {
            add_ref(conn, asset_id, note_id)?;
        }
    }
    Ok(())
}

/// Rewrite stale asset ids from another scope to the matching blob in this
/// note's current scope. An editor can stay open while its note moves across a
/// share boundary, then save the pre-move Yjs document. Scope moves record
/// per-note redirects so that late save resolves to the blob's current id.
pub fn normalize_asset_ids_for_note(
    conn: &Connection,
    note_id: &str,
    body: &str,
    state: Option<&[u8]>,
) -> AppResult<(String, Option<Vec<u8>>)> {
    let aliases: Vec<(String, String)> = {
        let mut remaps = conn
            .prepare("SELECT old_asset_id, new_asset_id FROM asset_id_remaps WHERE note_id = ?1")?;
        let rows = remaps.query_map(params![note_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut body = body.to_string();
    let mut state = state.map(ToOwned::to_owned);
    for (old_id, new_id) in aliases {
        body = body.replace(&old_id, &new_id);
        if let Some(bytes) = state.as_mut() {
            *bytes = crate::yrs_doc::replace_asset_id(bytes, &old_id, &new_id);
        }
    }
    Ok((body, state))
}

/// Drop `note_id`'s claim on every asset and delete the ones nothing else
/// references. Returns how many blobs were freed.
///
/// Called from [`crate::notes::purge`] *before* the note row goes, which is
/// the only point where the note's references and its assets' `etebase_uid`s
/// are both still readable. Assets that survive because another note
/// references them get their `owning_note_id` re-pointed at one of those
/// survivors, so the anchor the sync payload needs stays valid.
pub fn release_note_assets(conn: &Connection, note_id: &str) -> AppResult<usize> {
    // Candidates: anything this note referenced, plus anything it created.
    // The second half matters for freeform / ink notes, whose references live
    // in `yrs_state` where only the upload-time ref row records them.
    let candidates: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT asset_id FROM asset_refs WHERE note_id = ?1
             UNION
             SELECT id FROM assets WHERE owning_note_id = ?1",
        )?;
        let rows = stmt.query_map(params![note_id], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    if candidates.is_empty() {
        return Ok(0);
    }

    conn.execute(
        "DELETE FROM asset_refs WHERE note_id = ?1",
        params![note_id],
    )?;

    let mut removed = 0usize;
    for asset_id in candidates {
        let survivor: Option<String> = conn
            .query_row(
                "SELECT note_id FROM asset_refs WHERE asset_id = ?1 LIMIT 1",
                params![asset_id],
                |r| r.get(0),
            )
            .optional()?;
        match survivor {
            // Still referenced. Re-anchor if we were the creator so the sync
            // payload keeps a live owning_note_id.
            Some(other_note) => {
                let now = crate::time::now_ms();
                conn.execute(
                    "UPDATE assets
                     SET owning_note_id = ?1, modified = ?4, dirty = 1
                     WHERE id = ?2 AND owning_note_id = ?3",
                    params![other_note, asset_id, note_id, now],
                )?;
            }
            None => removed += delete_asset(conn, &asset_id)?,
        }
    }
    Ok(removed)
}

/// Whether a note of space `scope` (trashed ones included) references
/// `asset_id` from what it holds *now*: its rendered body or the live part of
/// its CRDT. History does not count. It is local to each device, so letting it
/// veto a delete would bring a deliberately removed image back from whichever
/// device still had an old version of the note.
///
/// A pull asks this before applying a remote asset delete. The device that
/// sent the delete decided from its own copy of the note, which may have been
/// stale; an asset this device still draws must outlive that decision.
pub fn live_note_references_asset(
    conn: &Connection,
    asset_id: &str,
    scope: Option<&str>,
) -> AppResult<bool> {
    Ok(live_note_referencing_asset(conn, asset_id, scope)?.is_some())
}

/// The id of a note that [`live_note_references_asset`] would count, if any.
pub fn live_note_referencing_asset(
    conn: &Connection,
    asset_id: &str,
    scope: Option<&str>,
) -> AppResult<Option<String>> {
    // instr() narrows the scan to rows whose bytes mention the id at all;
    // only those get their CRDT decoded to tell live from deleted content.
    let mut stmt = conn.prepare(
        "SELECT id, body, yrs_state FROM notes
         WHERE share_scope_id IS ?2 AND claim = 'home'
           AND (instr(body, ?1) > 0 OR instr(yrs_state, CAST(?1 AS BLOB)) > 0)",
    )?;
    let rows = stmt.query_map(params![asset_id, scope], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<Vec<u8>>>(2)?,
        ))
    })?;
    for row in rows {
        let (id, body, state) = row?;
        if body.contains(asset_id) {
            return Ok(Some(id));
        }
        if let Some(state) = state {
            if crate::yrs_doc::live_strings(&state).contains(asset_id) {
                return Ok(Some(id));
            }
        }
    }
    Ok(None)
}

/// Delete one asset row, queueing a server-side delete first if it had been
/// pushed. Returns 1 if a row went away.
pub fn delete_asset(conn: &Connection, asset_id: &str) -> AppResult<usize> {
    let etebase_uid: Option<String> = conn
        .query_row(
            "SELECT etebase_uid FROM assets WHERE id = ?1",
            params![asset_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten();
    if let Some(uid) = etebase_uid {
        crate::tombstones::queue_tombstone(conn, "asset", &uid)?;
    }
    Ok(conn.execute("DELETE FROM assets WHERE id = ?1", params![asset_id])?)
}

pub fn import_pdf_note_inner(conn: &Connection, input: ImportPdfNote) -> AppResult<Note> {
    if input.bytes.is_empty() {
        return Err(AppError::InvalidArg("PDF file is empty".into()));
    }

    let asset_id = format!("asset_{}", uuid::Uuid::new_v4());
    let body = json!({ "pdfAssetId": asset_id }).to_string();
    let note = notes::create(
        conn,
        CreateNote {
            title: input.title,
            body: Some(body),
            parent_collection_id: input.parent_collection_id,
            note_kind: Some(NoteKind::Pdf),
        },
    )?;

    store_with_id(
        conn,
        &asset_id,
        UploadAsset {
            owning_note_id: note.summary.id.clone(),
            mime_type: "application/pdf".into(),
            bytes: input.bytes,
        },
    )?;

    Ok(note)
}

pub fn load(conn: &Connection, id: &str) -> AppResult<Asset> {
    let mut stmt = conn.prepare(
        "SELECT id, owning_note_id, mime_type, bytes, size,
                created, modified, etebase_uid
         FROM assets WHERE id = ?1",
    )?;
    let row_data = stmt
        .query_row(params![id], |row| {
            let summary = row_to_summary(row)?;
            let bytes: Vec<u8> = row.get("bytes")?;
            Ok((summary, bytes))
        })
        .optional()?;

    match row_data {
        Some((summary, bytes)) => Ok(Asset { summary, bytes }),
        None => Err(AppError::NotFound(format!("asset {id}"))),
    }
}

pub fn load_summary(conn: &Connection, id: &str) -> AppResult<AssetSummary> {
    conn.query_row(
        "SELECT id, owning_note_id, mime_type, size, created, modified, etebase_uid
         FROM assets WHERE id = ?1",
        params![id],
        row_to_summary,
    )
    .optional()?
    .ok_or_else(|| AppError::NotFound(format!("asset {id}")))
}

pub fn asset_url_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| match Regex::new(r"asset:mindstream/([A-Za-z0-9_-]+)") {
        Ok(re) => Some(re),
        Err(err) => {
            log::error!("[assets] invalid asset URL regex: {err}");
            None
        }
    })
    .as_ref()
}

pub fn count_asset_refs(body: &str, counts: &mut HashMap<String, usize>) {
    if let Some(re) = asset_url_re() {
        for captures in re.captures_iter(body) {
            if let Some(id) = captures.get(1) {
                *counts.entry(id.as_str().to_string()).or_default() += 1;
            }
        }
    }
    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(id) = parsed.get("pdfAssetId").and_then(|v| v.as_str()) {
            *counts.entry(id.to_string()).or_default() += 1;
        }
    }
}

/// Cheap byte check before decoding a Yjs state, so a sweep over every note
/// only decodes the ones that can hold an asset. Yjs stores strings as raw
/// UTF-8, and the editor keeps an asset link in one atomic value (an image
/// node's `src`, a link mark's `href`), never split across typed characters,
/// so a state without this needle in its bytes has no live link.
fn mentions_asset_url(state: &[u8]) -> bool {
    const NEEDLE: &[u8] = b"asset:mindstream/";
    state.windows(NEEDLE.len()).any(|window| window == NEEDLE)
}

pub fn asset_reference_counts(
    conn: &Connection,
    note_id: &str,
) -> AppResult<HashMap<String, usize>> {
    let mut counts = HashMap::new();
    let current: Option<(NoteKind, String, Option<Vec<u8>>)> = conn
        .query_row(
            "SELECT note_kind, body, yrs_state FROM notes WHERE id = ?1",
            params![note_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((note_kind, body, state)) = current else {
        return Ok(counts);
    };
    count_asset_refs(&body, &mut counts);

    if !note_kind.is_markdown() {
        return Ok(counts);
    }

    // The rendered body can lag the CRDT: a pull keeps whichever device's
    // rendering it trusts while the Yjs state merges. The editor draws from
    // the CRDT, so an image only the CRDT still holds is in use. Freeing it
    // on the strength of a stale body is how a device sends a delete for an
    // image every other device is still showing.
    if let Some(state) = state.as_deref().filter(|s| mentions_asset_url(s)) {
        count_asset_refs(&crate::yrs_doc::live_strings(state), &mut counts);
    }

    let mut stmt = conn.prepare(
        "SELECT body FROM note_versions
         WHERE note_id = ?1 AND note_kind = 'markdown'",
    )?;
    let rows = stmt.query_map(params![note_id], |r| r.get::<_, Vec<u8>>(0))?;
    for row in rows {
        let snapshot = crate::history::decompress_snapshot(&row?)?;
        count_asset_refs(&snapshot, &mut counts);
    }
    Ok(counts)
}

/// Rebuild one markdown note's reference rows from its body, live CRDT and
/// history, then delete any asset that ends up referenced by nothing at all.
///
/// This is the authoritative half of the bookkeeping — [`register_body_refs`]
/// only ever adds rows, so a note whose image the user deleted keeps a stale
/// ref until this runs.
///
/// Non-markdown notes are skipped entirely, and that is load-bearing: a
/// freeform or ink note references its assets from `yrs_state`, not from
/// `body`, so reconciling it from text would drop every ref and free blobs the
/// canvas is still drawing.
pub fn purge_unreferenced_markdown_assets(conn: &Connection, note_id: &str) -> AppResult<usize> {
    let rebuilt = rebuild_markdown_refs(conn, note_id)?;
    delete_if_unreferenced(conn, rebuilt.released)
}

struct Rebuilt {
    released: Vec<String>,
    /// The note links an asset this device doesn't hold yet, so it has no row
    /// for it until a rebuild after the asset arrives.
    waits_for_asset: bool,
}

/// Rebuild one markdown note's `asset_refs` rows and return the assets that
/// lost their claim from it: rows it referenced before but not now, and rows
/// it created that it does not reference. A no-op for other kinds.
fn rebuild_markdown_refs(conn: &Connection, note_id: &str) -> AppResult<Rebuilt> {
    let note_kind: Option<NoteKind> = conn
        .query_row(
            "SELECT note_kind FROM notes WHERE id = ?1",
            params![note_id],
            |r| r.get(0),
        )
        .optional()?;
    if note_kind != Some(NoteKind::Markdown) {
        return Ok(Rebuilt {
            released: Vec::new(),
            waits_for_asset: false,
        });
    }

    // Assets this note referenced before the rebuild. Anything that drops off
    // the list is a deletion candidate, but only once no OTHER note claims it
    // — which is the whole reason `asset_refs` exists.
    let previous: Vec<String> = {
        let mut stmt = conn.prepare("SELECT asset_id FROM asset_refs WHERE note_id = ?1")?;
        let rows = stmt.query_map(params![note_id], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };

    let refs = asset_reference_counts(conn, note_id)?;
    conn.execute(
        "DELETE FROM asset_refs WHERE note_id = ?1",
        params![note_id],
    )?;
    let mut waits_for_asset = false;
    for asset_id in refs.keys() {
        // INSERT OR IGNORE tolerates ids that point at assets which no longer
        // exist (a body pasted in from another vault); the FK would otherwise
        // fail the whole sweep over one dead link.
        let exists: bool = conn
            .query_row(
                "SELECT 1 FROM assets WHERE id = ?1",
                params![asset_id],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        if exists {
            add_ref(conn, asset_id, note_id)?;
        } else {
            waits_for_asset = true;
        }
    }

    // Candidates: rows this note just released, plus rows it created that
    // never had a body reference at all.
    let mut candidates: Vec<String> = previous
        .into_iter()
        .filter(|id| !refs.contains_key(id))
        .collect();
    {
        let mut stmt = conn.prepare("SELECT id FROM assets WHERE owning_note_id = ?1")?;
        let rows = stmt.query_map(params![note_id], |r| r.get::<_, String>(0))?;
        for row in rows {
            let id = row?;
            if !refs.contains_key(&id) && !candidates.contains(&id) {
                candidates.push(id);
            }
        }
    }
    Ok(Rebuilt {
        released: candidates,
        waits_for_asset,
    })
}

/// Delete each candidate that no `asset_refs` row claims any more.
fn delete_if_unreferenced(conn: &Connection, candidates: Vec<String>) -> AppResult<usize> {
    let mut removed = 0usize;
    for asset_id in candidates {
        let still_referenced: bool = conn
            .query_row(
                "SELECT 1 FROM asset_refs WHERE asset_id = ?1 LIMIT 1",
                params![asset_id],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        if still_referenced {
            continue;
        }
        removed += delete_asset(conn, &asset_id)?;
    }
    Ok(removed)
}

/// Reconcile the references of markdown notes changed since the last sweep,
/// then free whatever nothing points at any more. Runs from the
/// history-retention pass. Migration 37's triggers fill the queue it reads.
pub fn sweep_unreferenced_markdown_assets_inner(conn: &Connection) -> AppResult<usize> {
    // One commit for the whole pass: each one is slow on the browser's OPFS.
    let tx = conn.unchecked_transaction()?;
    let removed = sweep_queued(&tx)?;
    tx.commit()?;
    Ok(removed)
}

fn sweep_queued(conn: &Connection) -> AppResult<usize> {
    let has_assets: bool =
        conn.query_row("SELECT EXISTS(SELECT 1 FROM assets)", [], |r| r.get(0))?;
    // Nothing to free. The queue stays: a queued note may link an asset that
    // has yet to arrive, and its row is only written by a later rebuild.
    if !has_assets {
        return Ok(0);
    }

    // Two phases: every queued note's refs first, deletions after. Deleting
    // per note would let an early note free an asset a later note still
    // claims, before that later note's rows were rebuilt (a reference only its
    // CRDT holds has no row until then).
    let mut sweep = Sweep::default();
    let mut candidates = Vec::new();
    for note_id in query_ids(conn, "SELECT note_id FROM asset_sweep_notes")? {
        candidates.extend(sweep.rebuild(conn, note_id)?);
    }
    candidates.extend(query_ids(conn, "SELECT asset_id FROM asset_sweep_assets")?);
    // Assets orphaned by a path that never ran release_note_assets, notably
    // a folder delete, where SQLite cascades the notes away and the FK just
    // nulls `owning_note_id`.
    candidates.extend(query_ids(
        conn,
        "SELECT a.id FROM assets a
         WHERE a.owning_note_id IS NULL
           AND NOT EXISTS (SELECT 1 FROM asset_refs r WHERE r.asset_id = a.id)",
    )?);
    let removed = sweep.delete_unclaimed(conn, candidates)?;

    clear_sweep_queue(conn)?;
    for note_id in &sweep.waiting {
        conn.execute(
            "INSERT INTO asset_sweep_notes (note_id) VALUES (?1)",
            params![note_id],
        )?;
    }
    Ok(removed)
}

#[derive(Default)]
struct Sweep {
    rebuilt: HashSet<String>,
    /// Notes to revisit next sweep, when the assets they link may be here.
    waiting: Vec<String>,
}

impl Sweep {
    fn rebuild(&mut self, conn: &Connection, note_id: String) -> AppResult<Vec<String>> {
        let rebuilt = rebuild_markdown_refs(conn, &note_id)?;
        if rebuilt.waits_for_asset {
            self.waiting.push(note_id.clone());
        }
        self.rebuilt.insert(note_id);
        Ok(rebuilt.released)
    }

    /// Delete each candidate that nothing claims. Unqueued notes were not
    /// rebuilt, and one can show an asset without a row for it. So before
    /// freeing, every other markdown note that links an unclaimed id is
    /// rebuilt, one pass over the vault per round, and the check repeats.
    fn delete_unclaimed(&mut self, conn: &Connection, candidates: Vec<String>) -> AppResult<usize> {
        let mut removed = 0usize;
        let mut candidates: HashSet<String> = candidates.into_iter().collect();
        while !candidates.is_empty() {
            let mut unclaimed = HashSet::new();
            for asset_id in candidates.drain() {
                if asset_exists(conn, &asset_id)? && !is_referenced(conn, &asset_id)? {
                    unclaimed.insert(asset_id);
                }
            }
            if unclaimed.is_empty() {
                break;
            }
            for note_id in self.unrebuilt_notes_linking(conn, &unclaimed)? {
                candidates.extend(self.rebuild(conn, note_id)?);
            }
            for asset_id in unclaimed {
                if !is_referenced(conn, &asset_id)? {
                    removed += delete_asset(conn, &asset_id)?;
                }
            }
        }
        Ok(removed)
    }

    fn unrebuilt_notes_linking(
        &self,
        conn: &Connection,
        ids: &HashSet<String>,
    ) -> AppResult<Vec<String>> {
        let mut stmt = conn.prepare(
            "SELECT id, body, yrs_state FROM notes
             WHERE note_kind = 'markdown'
               AND (instr(body, 'asset:mindstream/') > 0
                    OR instr(yrs_state, CAST('asset:mindstream/' AS BLOB)) > 0)",
        )?;
        let longest = ids.iter().map(String::len).max().unwrap_or(0);
        let mut rows = stmt.query([])?;
        let mut notes = Vec::new();
        while let Some(row) = rows.next()? {
            let note_id: String = row.get(0)?;
            if self.rebuilt.contains(&note_id) {
                continue;
            }
            let body: String = row.get(1)?;
            let state: Option<Vec<u8>> = row.get(2)?;
            if links_any(body.as_bytes(), ids, longest)
                || state.is_some_and(|s| links_any(&s, ids, longest))
            {
                notes.push(note_id);
            }
        }
        Ok(notes)
    }
}

/// Whether `bytes` hold an asset link to one of `ids`. Works on a Yjs state
/// too, for the reason `mentions_asset_url` gives.
fn links_any(bytes: &[u8], ids: &HashSet<String>, longest_id: usize) -> bool {
    const NEEDLE: &[u8] = b"asset:mindstream/";
    let mut rest = bytes;
    while let Some(at) = rest.windows(NEEDLE.len()).position(|w| w == NEEDLE) {
        rest = &rest[at + NEEDLE.len()..];
        let len = rest
            .iter()
            .take(longest_id)
            .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_' || **b == b'-')
            .count();
        // Any prefix: in a Yjs state the byte after the URL can extend the run.
        // A false match only costs a rebuild.
        if (1..=len).any(|end| std::str::from_utf8(&rest[..end]).is_ok_and(|id| ids.contains(id))) {
            return true;
        }
    }
    false
}

fn asset_exists(conn: &Connection, asset_id: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM assets WHERE id = ?1)",
        params![asset_id],
        |r| r.get(0),
    )?)
}

fn is_referenced(conn: &Connection, asset_id: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM asset_refs WHERE asset_id = ?1)",
        params![asset_id],
        |r| r.get(0),
    )?)
}

fn query_ids(conn: &Connection, sql: &str) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn clear_sweep_queue(conn: &Connection) -> AppResult<()> {
    // The WHERE clauses keep an empty queue from writing anything: a bare
    // DELETE rewrites the table even when it holds no rows.
    conn.execute_batch(
        "DELETE FROM asset_sweep_notes WHERE note_id IS NOT NULL;
         DELETE FROM asset_sweep_assets WHERE asset_id IS NOT NULL;",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_found_when_a_yjs_byte_after_it_reads_as_an_id_character() {
        // A Yjs state stores the URL length-prefixed; the next byte can be
        // anything, such as a block count of 48, which is ASCII '0'.
        let ids = HashSet::from(["asset_x".to_string()]);
        assert!(links_any(b"\x15asset:mindstream/asset_x0\x01", &ids, 7));
    }
}
