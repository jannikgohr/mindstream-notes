//! Local, automatic note edit history.
//!
//! Each row in `note_versions` is a point-in-time snapshot of a note's rendered
//! markdown (DEFLATE-compressed). History is deliberately **local and not
//! synced** — every device keeps its own timeline. That's fine because a
//! *restore* is applied by the editor as a normal CRDT edit
//! (`collabServiceCtx.applyTemplate`), so the restored content converges across
//! devices through the existing sync/merge path; replaying an old `yrs_state`
//! blob would be a no-op (its state vector is a subset of the live doc's).
//!
//! Capture is driven from the frontend (idle debounce + on note close + on
//! create/restore). This module owns dedup, the per-version change magnitude
//! (via `similar`), compression, the per-note safety cap, and time-based
//! retention pruning.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::content_stats::{token_delta, word_delta, word_tokens};
use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::notes::NoteKind;

/// Hard cap on versions kept per note, independent of the time-based retention
/// setting — a safety valve against pathological churn within the window.
pub const MAX_VERSIONS_PER_NOTE: i64 = 200;

/// How long pulled changes that follow each other go into one version.
/// Another device sends every few seconds while someone types there, and the
/// cap would push the older history out within the hour.
const REMOTE_STEP_MS: i64 = 30_000;

pub const SNAPSHOT_MARKER: &str = "mindstream-history-snapshot";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionSummary {
    pub id: String,
    pub note_id: String,
    pub created: String,
    pub note_kind: NoteKind,
    /// Why this version exists: `created` | `edited` | `reverted`.
    pub action: VersionAction,
    /// Future user-named bookmark; always None for now.
    pub label: Option<String>,
    /// For `reverted`: the restore target's version id.
    pub ref_version_id: Option<String>,
    /// For `reverted`: the target's timestamp, denormalised so the
    /// "Reverted to {date}" label survives the target being pruned.
    pub ref_created: Option<String>,
    pub words_added: i64,
    pub words_removed: i64,
    /// Fallback magnitude for word-neutral edits: non-whitespace characters
    /// added/removed vs the previous snapshot (formatting, punctuation, …).
    pub tokens_added: i64,
    pub tokens_removed: i64,
    /// Uncompressed markdown byte length.
    pub size: i64,
    /// Whether the change came from this device or arrived through sync.
    pub origin: VersionOrigin,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum VersionAction {
    Created,
    #[default]
    Edited,
    Reverted,
}

impl VersionAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Edited => "edited",
            Self::Reverted => "reverted",
        }
    }
}

impl From<&str> for VersionAction {
    fn from(value: &str) -> Self {
        match value {
            "created" => Self::Created,
            "reverted" => Self::Reverted,
            _ => Self::Edited,
        }
    }
}

impl PartialEq<&str> for VersionAction {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl rusqlite::types::ToSql for VersionAction {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        Ok(rusqlite::types::ToSqlOutput::from(
            self.as_str().to_string(),
        ))
    }
}

impl rusqlite::types::FromSql for VersionAction {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        match value.as_str()? {
            "created" => Ok(Self::Created),
            "edited" => Ok(Self::Edited),
            "reverted" => Ok(Self::Reverted),
            value => Err(rusqlite::types::FromSqlError::Other(Box::new(
                AppError::InvalidArg(format!("unknown version action {value}")),
            ))),
        }
    }
}

/// Where a version's change came from. A version whose window holds edits
/// from both counts as `Local`: this device took part in it.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum VersionOrigin {
    #[default]
    Local,
    Remote,
}

impl VersionOrigin {
    fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
        }
    }
}

impl rusqlite::types::ToSql for VersionOrigin {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        Ok(rusqlite::types::ToSqlOutput::from(self.as_str()))
    }
}

impl rusqlite::types::FromSql for VersionOrigin {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        match value.as_str()? {
            "local" => Ok(Self::Local),
            "remote" => Ok(Self::Remote),
            value => Err(rusqlite::types::FromSqlError::Other(Box::new(
                AppError::InvalidArg(format!("unknown version origin {value}")),
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Version {
    #[serde(flatten)]
    pub summary: VersionSummary,
    /// Decompressed markdown snapshot.
    pub body: String,
}

pub fn compress(md: &str) -> AppResult<Vec<u8>> {
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
    enc.write_all(md.as_bytes())?;
    Ok(enc.finish()?)
}

pub fn decompress_snapshot(bytes: &[u8]) -> AppResult<String> {
    let mut out = String::new();
    DeflateDecoder::new(bytes).read_to_string(&mut out)?;
    Ok(out)
}

pub fn serialize_yjs_snapshot(note_kind: NoteKind, bytes: &[u8]) -> AppResult<String> {
    Ok(serde_json::json!({
        "marker": SNAPSHOT_MARKER,
        "version": 1,
        "noteKind": note_kind.as_str(),
        "payloadKind": "yjs-update",
        "encoding": "base64",
        "data": BASE64_STANDARD.encode(bytes),
    })
    .to_string())
}

/// Read a note's saved fields. Lock-cheap: a single indexed lookup, no
/// encoding — callers build the snapshot off the DB lock via `build_snapshot`.
pub fn read_note_raw(
    conn: &Connection,
    note_id: &str,
) -> AppResult<(NoteKind, String, Option<Vec<u8>>)> {
    let row = conn
        .query_row(
            "SELECT note_kind, body, yrs_state FROM notes WHERE id = ?1",
            params![note_id],
            |r| {
                Ok((
                    r.get::<_, NoteKind>("note_kind")?,
                    r.get::<_, String>("body")?,
                    r.get::<_, Option<Vec<u8>>>("yrs_state")?,
                ))
            },
        )
        .optional()?;
    row.ok_or_else(|| AppError::NotFound(format!("note {note_id}")))
}

/// Build the history snapshot string for a note. Markdown keeps its body
/// verbatim; other kinds wrap the saved Yjs state in a base64 envelope. Pure
/// CPU work — the base64 of a large canvas must not run under the DB lock.
pub fn build_snapshot(
    note_kind: NoteKind,
    body: String,
    yrs_state: Option<Vec<u8>>,
) -> AppResult<String> {
    if note_kind.is_markdown() {
        Ok(body)
    } else {
        serialize_yjs_snapshot(note_kind, &yrs_state.unwrap_or_default())
    }
}

pub fn current_note_snapshot(conn: &Connection, note_id: &str) -> AppResult<(NoteKind, String)> {
    let (note_kind, body, yrs_state) = read_note_raw(conn, note_id)?;
    let snapshot = build_snapshot(note_kind.clone(), body, yrs_state)?;
    Ok((note_kind, snapshot))
}

pub fn row_to_summary(r: &Row<'_>) -> rusqlite::Result<VersionSummary> {
    Ok(VersionSummary {
        id: r.get("id")?,
        note_id: r.get("note_id")?,
        created: crate::time::column(r, "created")?,
        note_kind: r.get("note_kind")?,
        action: r.get("action")?,
        label: r.get("label")?,
        ref_version_id: r.get("ref_version_id")?,
        ref_created: crate::time::optional_column(r, "ref_created")?,
        words_added: r.get("words_added")?,
        words_removed: r.get("words_removed")?,
        tokens_added: r.get("tokens_added")?,
        tokens_removed: r.get("tokens_removed")?,
        size: r.get("size")?,
        origin: r.get("origin")?,
    })
}

/// The newest version's (compressed) body — the dedup baseline and magnitude
/// reference. Lock-cheap: a single indexed read. Callers decompress off-lock.
pub fn latest_version_blob(conn: &Connection, note_id: &str) -> AppResult<Option<Vec<u8>>> {
    Ok(conn
        .query_row(
            "SELECT body FROM note_versions WHERE note_id = ?1
             ORDER BY created DESC, rowid DESC LIMIT 1",
            params![note_id],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .optional()?)
}

/// A version row whose body is already compressed, ready to insert. Built off
/// the DB lock so the expensive diff/compress never holds the connection.
pub struct PreparedVersion {
    id: String,
    note_id: String,
    created: i64,
    note_kind: NoteKind,
    action: VersionAction,
    ref_version_id: Option<String>,
    words_added: i64,
    words_removed: i64,
    tokens_added: i64,
    tokens_removed: i64,
    compressed: Vec<u8>,
    size: i64,
    origin: VersionOrigin,
    /// Goes in place of the row with its id, see [`REMOTE_STEP_MS`].
    replaces: bool,
}

/// Decide whether `markdown` creates a new version and, if so, pre-compute and
/// compress everything the insert needs. `prev_md` is the decompressed previous
/// snapshot, or `None` when the note has no versions yet. Returns `None` for a
/// dedup no-op. Pure CPU work — no DB access, so it runs with the lock released.
pub fn prepare_version(
    prev_md: Option<String>,
    note_id: &str,
    note_kind: NoteKind,
    action: VersionAction,
    origin: VersionOrigin,
    ref_version_id: Option<&str>,
    markdown: &str,
) -> AppResult<Option<PreparedVersion>> {
    let existed = prev_md.is_some();
    let prev_md = prev_md.unwrap_or_default();

    // Dedup: unchanged content never creates a version.
    if existed && prev_md == markdown {
        return Ok(None);
    }

    // The first snapshot of a note is its creation point.
    let action = if existed {
        action
    } else {
        VersionAction::Created
    };
    let (words_added, words_removed, tokens_added, tokens_removed) = if note_kind.is_markdown() {
        let (words_added, words_removed) = word_delta(&prev_md, markdown);
        let (tokens_added, tokens_removed) = token_delta(&prev_md, markdown);
        (words_added, words_removed, tokens_added, tokens_removed)
    } else {
        // Non-markdown snapshots are encoded binary payloads. Running the
        // markdown word/char diff over a large base64 Yjs envelope can stall
        // the app for seconds or minutes, so use a cheap size delta instead.
        let prev_len = prev_md.len() as i64;
        let next_len = markdown.len() as i64;
        let tokens_added = (next_len - prev_len).max(0);
        let tokens_removed = (prev_len - next_len).max(0);
        (0, 0, tokens_added, tokens_removed)
    };

    Ok(Some(PreparedVersion {
        id: format!("ver_{}", uuid::Uuid::new_v4()),
        note_id: note_id.to_string(),
        created: crate::time::now_ms(),
        note_kind,
        action,
        ref_version_id: ref_version_id.map(str::to_string),
        words_added,
        words_removed,
        tokens_added,
        tokens_removed,
        compressed: compress(markdown)?,
        size: markdown.len() as i64,
        origin,
        replaces: false,
    }))
}

/// Insert a prepared version and enforce the per-note cap. Lock-cheap: index
/// lookups plus one insert. Denormalises the restore target's timestamp so a
/// `reverted` label outlives its target being pruned.
///
/// Inside a caller's transaction it runs in a savepoint: a version whose cap
/// failed is not left for the caller to commit.
pub fn insert_prepared(conn: &Connection, prepared: PreparedVersion) -> AppResult<VersionSummary> {
    if conn.is_autocommit() {
        let tx = conn.unchecked_transaction()?;
        let summary = insert_and_cap(&tx, prepared)?;
        tx.commit()?;
        return Ok(summary);
    }
    conn.execute_batch("SAVEPOINT insert_version")?;
    match insert_and_cap(conn, prepared) {
        Ok(summary) => {
            conn.execute_batch("RELEASE insert_version")?;
            Ok(summary)
        }
        Err(e) => {
            // A failure that ended the whole transaction took the savepoint
            // with it, and leaves nothing to undo.
            let _ = conn.execute_batch("ROLLBACK TO insert_version; RELEASE insert_version");
            Err(e)
        }
    }
}

fn insert_and_cap(conn: &Connection, mut prepared: PreparedVersion) -> AppResult<VersionSummary> {
    let ref_created: Option<i64> = if prepared.action == VersionAction::Reverted {
        match prepared.ref_version_id.as_deref() {
            Some(target) => conn
                .query_row(
                    "SELECT created FROM note_versions WHERE id = ?1",
                    params![target],
                    |r| r.get(0),
                )
                .optional()?,
            None => None,
        }
    } else {
        None
    };

    if prepared.replaces {
        // Not INSERT OR REPLACE, which skips the delete trigger the asset
        // sweep relies on.
        conn.execute(
            "DELETE FROM note_versions WHERE id = ?1",
            params![prepared.id],
        )?;
    }
    // The newest version is the latest by time, also after the clock was ahead
    // and has been set back. With no version from ahead the times stand: one
    // that was prepared before another belongs behind it.
    let latest: Option<i64> = conn.query_row(
        "SELECT MAX(created) FROM note_versions WHERE note_id = ?1",
        params![prepared.note_id],
        |r| r.get(0),
    )?;
    if let Some(ahead) = latest.filter(|latest| *latest > crate::time::now_ms()) {
        prepared.created = ahead;
    }
    conn.execute(
        "INSERT INTO note_versions
            (id, note_id, created, note_kind, action, label, ref_version_id,
             ref_created, words_added, words_removed, tokens_added,
             tokens_removed, body, size, origin)
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            prepared.id,
            prepared.note_id,
            prepared.created,
            prepared.note_kind,
            prepared.action,
            prepared.ref_version_id,
            ref_created,
            prepared.words_added,
            prepared.words_removed,
            prepared.tokens_added,
            prepared.tokens_removed,
            prepared.compressed,
            prepared.size,
            prepared.origin,
        ],
    )?;

    enforce_cap(conn, &prepared.note_id)?;

    Ok(VersionSummary {
        id: prepared.id,
        note_id: prepared.note_id,
        created: crate::time::to_rfc3339(prepared.created),
        note_kind: prepared.note_kind,
        action: prepared.action,
        label: None,
        ref_version_id: prepared.ref_version_id,
        ref_created: ref_created.map(crate::time::to_rfc3339),
        words_added: prepared.words_added,
        words_removed: prepared.words_removed,
        tokens_added: prepared.tokens_added,
        tokens_removed: prepared.tokens_removed,
        size: prepared.size,
        origin: prepared.origin,
    })
}

/// Capture a snapshot of `markdown` for `note_id`. Returns `None` when the
/// snapshot is a no-op (identical to the note's latest version). The first
/// version a note ever gets is promoted to `action = 'created'`.
///
/// This runs every phase under the caller's single `conn` (e.g. tests). The
/// Tauri commands instead use the native capture adapter to keep the diff/compress
/// off the DB lock.
pub fn capture<N, A>(
    conn: &Connection,
    note_id: &str,
    note_kind: N,
    action: A,
    ref_version_id: Option<&str>,
    markdown: &str,
) -> AppResult<Option<VersionSummary>>
where
    N: Into<NoteKind>,
    A: Into<VersionAction>,
{
    capture_from(
        conn,
        note_id,
        note_kind,
        action,
        VersionOrigin::Local,
        ref_version_id,
        markdown,
    )
}

/// [`capture`] with the change's origin named.
pub fn capture_from<N, A>(
    conn: &Connection,
    note_id: &str,
    note_kind: N,
    action: A,
    origin: VersionOrigin,
    ref_version_id: Option<&str>,
    markdown: &str,
) -> AppResult<Option<VersionSummary>>
where
    N: Into<NoteKind>,
    A: Into<VersionAction>,
{
    let note_kind = note_kind.into();
    let action = action.into();
    let prev_md = latest_version_blob(conn, note_id)?
        .as_deref()
        .map(decompress_snapshot)
        .transpose()?;
    let Some(prepared) = prepare_version(
        prev_md,
        note_id,
        note_kind,
        action,
        origin,
        ref_version_id,
        markdown,
    )?
    else {
        return Ok(None);
    };
    Ok(Some(insert_prepared(conn, prepared)?))
}

/// Trim a note back to the newest `MAX_VERSIONS_PER_NOTE` versions.
pub fn enforce_cap(conn: &Connection, note_id: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM note_versions
         WHERE note_id = ?1 AND id NOT IN (
            SELECT id FROM note_versions WHERE note_id = ?1
            ORDER BY created DESC, rowid DESC LIMIT ?2
         )",
        params![note_id, MAX_VERSIONS_PER_NOTE],
    )?;
    Ok(())
}

/// All versions for a note, newest first, without the (compressed) body.
pub fn list(conn: &Connection, note_id: &str) -> AppResult<Vec<VersionSummary>> {
    let mut stmt = conn.prepare(
        "SELECT id, note_id, created, note_kind, action, label, ref_version_id,
                ref_created, words_added, words_removed, tokens_added,
                tokens_removed, size, origin
         FROM note_versions WHERE note_id = ?1
         ORDER BY created DESC, rowid DESC",
    )?;
    let rows = stmt.query_map(params![note_id], row_to_summary)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// One version with its decompressed markdown body.
pub fn load(conn: &Connection, version_id: &str) -> AppResult<Version> {
    let row = conn
        .query_row(
            "SELECT id, note_id, created, note_kind, action, label, ref_version_id,
                    ref_created, words_added, words_removed, tokens_added,
                    tokens_removed, size, origin, body
             FROM note_versions WHERE id = ?1",
            params![version_id],
            |r| Ok((row_to_summary(r)?, r.get::<_, Vec<u8>>("body")?)),
        )
        .optional()?;
    match row {
        Some((summary, blob)) => Ok(Version {
            summary,
            body: decompress_snapshot(&blob)?,
        }),
        None => Err(AppError::NotFound(format!("note version {version_id}"))),
    }
}

/// Delete versions older than `retention_days`. `None` = keep forever (no-op).
/// Returns the number of rows removed.
pub fn prune(conn: &Connection, retention_days: Option<u32>) -> AppResult<usize> {
    let Some(days) = retention_days else {
        return Ok(0);
    };
    let cutoff = crate::time::now_ms() - i64::from(days) * 86_400_000;
    let removed = conn.execute(
        "DELETE FROM note_versions WHERE created < ?1",
        params![cutoff],
    )?;
    Ok(removed)
}

/// Capture a version with the compression outside the connection lock.
pub fn capture_off_lock(
    db: &Db,
    note_id: &str,
    note_kind: NoteKind,
    action: VersionAction,
    origin: VersionOrigin,
    ref_version_id: Option<&str>,
    markdown: &str,
) -> AppResult<Option<VersionSummary>> {
    let prev_md = latest_snapshot(db, note_id)?;
    let Some(prepared) = prepare_version(
        prev_md,
        note_id,
        note_kind,
        action,
        origin,
        ref_version_id,
        markdown,
    )?
    else {
        return Ok(None);
    };
    Ok(Some(db.with_conn(|c| insert_prepared(c, prepared))?))
}

fn latest_snapshot(db: &Db, note_id: &str) -> AppResult<Option<String>> {
    db.with_conn(|c| latest_version_blob(c, note_id))?
        .as_deref()
        .map(decompress_snapshot)
        .transpose()
}

type RawNote = (NoteKind, String, Option<Vec<u8>>);

fn saved_raw(conn: &Connection, note_id: &str) -> AppResult<Option<RawNote>> {
    match read_note_raw(conn, note_id) {
        Ok(raw) => Ok(Some(raw)),
        Err(AppError::NotFound(_)) => Ok(None),
        Err(err) => Err(err),
    }
}

fn snapshot_of((note_kind, body, yrs_state): RawNote) -> AppResult<(NoteKind, String)> {
    // A plugin document's editor captures and restores its source text.
    let snapshot = match note_kind {
        NoteKind::Plugin(_) => body,
        _ => build_snapshot(note_kind.clone(), body, yrs_state)?,
    };
    Ok((note_kind, snapshot))
}

/// A note's history as a pull found it, taken before the pull applies.
pub enum BeforePull {
    /// Nothing here yet, or nothing changed since its last version: what
    /// the pull brings is the remote side's alone. `seq` is the note's
    /// `change_seq` then, `None` while it was not here.
    Clean {
        latest: Option<String>,
        seq: Option<i64>,
    },
    /// Saved here since its last version. The next capture holds both
    /// sides and counts as this device's. `text` is what was saved, once
    /// [`BeforePull::recheck`] has looked, of a note that is text.
    Edited { text: Option<(NoteKind, String)> },
}

impl BeforePull {
    /// Look again under the lock the pull applies in: a note saved since
    /// [`before_pull`] is one edited here.
    pub fn recheck(self, conn: &Connection, note_id: &str) -> AppResult<BeforePull> {
        if let BeforePull::Clean { seq, .. } = &self {
            if change_seq(conn, note_id)? == *seq {
                return Ok(self);
            }
        }
        Ok(BeforePull::Edited {
            text: saved_text(conn, note_id)?,
        })
    }
}

fn saved_text(conn: &Connection, note_id: &str) -> AppResult<Option<(NoteKind, String)>> {
    Ok(conn
        .query_row(
            "SELECT note_kind, body FROM notes WHERE id = ?1",
            params![note_id],
            |r| Ok((r.get::<_, NoteKind>(0)?, r.get(1)?)),
        )
        .optional()?
        .filter(|(kind, _)| kind.is_markdown() || matches!(kind, NoteKind::Plugin(_))))
}

fn change_seq(conn: &Connection, note_id: &str) -> AppResult<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT change_seq FROM notes WHERE id = ?1",
            params![note_id],
            |r| r.get(0),
        )
        .optional()?)
}

/// Look at a note before a pull writes it. A note that exists without
/// history gets its current state as its first version, so the pulled
/// change shows as one of its own. Off the lock: the pull rechecks it
/// ([`BeforePull::recheck`]).
pub fn before_pull(db: &Db, note_id: &str) -> AppResult<BeforePull> {
    let (raw, seq) = db.with_conn(|c| Ok((saved_raw(c, note_id)?, change_seq(c, note_id)?)))?;
    let Some((note_kind, saved)) = raw.map(snapshot_of).transpose()? else {
        return Ok(BeforePull::Clean { latest: None, seq });
    };
    match latest_snapshot(db, note_id)? {
        Some(latest) if latest == saved => Ok(BeforePull::Clean {
            latest: Some(latest),
            seq,
        }),
        Some(_) => Ok(BeforePull::Edited { text: None }),
        None => {
            capture_off_lock(
                db,
                note_id,
                note_kind,
                VersionAction::Edited,
                VersionOrigin::Local,
                None,
                &saved,
            )?;
            Ok(BeforePull::Clean {
                latest: Some(saved),
                seq,
            })
        }
    }
}

/// The version a pull goes on with instead of making its own, see
/// [`REMOTE_STEP_MS`]: its id, its time and the content before it.
fn open_remote_step(conn: &Connection, note_id: &str) -> AppResult<Option<(String, i64, String)>> {
    let now = crate::time::now_ms();
    conn.query_row(
        "SELECT last.id, last.created, before.body
         FROM (SELECT * FROM note_versions WHERE note_id = ?1
               ORDER BY created DESC, rowid DESC LIMIT 1) last
         JOIN (SELECT body FROM note_versions WHERE note_id = ?1
               ORDER BY created DESC, rowid DESC LIMIT 1 OFFSET 1) before
         WHERE last.origin = 'remote' AND last.action = 'edited'
           AND last.label IS NULL AND last.created BETWEEN ?2 AND ?3",
        params![note_id, now - REMOTE_STEP_MS, now],
        |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Vec<u8>>(2)?)),
    )
    .optional()?
    .map(|(id, created, before)| Ok((id, created, decompress_snapshot(&before)?)))
    .transpose()
}

fn word_counts(text: &str) -> HashMap<&str, usize> {
    let mut counts = HashMap::new();
    for word in word_tokens(text) {
        *counts.entry(word).or_default() += 1;
    }
    counts
}

/// The words `text` has more of than `other`.
fn words_missing<'t>(text: &HashMap<&'t str, usize>, other: &str) -> HashSet<&'t str> {
    let other = word_counts(other);
    text.iter()
        .filter(|(word, count)| other.get(*word).is_none_or(|has| has < count))
        .map(|(word, _)| *word)
        .collect()
}

/// Keep `text`, saved here since the note's last version, as a version when
/// the pull took words of it away that the last version lacks. Such a pull is
/// a restore on another device or somebody deleting what was just written,
/// and no version made later has those words. Returns whether there is one.
///
/// It goes in place of a remote version made less than a step ago
/// ([`REMOTE_STEP_MS`]): two people without a live room can overwrite each
/// other at every pull, and two versions each time would push the older ones
/// out twice as fast.
fn keep_overwritten(
    conn: &Connection,
    note_id: &str,
    note_kind: NoteKind,
    text: &str,
) -> AppResult<bool> {
    let Some((_, now)) = saved_text(conn, note_id)? else {
        return Ok(false);
    };
    if now == text {
        return Ok(false);
    }
    let words = word_counts(text);
    let gone = words_missing(&words, &now);
    if gone.is_empty() {
        return Ok(false);
    }
    let latest = latest_version_blob(conn, note_id)?
        .as_deref()
        .map(decompress_snapshot)
        .transpose()?;
    if words_missing(&words, latest.as_deref().unwrap_or_default()).is_disjoint(&gone) {
        return Ok(false);
    }
    let (replaced, latest) = match open_remote_step(conn, note_id)? {
        Some((id, _, before)) => (Some(id), Some(before)),
        None => (None, latest),
    };
    let version = prepare_version(
        latest,
        note_id,
        note_kind,
        VersionAction::Edited,
        VersionOrigin::Local,
        None,
        text,
    )?
    .map(|version| match replaced {
        Some(id) => PreparedVersion {
            id,
            replaces: true,
            ..version
        },
        None => version,
    });
    if let Some(version) = version {
        insert_prepared(conn, version)?;
    }
    Ok(true)
}

/// Record what a pull changed in a note as a remote version. Runs in the
/// pull's transaction, under the lock: a commit of its own would wait on
/// the disk once more for every pulled note.
///
/// A note edited here gets none, unless the pull overwrote some of that text
/// ([`keep_overwritten`]).
pub fn after_pull(
    conn: &Connection,
    note_id: &str,
    before: BeforePull,
) -> AppResult<Option<VersionSummary>> {
    let prev = match before {
        BeforePull::Clean { latest, .. } => latest,
        BeforePull::Edited { text: None } => return Ok(None),
        BeforePull::Edited {
            text: Some((note_kind, text)),
        } => {
            if !keep_overwritten(conn, note_id, note_kind, &text)? {
                return Ok(None);
            }
            Some(text)
        }
    };
    let Some((note_kind, saved)) = saved_raw(conn, note_id)?.map(snapshot_of).transpose()? else {
        return Ok(None);
    };
    let version = |prev, note_kind| {
        prepare_version(
            prev,
            note_id,
            note_kind,
            VersionAction::Edited,
            VersionOrigin::Remote,
            None,
            &saved,
        )
    };
    let Some(mut prepared) = version(prev, note_kind.clone())? else {
        return Ok(None);
    };
    if let Some((id, created, before)) = open_remote_step(conn, note_id)? {
        // Nothing when the change was taken back: that stays a version.
        if let Some(step) = version(Some(before), note_kind)? {
            prepared = PreparedVersion {
                id,
                created,
                replaces: true,
                ..step
            };
        }
    }
    Ok(Some(insert_prepared(conn, prepared)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory_for_tests;

    /// While someone types on another device, each pull brings a little
    /// more: one version holds what came within a step.
    #[test]
    fn pulls_in_quick_succession_make_one_version() {
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO notes (id, title, note_kind, body, created, modified)
                 VALUES ('n', 'N', 'markdown', 'mine', 1, 1)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let pull = |body: &str| {
            let before = before_pull(&db, "n").unwrap();
            db.with_conn(|c| {
                c.execute("UPDATE notes SET body = ?1 WHERE id = 'n'", [body])?;
                after_pull(c, "n", before)
            })
            .unwrap()
        };
        let versions = || {
            db.with_conn(|c| {
                list(c, "n")?
                    .into_iter()
                    .map(|v| Ok((load(c, &v.id)?.body, v.words_added)))
                    .collect::<AppResult<Vec<_>>>()
            })
            .unwrap()
        };
        let made = |body: &str, words| (body.to_string(), words);

        let first = pull("mine one").unwrap();
        let next = pull("mine one two").unwrap();
        assert_eq!((next.id, next.created), (first.id, first.created));
        assert_eq!(versions(), [made("mine one two", 2), made("mine", 1)]);

        // The step has ended.
        db.with_conn(|c| {
            c.execute(
                "UPDATE note_versions SET created = created - ?1",
                [REMOTE_STEP_MS + 1],
            )?;
            Ok(())
        })
        .unwrap();
        pull("mine one two three");
        assert_eq!(
            versions(),
            [
                made("mine one two three", 1),
                made("mine one two", 2),
                made("mine", 1)
            ]
        );

        // An edit made here since is never written over.
        db.with_conn(|c| {
            c.execute("UPDATE notes SET body = 'here' WHERE id = 'n'", [])?;
            capture(c, "n", "markdown", "edited", None, "here")
        })
        .unwrap();
        pull("here and there");
        assert_eq!(versions().len(), 5);
    }

    /// A note with the version `kept`, saved since as `saved`.
    fn edited_note(kind: &str, kept: &str, saved: &str) -> Db {
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO notes (id, title, note_kind, body, created, modified)
                 VALUES ('n', 'N', ?1, ?2, 1, 1)",
                [kind, saved],
            )?;
            let kind = kind.parse::<NoteKind>().unwrap();
            capture(c, "n", kind, "edited", None, kept)?;
            Ok(())
        })
        .unwrap();
        db
    }

    fn pull(db: &Db, body: &str) {
        let before = before_pull(db, "n").unwrap();
        db.with_conn(|c| {
            let before = before.recheck(c, "n")?;
            c.execute("UPDATE notes SET body = ?1 WHERE id = 'n'", [body])?;
            after_pull(c, "n", before)
        })
        .unwrap();
    }

    fn versions(db: &Db) -> Vec<(VersionOrigin, String)> {
        db.with_conn(|c| {
            list(c, "n")?
                .into_iter()
                .map(|v| Ok((v.origin, load(c, &v.id)?.body)))
                .collect()
        })
        .unwrap()
    }

    #[test]
    fn only_words_no_version_has_make_a_pull_keep_the_text() {
        let typst = "plugin.com.mindstream.typst.document";
        for (kind, kept, saved, pulled, keeps) in [
            ("markdown", "old", "old new", "old", true),
            ("markdown", "old", "old new", "", true),
            ("markdown", "old", "old `code`", "old", true),
            ("markdown", "one", "one one", "one", true),
            (typst, "= A", "= A mine", "= A", true),
            // The last version has it.
            ("markdown", "old more", "old more new", "old new", false),
            // Nothing is gone, only moved or added to.
            ("markdown", "old", "new old", "old new", false),
            ("markdown", "old", "old new", "**old** new more", false),
        ] {
            let db = edited_note(kind, kept, saved);
            pull(&db, pulled);
            let mut expected = vec![(VersionOrigin::Local, kept.to_string())];
            if keeps {
                expected.insert(0, (VersionOrigin::Local, saved.to_string()));
                expected.insert(0, (VersionOrigin::Remote, pulled.to_string()));
            }
            assert_eq!(versions(&db), expected, "{kept:?}, {saved:?}, {pulled:?}");
        }
    }

    fn save(db: &Db, body: &str) {
        db.with_conn(|c| Ok(c.execute("UPDATE notes SET body = ?1 WHERE id = 'n'", [body])?))
            .unwrap();
    }

    /// The clock was ahead and has been set right since.
    #[test]
    fn a_version_from_a_clock_that_was_ahead_does_not_stay_the_latest() {
        let db = edited_note("markdown", "one", "one");
        db.with_conn(|c| {
            c.execute("UPDATE note_versions SET created = created + 3600000", [])?;
            assert!(capture(c, "n", "markdown", "edited", None, "one two")?.is_some());
            assert!(capture(c, "n", "markdown", "edited", None, "one two")?.is_none());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            versions(&db),
            [
                (VersionOrigin::Local, "one two".to_string()),
                (VersionOrigin::Local, "one".to_string()),
            ]
        );
    }

    /// Compressed off the lock while a pull wrote the newer one down.
    #[test]
    fn a_version_written_down_late_stays_behind_a_newer_one() {
        let db = edited_note("markdown", "one", "one");
        db.with_conn(|c| {
            let mut late = prepare_version(
                Some("one".into()),
                "n",
                NoteKind::Markdown,
                VersionAction::Edited,
                VersionOrigin::Local,
                None,
                "one two",
            )?
            .unwrap();
            late.created -= 1;
            capture(c, "n", "markdown", "edited", None, "one two three")?;
            insert_prepared(c, late)?;
            Ok(())
        })
        .unwrap();
        assert_eq!(versions(&db)[0].1, "one two three");
    }

    /// Two people without a live room, one of whom writes over what the other
    /// just wrote at every pull.
    #[test]
    fn text_overwritten_pull_after_pull_leaves_the_older_versions_their_room() {
        let db = edited_note("markdown", "start", "start");
        let mut expected = vec![(VersionOrigin::Local, "start".to_string())];
        for i in 0..30 {
            save(&db, &format!("start mine{i}"));
            pull(&db, "start");
            expected.insert(0, (VersionOrigin::Local, format!("start mine{i}")));
        }
        expected.insert(0, (VersionOrigin::Remote, "start".to_string()));
        assert_eq!(versions(&db), expected);
    }

    /// Written here again, right after another device had it and took it back.
    #[test]
    fn text_a_recent_version_holds_stays_when_a_pull_overwrites_it() {
        let db = edited_note("markdown", "alpha", "alpha");
        pull(&db, "bravo");
        pull(&db, "alpha");
        save(&db, "bravo");
        pull(&db, "charlie");
        assert_eq!(
            versions(&db),
            [
                (VersionOrigin::Remote, "charlie".to_string()),
                (VersionOrigin::Remote, "bravo".to_string()),
                (VersionOrigin::Local, "alpha".to_string()),
            ]
        );
    }

    #[test]
    fn what_came_after_an_overwriting_pull_is_not_taken_for_an_edit_made_here() {
        let db = edited_note("markdown", "start", "start");
        pull(&db, "start theirs");
        save(&db, "start mine");
        pull(&db, "start other");
        pull(&db, "start last");
        assert_eq!(
            versions(&db),
            [
                (VersionOrigin::Remote, "start last".to_string()),
                (VersionOrigin::Local, "start mine".to_string()),
                (VersionOrigin::Local, "start".to_string()),
            ]
        );
    }

    /// A picture that only the replaced version named is swept, and a full
    /// history loses no version to a step.
    #[test]
    fn a_step_leaves_its_picture_to_the_sweep_and_keeps_a_full_history() {
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO notes (id, title, note_kind, body, created, modified)
                 VALUES ('n', 'N', 'markdown', 'version 0', 1, 1)",
                [],
            )?;
            for i in 0..MAX_VERSIONS_PER_NOTE - 1 {
                capture(c, "n", "markdown", "edited", None, &format!("version {i}"))?;
            }
            Ok(())
        })
        .unwrap();
        let pull = |body: &str| {
            let before = BeforePull::Clean {
                latest: latest_snapshot(&db, "n").unwrap(),
                seq: None,
            };
            db.with_conn(|c| {
                c.execute("UPDATE notes SET body = ?1 WHERE id = 'n'", [body])?;
                // The note's own trigger asks for a sweep too.
                c.execute("DELETE FROM asset_sweep_notes", [])?;
                after_pull(c, "n", before)
            })
            .unwrap()
            .unwrap()
        };
        let ids = || {
            db.with_conn(|c| Ok(list(c, "n")?.into_iter().map(|v| v.id).collect::<Vec<_>>()))
                .unwrap()
        };

        let first = pull("![](mindstream-asset://a_1)");
        let full = ids();
        assert_eq!(full.len() as i64, MAX_VERSIONS_PER_NOTE);
        let next = pull("the picture is gone");
        assert_eq!(next.id, first.id);
        assert_eq!(ids(), full);
        let to_sweep: i64 = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM asset_sweep_notes WHERE note_id = 'n'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(to_sweep, 1);
    }

    /// A caller's transaction, such as a pull's, commits no version whose
    /// cap failed.
    #[test]
    fn a_version_whose_cap_fails_inside_a_transaction_is_not_kept() {
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO notes (id, title, created, modified) VALUES ('n', 'N', 1, 1)",
                [],
            )?;
            for i in 0..MAX_VERSIONS_PER_NOTE {
                capture(c, "n", "markdown", "edited", None, &format!("version {i}"))?;
            }
            c.execute_batch(
                "CREATE TRIGGER refuse_version_delete BEFORE DELETE ON note_versions
                 BEGIN SELECT RAISE(ABORT, 'simulated prune failure'); END;",
            )?;
            let tx = c.unchecked_transaction()?;
            assert!(capture(&tx, "n", "markdown", "edited", None, "over the cap").is_err());
            tx.commit()?;
            assert_eq!(list(c, "n")?.len() as i64, MAX_VERSIONS_PER_NOTE);
            Ok(())
        })
        .unwrap();
    }
}
