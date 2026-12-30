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
//! the sync wire (`AssetPayload`), still decides `space_id` inheritance,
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
//! # Spaces
//!
//! An attachment is keyed by its space and its id, and its id never changes.
//! A note finds an attachment in its own space only ([`load_for_note`]). A
//! note moved to another space takes a copy of every attachment it shows
//! there, under the same id ([`crate::sharing::carry_attachment`]), so
//! nothing in the note, its editor state or its history is rewritten. The
//! same id in two spaces is two rows and two server items, each encrypted for
//! its own space. A note that names an id its space does not have shows
//! nothing: what one space holds reaches another only with a note that shows
//! it and came from there.
//!
//! # Deduplication
//!
//! Uploads are content-addressed on `content_hash` (sha256). Re-uploading
//! identical bytes reuses the existing row and just adds a reference, so an
//! import that sees the same attachment in fifty notes stores it once.
//!
//! The lookup key is `(space_id, content_hash)`, never the hash alone:
//! reusing across scopes would let a vault-local blob be pulled into a shared
//! collection and pushed to that scope's recipients, which crosses an E2EE
//! boundary.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use memchr::memmem;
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
    /// True while the asset has an item in its space. Mirrors the same field
    /// on `NoteSummary`.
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
    /// Left out of the JSON when the file comes beside it, see
    /// `vault_api::dispatch_with_file`.
    #[serde(default)]
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImportPdfNote {
    pub title: Option<String>,
    pub parent_collection_id: Option<String>,
    /// As in [`UploadAsset`].
    #[serde(default)]
    pub bytes: Vec<u8>,
    #[serde(default)]
    pub tags: Vec<String>,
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
            tags: Vec::new(),
            plugin_data: None,
            folio: false,
        },
    )?;
    if input.bytes.is_empty() {
        let asset =
            load_summary_for_note(&tx, &note.summary.id, &input.asset_id).map_err(|_| {
                AppError::InvalidArg("PDF source must be in the same share scope".into())
            })?;
        if !matches!(asset.mime_type.as_str(), "application/pdf" | "image/jpeg") {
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
    Ok(AssetSummary {
        id: row.get("id")?,
        owning_note_id: row.get("owning_note_id")?,
        mime_type: row.get("mime_type")?,
        size: row.get("size")?,
        created: crate::time::column(row, "created")?,
        modified: crate::time::column(row, "modified")?,
        pushed: row.get("pushed")?,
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
    let scope = crate::sharing::note_scope(conn, note_id)?;
    let hash = content_hash(bytes);

    // Scope-local dedup only. Matching on the hash alone would let a
    // vault-local blob be adopted into a shared scope (and pushed to that
    // scope's recipients), or a shared blob be reused vault-side — either
    // direction crosses the E2EE boundary the scopes exist to draw.
    let existing = crate::sharing::find_asset_in_scope(conn, scope.as_deref(), &hash)?;

    if let Some(asset_id) = existing {
        add_ref(conn, &asset_id, note_id)?;
        return Ok(StoredAsset {
            id: asset_id,
            deduplicated: true,
        });
    }

    let id = format!("asset_{}", uuid::Uuid::new_v4());
    insert_asset(conn, &id, note_id, mime_type, bytes, &hash, scope)?;
    Ok(StoredAsset {
        id,
        deduplicated: false,
    })
}

pub fn upload(conn: &Connection, input: UploadAsset) -> AppResult<Asset> {
    let stored = store_deduped(conn, &input.owning_note_id, &input.mime_type, &input.bytes)?;
    load_for_note(conn, &input.owning_note_id, &stored.id)
}

/// Insert an asset under a caller-chosen id, skipping dedup.
///
/// Used where the id is baked into the note body *before* the bytes land —
/// [`import_pdf_note_inner`] writes `{"pdfAssetId": …}` first — so returning a
/// different (deduped) id would leave the body pointing at nothing. Callers
/// that can accept any id should use [`store_deduped`] instead.
pub fn upload_with_id(conn: &Connection, id: String, input: UploadAsset) -> AppResult<Asset> {
    let note_id = input.owning_note_id.clone();
    store_with_id(conn, &id, input)?;
    load_for_note(conn, &note_id, &id)
}

pub fn store_with_id(conn: &Connection, id: &str, input: UploadAsset) -> AppResult<()> {
    crate::sharing::ensure_note_writable(conn, &input.owning_note_id)?;
    require_note(conn, &input.owning_note_id)?;
    let scope = crate::sharing::note_scope(conn, &input.owning_note_id)?;
    let hash = content_hash(&input.bytes);
    insert_asset(
        conn,
        id,
        &input.owning_note_id,
        &input.mime_type,
        &input.bytes,
        &hash,
        scope,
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
    scope: Option<String>,
) -> AppResult<()> {
    let now = crate::time::now_ms();
    conn.execute(
        "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size,
                            created, modified, space_id, content_hash)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8)",
        params![
            id,
            note_id,
            mime_type,
            bytes,
            bytes.len() as i64,
            now,
            crate::spaces::id(scope.as_deref()),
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
/// — would mean decompressing every version on every save. The
/// reconciliation sweep cleans up a Markdown note's stale rows; a drawing's,
/// ink's or PDF's stay until the note goes, as the images it owns do.
///
/// A drawing, ink or PDF note names its attachments in its state, which
/// [`shown_in`] reads, whether the note was saved here or pulled.
///
/// Ids the note's space has no attachment for (a body pasted in from another
/// vault or another space) are skipped rather than failing the save.
pub fn register_body_refs(conn: &Connection, note_id: &str, body: &str) -> AppResult<()> {
    let mut counts = HashMap::new();
    count_asset_refs(body, &mut counts);
    let state: Option<Vec<u8>> = conn
        .query_row(
            "SELECT yrs_state FROM notes
              WHERE id = ?1 AND note_kind IN ('ink', 'pdf', 'freeform')",
            params![note_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    if let Some(state) = &state {
        for id in shown_in("", Some(state)) {
            counts.entry(id).or_insert(1);
        }
        let signature = crate::yrs_doc::ink_background_signature(state);
        conn.execute("UPDATE notes SET pdf_text = NULL, pdf_text_signature = NULL WHERE id = ?1 AND note_kind = 'ink' AND COALESCE(pdf_text_signature, '') != ?2", params![note_id, signature])?;
    }
    for asset_id in counts.keys() {
        if note_space_has(conn, note_id, asset_id)? {
            add_ref(conn, asset_id, note_id)?;
        }
    }
    Ok(())
}

/// Whether the space of the note `note_id` has the attachment `asset_id`.
fn note_space_has(conn: &Connection, note_id: &str, asset_id: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM assets a JOIN notes n ON n.space_id = a.space_id
                        WHERE n.id = ?1 AND a.id = ?2)",
        params![note_id, asset_id],
        |r| r.get(0),
    )?)
}

/// Drop `note_id`'s claim on every asset and delete the ones nothing else
/// references, see [`Release`]. Returns how many blobs were freed.
pub fn release_note_assets(conn: &Connection, note_id: &str) -> AppResult<usize> {
    Release::of([note_id]).note(conn, note_id)
}

/// Give each attachment whose note is gone to a note of its space that shows
/// it, and mark it to send. Only a note deleted here leaves its attachments to
/// another ([`Release`]). One deleted elsewhere, by a device that did not have
/// the attachment yet, leaves them to nobody, and without a note an attachment
/// neither goes up nor is taken from the server. Every device picks the same.
/// One that only a note's history still shows stays as it is.
pub fn adopt_ownerless(conn: &Connection) -> AppResult<()> {
    let heirs: Vec<(String, String, String)> = {
        let mut stmt = conn.prepare(&format!(
            "SELECT a.space_id, a.id, n.id
               FROM assets a JOIN asset_refs r ON r.asset_id = a.id
               JOIN notes n ON n.id = r.note_id AND n.space_id = a.space_id
              WHERE a.owning_note_id IS NULL AND n.claim = 'home' AND NOT {}
              ORDER BY 1, 2, 3",
            crate::spaces::read_only_sql("a.space_id")
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (space, asset, note) in heirs {
        if shown_by(conn, &note)?.contains(&asset) {
            conn.execute(
                "UPDATE assets SET rev = rev + 1, owning_note_id = ?3
                  WHERE space_id = ?1 AND id = ?2 AND owning_note_id IS NULL",
                params![space, asset, note],
            )?;
        }
    }
    Ok(())
}

/// Notes that all go for good in one transaction, and with them the
/// attachments only they show. The vault is read at most once for all of
/// them, to find the notes that show one without a reference row.
pub struct Release {
    leaving: HashSet<String>,
    mentions: HashMap<String, Mentions>,
}

impl Release {
    pub fn of<'a>(notes: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            leaving: notes.into_iter().map(str::to_string).collect(),
            mentions: HashMap::new(),
        }
    }

    /// Drop the claim of `note_id`, one of the notes this is of, on every
    /// asset and delete the ones nothing else references. Returns how many
    /// blobs were freed.
    ///
    /// Called from [`crate::notes::purge`] *before* the note row goes, which
    /// is the only point where the note's references are still readable.
    /// Assets that survive because another note references them get their
    /// `owning_note_id` re-pointed at one of those survivors, so the anchor
    /// the sync payload needs stays valid.
    pub fn note(&mut self, conn: &Connection, note_id: &str) -> AppResult<usize> {
        let Some(space) = note_space(conn, note_id)? else {
            return Ok(0);
        };
        let candidates = held_by(conn, &space, &[note_id])?;
        if candidates.is_empty() {
            return Ok(0);
        }

        conn.execute(
            "DELETE FROM asset_refs WHERE note_id = ?1",
            params![note_id],
        )?;

        let mut removed = 0usize;
        for asset_id in &candidates {
            let survivor: Option<String> = conn
                .query_row(
                    "SELECT r.note_id FROM asset_refs r JOIN notes n ON n.id = r.note_id
                      WHERE r.asset_id = ?1 AND n.space_id = ?2 LIMIT 1",
                    params![asset_id, space],
                    |r| r.get(0),
                )
                .optional()?;
            // A note can show an asset without a row for it: a drawing saved
            // before drawings got rows, or a Markdown note whose state a pull
            // merged while its body stayed behind. It gets the row now.
            let survivor = match survivor {
                Some(other) => Some(other),
                None => {
                    let other = self.showing(conn, &space, asset_id, note_id, &candidates)?;
                    if let Some(other) = &other {
                        add_ref(conn, asset_id, other)?;
                    }
                    other
                }
            };
            match survivor {
                // Still referenced. Re-anchor if we were the creator so the sync
                // payload keeps a live owning_note_id.
                Some(other_note) => {
                    let now = crate::time::now_ms();
                    conn.execute(
                        "UPDATE assets
                         SET owning_note_id = ?1, modified = ?4
                         WHERE space_id = ?5 AND id = ?2 AND owning_note_id = ?3",
                        params![other_note, asset_id, note_id, now, space],
                    )?;
                }
                None => removed += delete_asset(conn, &space, asset_id)?,
            }
        }
        Ok(removed)
    }

    /// A note other than `note_id` that shows `asset_id`, one of the
    /// `candidates` of `note_id`. What the other notes hold is looked for in
    /// the same read.
    ///
    /// It may be one whose turn is still to come, which then passes the asset
    /// on or deletes it. Left out, the asset could go to a note in a folder
    /// that is deleted in between, and nothing would look after it.
    fn showing(
        &mut self,
        conn: &Connection,
        space: &str,
        asset_id: &str,
        note_id: &str,
        candidates: &[String],
    ) -> AppResult<Option<String>> {
        let known = self.mentions.get(space).filter(|m| m.covers(asset_id));
        if known.is_none() {
            let leaving: Vec<&str> = self.leaving.iter().map(String::as_str).collect();
            let mut wanted: HashSet<String> = candidates.iter().cloned().collect();
            wanted.extend(held_by(conn, space, &leaving)?);
            let read = Mentions::read(conn, space, wanted, false)?;
            self.mentions.insert(space.to_string(), read);
        }
        self.mentions[space].first_showing(conn, asset_id, |note| note == note_id)
    }
}

/// The attachments that `notes` of the space `space` hold: what they have a
/// reference row for, plus what they created. The second half matters for
/// freeform / ink notes, whose references live in `yrs_state` where only the
/// upload-time ref row records them.
fn held_by(conn: &Connection, space: &str, notes: &[&str]) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT asset_id FROM asset_refs WHERE note_id IN (SELECT value FROM json_each(?1))
         UNION
         SELECT id FROM assets
          WHERE owning_note_id IN (SELECT value FROM json_each(?1)) AND +space_id = ?2",
    )?;
    let notes = json!(notes).to_string();
    let rows = stmt.query_map(params![notes, space], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The drawings of each space, read once, and what they show
/// ([`shown_in`]). A drawing saved or pulled before drawings got reference
/// rows (`register_body_refs`) has none for what it shows.
#[derive(Default)]
struct Drawings {
    showing: HashMap<String, HashMap<String, String>>,
}

impl Drawings {
    /// A drawing of the space `space_id` that shows `asset_id`. It gets the
    /// reference row it lacked.
    fn claim(
        &mut self,
        conn: &Connection,
        space_id: &str,
        asset_id: &str,
    ) -> AppResult<Option<String>> {
        if !self.showing.contains_key(space_id) {
            let mut stmt = conn.prepare(
                "SELECT id, body, yrs_state FROM notes
                  WHERE space_id = ?1 AND note_kind = 'freeform'
                  ORDER BY id",
            )?;
            let mut rows = stmt.query(params![space_id])?;
            let mut showing = HashMap::new();
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let body: String = row.get(1)?;
                let state: Option<Vec<u8>> = row.get(2)?;
                for asset in shown_in(&body, state.as_deref()) {
                    showing.entry(asset).or_insert_with(|| id.clone());
                }
            }
            self.showing.insert(space_id.to_string(), showing);
        }
        let note = self.showing[space_id].get(asset_id).cloned();
        if let Some(note) = &note {
            add_ref(conn, asset_id, note)?;
        }
        Ok(note)
    }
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
    let asset = HashSet::from([asset_id.to_string()]);
    Mentions::read(conn, crate::spaces::id(scope), asset, true)?.first_showing(
        conn,
        asset_id,
        |_| false,
    )
}

/// Which notes of a space mention each of some attachments anywhere in their
/// body or CRDT, from one read of the space however many attachments there
/// are. Good for as long as no note changes.
pub struct Mentions {
    space: String,
    /// For each attachment looked for, the notes in the order of their ids.
    notes: HashMap<String, Vec<String>>,
}

impl Mentions {
    /// `home_only` leaves out notes that wait for the space they were moved
    /// to.
    pub fn read(
        conn: &Connection,
        space_id: &str,
        assets: HashSet<String>,
        home_only: bool,
    ) -> AppResult<Self> {
        let mut found: HashMap<&str, Vec<String>> = HashMap::new();
        if !assets.is_empty() {
            let ids = IdFinder::new(&assets);
            // Not sorted by SQLite, which would hold every note's text.
            let mut stmt = conn.prepare(
                "SELECT id, body, yrs_state FROM notes
                  WHERE space_id = ?1 AND (claim = 'home' OR NOT ?2)",
            )?;
            let mut rows = stmt.query(params![space_id, home_only])?;
            while let Some(row) = rows.next()? {
                let mut here = HashSet::new();
                for text in [row.get_ref(1)?, row.get_ref(2)?] {
                    if let Ok(text) = text.as_bytes() {
                        ids.find(text, &mut here);
                    }
                }
                if !here.is_empty() {
                    let note: String = row.get(0)?;
                    for id in here {
                        found.entry(id).or_default().push(note.clone());
                    }
                }
            }
        }
        let notes = assets
            .iter()
            .map(|id| {
                let mut notes = found.remove(id.as_str()).unwrap_or_default();
                notes.sort_unstable();
                (id.clone(), notes)
            })
            .collect();
        Ok(Self {
            space: space_id.to_string(),
            notes,
        })
    }

    pub fn space(&self) -> &str {
        &self.space
    }

    /// Whether `asset_id` was among those looked for.
    pub fn covers(&self, asset_id: &str) -> bool {
        self.notes.contains_key(asset_id)
    }

    /// The first note still in the space, other than those `except`, that
    /// shows `asset_id` now ([`shown_in`]). Only here is a CRDT decoded, to
    /// tell live from deleted content.
    pub fn first_showing(
        &self,
        conn: &Connection,
        asset_id: &str,
        except: impl Fn(&str) -> bool,
    ) -> AppResult<Option<String>> {
        let mentioned_by = self.notes.get(asset_id).map_or(&[][..], Vec::as_slice);
        for note in mentioned_by.iter().filter(|note| !except(note)) {
            let shows = note_space(conn, note)?.as_deref() == Some(&self.space)
                && shown_by(conn, note)?.contains(asset_id);
            if shows {
                return Ok(Some(note.clone()));
            }
        }
        Ok(None)
    }
}

/// Finds any of many ids in a text in about the time one takes: the ids share
/// a few beginnings, `asset_` for all this app makes, and only where one of
/// those stands is an id looked up.
struct IdFinder<'a> {
    ids: HashMap<&'a [u8], &'a str>,
    beginnings: Vec<memmem::Finder<'a>>,
    lengths: Vec<usize>,
}

impl<'a> IdFinder<'a> {
    fn new(ids: &'a HashSet<String>) -> Self {
        let ids: HashMap<&[u8], &str> = ids
            .iter()
            .filter(|id| !id.is_empty())
            .map(|id| (id.as_bytes(), id.as_str()))
            .collect();
        let beginnings: HashSet<&[u8]> = ids.keys().map(|id| &id[..id.len().min(6)]).collect();
        let lengths: HashSet<usize> = ids.keys().map(|id| id.len()).collect();
        Self {
            beginnings: beginnings.into_iter().map(memmem::Finder::new).collect(),
            lengths: lengths.into_iter().collect(),
            ids,
        }
    }

    fn find(&self, text: &[u8], found: &mut HashSet<&'a str>) {
        for beginning in &self.beginnings {
            let mut from = 0;
            while let Some(at) = beginning.find(&text[from..]) {
                let rest = &text[from + at..];
                for len in &self.lengths {
                    if let Some(id) = rest.get(..*len).and_then(|id| self.ids.get(id)) {
                        found.insert(id);
                    }
                }
                from += at + 1;
            }
        }
    }
}

/// The attachments a note shows now: the links in its body and in the live
/// part of its CRDT, and the files its drawing or ink pages name by bare id.
/// An id merely written in the text is not shown.
pub fn shown_in(body: &str, state: Option<&[u8]>) -> HashSet<String> {
    let mut counts = HashMap::new();
    count_asset_refs(body, &mut counts);
    let mut shown: HashSet<String> = counts.into_keys().collect();
    if let Some(state) = state.filter(|s| !s.is_empty()) {
        let mut counts = HashMap::new();
        count_asset_refs(&crate::yrs_doc::live_strings(state), &mut counts);
        shown.extend(counts.into_keys());
        shown.extend(crate::yrs_doc::drawing_asset_ids(state));
        shown.extend(crate::yrs_doc::ink_asset_ids(state));
    }
    shown
}

/// [`shown_in`] for the note `note_id`, empty when there is no such note.
pub fn shown_by(conn: &Connection, note_id: &str) -> AppResult<HashSet<String>> {
    let row: Option<(String, Option<Vec<u8>>)> = conn
        .query_row(
            "SELECT body, yrs_state FROM notes WHERE id = ?1",
            params![note_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row
        .map(|(body, state)| shown_in(&body, state.as_deref()))
        .unwrap_or_default())
}

/// Delete the attachment `asset_id` of the space `space_id`, queueing a
/// server-side delete first if it had been pushed. Returns 1 if a row went
/// away.
pub fn delete_asset(conn: &Connection, space_id: &str, asset_id: &str) -> AppResult<usize> {
    crate::sync_items::retire_asset(conn, space_id, asset_id)?;
    Ok(conn.execute(
        "DELETE FROM assets WHERE space_id = ?1 AND id = ?2",
        params![space_id, asset_id],
    )?)
}

/// The space of the note `note_id`, if there is such a note.
pub fn note_space(conn: &Connection, note_id: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT space_id FROM notes WHERE id = ?1",
            params![note_id],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn import_pdf_note_inner(conn: &Connection, input: ImportPdfNote) -> AppResult<Note> {
    if input.bytes.is_empty() {
        return Err(AppError::InvalidArg("PDF file is empty".into()));
    }

    // One transaction: a file that does not fit takes its note back with it.
    let tx = conn.unchecked_transaction()?;
    let asset_id = format!("asset_{}", uuid::Uuid::new_v4());
    let body = json!({ "pdfAssetId": asset_id }).to_string();
    let note = notes::create(
        &tx,
        CreateNote {
            title: input.title,
            body: Some(body),
            parent_collection_id: input.parent_collection_id,
            note_kind: Some(NoteKind::Pdf),
            tags: input.tags,
            plugin_data: None,
            folio: false,
        },
    )?;

    store_with_id(
        &tx,
        &asset_id,
        UploadAsset {
            owning_note_id: note.summary.id.clone(),
            mime_type: "application/pdf".into(),
            bytes: input.bytes,
        },
    )?;
    tx.commit()?;

    Ok(note)
}

/// The attachment `id` as the note `note_id` shows it: from the note's own
/// space.
pub fn load_for_note(conn: &Connection, note_id: &str, id: &str) -> AppResult<Asset> {
    let space = note_space(conn, note_id)?
        .ok_or_else(|| AppError::NotFound(format!("asset {id} of note {note_id}")))?;
    load(conn, &space, id)
}

pub fn load(conn: &Connection, space_id: &str, id: &str) -> AppResult<Asset> {
    let mut stmt = conn.prepare(
        "SELECT id, owning_note_id, mime_type, bytes, size,
                created, modified,
                EXISTS(SELECT 1 FROM sync_items s
                        WHERE s.kind = 'asset' AND s.row_id = assets.id
                          AND s.space_id = assets.space_id AND s.state = 'live')
                    AS pushed
         FROM assets WHERE space_id = ?1 AND id = ?2",
    )?;
    let row_data = stmt
        .query_row(params![space_id, id], |row| {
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

/// [`load_for_note`] without the bytes.
pub fn load_summary_for_note(
    conn: &Connection,
    note_id: &str,
    id: &str,
) -> AppResult<AssetSummary> {
    conn.query_row(
        "SELECT a.id, a.owning_note_id, a.mime_type, a.size, a.created, a.modified,
                EXISTS(SELECT 1 FROM sync_items s
                        WHERE s.kind = 'asset' AND s.row_id = a.id
                          AND s.space_id = a.space_id AND s.state = 'live')
                    AS pushed
         FROM assets a JOIN notes n ON n.space_id = a.space_id
         WHERE n.id = ?1 AND a.id = ?2",
        params![note_id, id],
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

/// An attachment: its space and its id.
type Key = (String, String);

struct Rebuilt {
    released: Vec<Key>,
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
    let Some(space) = note_space(conn, note_id)? else {
        return Ok(Rebuilt {
            released: Vec::new(),
            waits_for_asset: false,
        });
    };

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
        // An id the note's space has no attachment for (one pasted in from
        // another vault or space) gets no row.
        if asset_exists(conn, &space, asset_id)? {
            add_ref(conn, asset_id, note_id)?;
        } else {
            waits_for_asset = true;
        }
    }

    // Candidates: rows this note just released, plus rows it created that
    // never had a body reference at all.
    let mut candidates: Vec<Key> = previous
        .into_iter()
        .filter(|id| !refs.contains_key(id))
        .map(|id| (space.clone(), id))
        .collect();
    {
        let mut stmt = conn.prepare("SELECT space_id, id FROM assets WHERE owning_note_id = ?1")?;
        let rows = stmt.query_map(params![note_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        for row in rows {
            let key: Key = row?;
            if (key.0 != space || !refs.contains_key(&key.1)) && !candidates.contains(&key) {
                candidates.push(key);
            }
        }
    }
    Ok(Rebuilt {
        released: candidates,
        waits_for_asset,
    })
}

/// Delete each candidate that no note of its space claims any more.
fn delete_if_unreferenced(conn: &Connection, candidates: Vec<Key>) -> AppResult<usize> {
    let mut removed = 0usize;
    for (space, asset_id) in candidates {
        if is_referenced(conn, &space, &asset_id)? {
            continue;
        }
        removed += delete_asset(conn, &space, &asset_id)?;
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
    candidates.extend(query_keys(
        conn,
        "SELECT a.space_id, a.id FROM assets a
          WHERE a.id IN (SELECT asset_id FROM asset_sweep_assets)",
    )?);
    // Assets orphaned by a path that never ran release_note_assets, notably
    // a folder delete, where SQLite cascades the notes away and the FK just
    // nulls `owning_note_id`.
    candidates.extend(query_keys(
        conn,
        &format!(
            "SELECT a.space_id, a.id FROM assets a
              WHERE a.owning_note_id IS NULL AND NOT {}",
            REFERENCED_SQL
        ),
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
    fn rebuild(&mut self, conn: &Connection, note_id: String) -> AppResult<Vec<Key>> {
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
    fn delete_unclaimed(&mut self, conn: &Connection, candidates: Vec<Key>) -> AppResult<usize> {
        let mut removed = 0usize;
        let mut drawings = Drawings::default();
        let mut candidates: HashSet<Key> = candidates.into_iter().collect();
        while !candidates.is_empty() {
            let mut unclaimed = HashSet::new();
            for (space, asset_id) in candidates.drain() {
                if asset_exists(conn, &space, &asset_id)?
                    && !is_referenced(conn, &space, &asset_id)?
                {
                    unclaimed.insert((space, asset_id));
                }
            }
            if unclaimed.is_empty() {
                break;
            }
            let ids = unclaimed.iter().map(|(_, id)| id.clone()).collect();
            for note_id in self.unrebuilt_notes_linking(conn, &ids)? {
                candidates.extend(self.rebuild(conn, note_id)?);
            }
            for (space, asset_id) in unclaimed {
                if !is_referenced(conn, &space, &asset_id)?
                    && drawings.claim(conn, &space, &asset_id)?.is_none()
                {
                    removed += delete_asset(conn, &space, &asset_id)?;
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

fn asset_exists(conn: &Connection, space_id: &str, asset_id: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM assets WHERE space_id = ?1 AND id = ?2)",
        params![space_id, asset_id],
        |r| r.get(0),
    )?)
}

/// Whether a note of the space of the attachment `a` names it in
/// `asset_refs`.
pub const REFERENCED_SQL: &str =
    "EXISTS(SELECT 1 FROM asset_refs r JOIN notes n ON n.id = r.note_id
                WHERE r.asset_id = a.id AND n.space_id = a.space_id)";

fn is_referenced(conn: &Connection, space_id: &str, asset_id: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        &format!("SELECT {REFERENCED_SQL} FROM (SELECT ?1 AS space_id, ?2 AS id) a"),
        params![space_id, asset_id],
        |r| r.get(0),
    )?)
}

fn query_ids(conn: &Connection, sql: &str) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn query_keys(conn: &Connection, sql: &str) -> AppResult<Vec<Key>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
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
    use crate::db::{open_memory_for_tests, statements_of};
    use crate::tree_batch::{move_many_items, purge_many_items, TreeItemRef};

    fn folder(conn: &Connection, id: &str) {
        conn.execute(
            "INSERT INTO collections (id, name, created, modified) VALUES (?1, ?1, 1, 1)",
            [id],
        )
        .unwrap();
    }

    fn note(conn: &Connection, id: &str, parent: Option<&str>) {
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, created, modified)
             VALUES (?1, ?2, 1, 1)",
            [Some(id), parent],
        )
        .unwrap();
    }

    /// A pushed attachment `id` that `by` made and shows.
    fn attachment(conn: &Connection, id: &str, by: &str) {
        conn.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, content_hash,
                                 created, modified)
             VALUES (?1, ?2, 'image/png', x'00', 1, ?1, 1, 1)",
            [id, by],
        )
        .unwrap();
        crate::sync_items::live_for_tests(conn, "assets", id, &format!("item_{id}"), "e");
        shows(conn, by, id);
        add_ref(conn, id, by).unwrap();
    }

    /// `note` shows the attachment `id`, and has no reference row for it.
    fn shows(conn: &Connection, note: &str, id: &str) {
        conn.execute(
            "UPDATE notes SET body = body || '![](asset:mindstream/' || ?2 || ')' WHERE id = ?1",
            [note, id],
        )
        .unwrap();
    }

    /// Every attachment as "space/id: owner, notes with a row".
    fn attachments(conn: &Connection) -> Vec<String> {
        conn.prepare(
            "SELECT CASE WHEN space_id = 'vault' THEN space_id ELSE 'shared' END || '/' || id
                    || ': ' || COALESCE(owning_note_id, '') || ', '
                    || COALESCE((SELECT group_concat(note_id, ' ' ORDER BY note_id)
                                   FROM asset_refs WHERE asset_id = assets.id), '')
               FROM assets ORDER BY 1",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    fn retiring(conn: &Connection) -> Vec<String> {
        query_ids(
            conn,
            "SELECT row_id FROM sync_items WHERE kind = 'asset' AND state = 'retiring' ORDER BY 1",
        )
        .unwrap()
    }

    /// How often `ran` read what every note of a space shows.
    fn vault_reads(ran: &[String]) -> usize {
        ran.iter()
            .filter(|sql| sql.contains("yrs_state FROM notes") && sql.contains("WHERE space_id"))
            .count()
    }

    fn note_ref(id: &str) -> TreeItemRef {
        TreeItemRef::Note { id: id.into() }
    }

    /// Its row can be for an older version of the note, which shows it no more.
    #[test]
    fn an_attachment_without_an_owner_goes_to_a_note_that_shows_it_now() {
        let db = open_memory_for_tests();
        let conn = db.lock();
        for id in ["gone", "old", "shows", "shows_too"] {
            note(&conn, id, None);
        }
        for id in ["asset_shown", "asset_old"] {
            attachment(&conn, id, "gone");
            add_ref(&conn, id, "old").unwrap();
        }
        for id in ["shows", "shows_too"] {
            shows(&conn, id, "asset_shown");
            add_ref(&conn, "asset_shown", id).unwrap();
        }
        conn.execute("DELETE FROM notes WHERE id = 'gone'", [])
            .unwrap();
        adopt_ownerless(&conn).unwrap();
        assert_eq!(
            attachments(&conn),
            [
                "vault/asset_old: , old",
                "vault/asset_shown: shows, old shows shows_too"
            ]
        );
    }

    #[test]
    fn purging_notes_reads_the_vault_once_for_all_their_attachments() {
        let db = open_memory_for_tests();
        let mut conn = db.lock();
        for id in ["a", "b", "stays", "stays_too"] {
            note(&conn, id, None);
        }
        for (id, by) in [("a1", "a"), ("a2", "a"), ("b1", "b"), ("b2", "b")] {
            attachment(&conn, &format!("asset_{id}"), by);
        }
        shows(&conn, "stays_too", "asset_a2");
        shows(&conn, "stays", "asset_a2");
        shows(&conn, "b", "asset_a1");
        conn.execute(
            "UPDATE notes SET body = body || 'asset_b1' WHERE id = 'stays'",
            [],
        )
        .unwrap();

        let ran = statements_of(&mut conn, |conn| {
            purge_many_items(conn, vec![note_ref("a"), note_ref("b")]).unwrap()
        });

        assert_eq!(vault_reads(&ran), 1);
        assert_eq!(attachments(&conn), ["vault/asset_a2: stays, stays"]);
        assert_eq!(retiring(&conn), ["asset_a1", "asset_b1", "asset_b2"]);
    }

    /// `leaves` had the only row for the attachment when the vault was read
    /// for the first note, and goes with its folder before the second.
    #[test]
    fn a_purge_finds_a_note_that_shows_an_attachment_after_the_one_with_the_row_went() {
        let db = open_memory_for_tests();
        let mut conn = db.lock();
        folder(&conn, "f");
        for (id, parent) in [
            ("first", None),
            ("second", None),
            ("stays", None),
            ("leaves", Some("f")),
        ] {
            note(&conn, id, parent);
        }
        attachment(&conn, "asset_1", "first");
        attachment(&conn, "asset_2", "second");
        add_ref(&conn, "asset_2", "leaves").unwrap();
        shows(&conn, "leaves", "asset_1");
        shows(&conn, "stays", "asset_2");

        let folder = TreeItemRef::Folder { id: "f".into() };
        purge_many_items(
            &mut conn,
            vec![note_ref("first"), folder, note_ref("second")],
        )
        .unwrap();

        assert_eq!(
            attachments(&conn),
            ["vault/asset_1: , ", "vault/asset_2: stays, stays"],
            "the sweep frees asset_1, which went with a folder"
        );
    }

    #[test]
    fn an_attachment_is_not_left_to_a_note_whose_folder_goes_in_the_same_purge() {
        let db = open_memory_for_tests();
        let mut conn = db.lock();
        folder(&conn, "f");
        for (id, parent) in [("a", None), ("n1", None), ("n2", Some("f"))] {
            note(&conn, id, parent);
        }
        attachment(&conn, "asset_1", "a");
        shows(&conn, "n1", "asset_1");
        shows(&conn, "n2", "asset_1");

        let folder = TreeItemRef::Folder { id: "f".into() };
        purge_many_items(&mut conn, vec![note_ref("a"), folder, note_ref("n1")]).unwrap();

        assert!(attachments(&conn).is_empty());
        assert_eq!(retiring(&conn), ["asset_1"]);
    }

    #[test]
    fn notes_that_change_space_read_the_one_they_leave_once() {
        let db = open_memory_for_tests();
        let mut conn = db.lock();
        conn.execute_batch(
            "INSERT INTO spaces (id, kind, collection_uid, shared_by_me)
             VALUES ('s', 'shared', 's', 1);
             INSERT INTO collections (id, name, created, modified, space_id, anchor)
             VALUES ('share', 'share', 1, 1, 's', 1);",
        )
        .unwrap();
        folder(&conn, "f");
        for (id, parent) in [("a", Some("f")), ("b", Some("f")), ("stays", None)] {
            note(&conn, id, parent);
        }
        for (id, by) in [("a1", "a"), ("a2", "a"), ("b1", "b")] {
            attachment(&conn, &format!("asset_{id}"), by);
        }
        shows(&conn, "stays", "asset_a2");

        let ran = statements_of(&mut conn, |conn| {
            let folder = TreeItemRef::Folder { id: "f".into() };
            move_many_items(conn, vec![folder], Some("share".into())).unwrap()
        });

        assert_eq!(vault_reads(&ran), 1);
        assert_eq!(
            attachments(&conn),
            [
                "shared/asset_a1: a, a",
                "shared/asset_a2: a, a stays",
                "shared/asset_b1: b, b",
                "vault/asset_a2: stays, a stays",
            ]
        );
        assert_eq!(retiring(&conn), ["asset_a1", "asset_b1"]);
    }

    #[test]
    fn a_note_that_left_a_space_brings_its_attachments_in_one_read_of_it() {
        let db = open_memory_for_tests();
        let mut conn = db.lock();
        conn.execute_batch(
            "INSERT INTO spaces (id, kind, collection_uid) VALUES ('s', 'shared', 's')",
        )
        .unwrap();
        for id in ["left", "stays"] {
            note(&conn, id, None);
        }
        for id in ["asset_1", "asset_2", "asset_3"] {
            attachment(&conn, id, "left");
        }
        shows(&conn, "stays", "asset_2");
        conn.execute("UPDATE notes SET space_id = 's' WHERE id = 'left'", [])
            .unwrap();

        let ran = statements_of(&mut conn, |conn| {
            crate::sharing::bring_shown_assets(conn, "left", crate::spaces::VAULT).unwrap()
        });

        assert_eq!(vault_reads(&ran), 1);
        let brought: Vec<String> = attachments(&conn)
            .into_iter()
            .filter(|row| row.starts_with("shared/"))
            .collect();
        assert_eq!(
            brought,
            [
                "shared/asset_1: left, left",
                "shared/asset_2: left, left stays",
                "shared/asset_3: left, left",
            ]
        );
    }

    #[test]
    fn an_id_is_found_wherever_it_overlaps_the_start_of_another() {
        let ids = HashSet::from(["aaaaaaab".to_string(), "x".into(), "asset_1".into()]);
        let mut found = HashSet::new();
        IdFinder::new(&ids).find(b"aaaaaaaaab \xff\x00asset_asset_12", &mut found);
        assert_eq!(found, HashSet::from(["aaaaaaab", "asset_1"]));
    }

    #[test]
    fn a_link_is_found_when_a_yjs_byte_after_it_reads_as_an_id_character() {
        // A Yjs state stores the URL length-prefixed; the next byte can be
        // anything, such as a block count of 48, which is ASCII '0'.
        let ids = HashSet::from(["asset_x".to_string()]);
        assert!(links_any(b"\x15asset:mindstream/asset_x0\x01", &ids, 7));
    }
}
