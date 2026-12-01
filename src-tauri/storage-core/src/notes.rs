//! Note models and read queries shared by the app and browser worker.
use crate::error::{AppError, AppResult};
use crate::serde_helpers::double_option;
use rusqlite::{
    params,
    types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef},
    Connection, OptionalExtension,
};
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use std::{collections::HashMap, str::FromStr};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum NoteKind {
    #[default]
    Markdown,
    Freeform,
    Ink,
    Pdf,
    Kanban,
    Plugin(String),
}

impl NoteKind {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Markdown => "markdown",
            Self::Freeform => "freeform",
            Self::Ink => "ink",
            Self::Pdf => "pdf",
            Self::Kanban => "kanban",
            Self::Plugin(kind) => kind.as_str(),
        }
    }

    pub fn is_markdown(&self) -> bool {
        self == &Self::Markdown
    }
}

impl FromStr for NoteKind {
    type Err = AppError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "markdown" => Ok(Self::Markdown),
            "freeform" => Ok(Self::Freeform),
            "ink" => Ok(Self::Ink),
            "pdf" => Ok(Self::Pdf),
            "kanban" => Ok(Self::Kanban),
            value if is_valid_plugin_note_kind(value) => Ok(Self::Plugin(value.to_string())),
            _ => Err(AppError::InvalidArg(format!("unknown note kind {value}"))),
        }
    }
}

fn is_note_kind_segment(segment: &str) -> bool {
    if segment.is_empty() {
        return false;
    }
    let mut chars = segment.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        return false;
    }
    let mut last = first;
    for ch in chars {
        if !ch.is_ascii_lowercase() && !ch.is_ascii_digit() && ch != '-' {
            return false;
        }
        last = ch;
    }
    last.is_ascii_lowercase() || last.is_ascii_digit()
}

pub fn is_valid_plugin_note_kind(value: &str) -> bool {
    const PREFIX: &str = "plugin.";
    if value.len() > 160 || !value.starts_with(PREFIX) {
        return false;
    }
    let segments: Vec<&str> = value[PREFIX.len()..].split('.').collect();
    if segments.len() < 3 {
        return false;
    }
    segments.into_iter().all(is_note_kind_segment)
}

impl Serialize for NoteKind {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for NoteKind {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_str(&value).map_err(de::Error::custom)
    }
}

impl From<&str> for NoteKind {
    fn from(value: &str) -> Self {
        Self::from_str(value).unwrap_or(Self::Markdown)
    }
}

impl From<String> for NoteKind {
    fn from(value: String) -> Self {
        Self::from_str(&value).unwrap_or(Self::Markdown)
    }
}

impl PartialEq<&str> for NoteKind {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl ToSql for NoteKind {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.as_str().to_string()))
    }
}

impl FromSql for NoteKind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let raw = value.as_str()?;
        Self::from_str(raw).map_err(|err| FromSqlError::Other(Box::new(err)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteSummary {
    pub id: String,
    pub parent_collection_id: Option<String>,
    pub title: String,
    pub position: i64,
    pub created: String,
    pub modified: String,
    pub tags: Vec<String>,
    pub trashed: bool,
    pub favourite: bool,
    /// True once the note has been pushed to the remote at least once
    /// (i.e. `etebase_uid IS NOT NULL`). The frontend watches this to
    /// know when live collab becomes reachable for a fresh note —
    /// `note_room_info` resolves the room key off the server payload,
    /// which only exists post-push. Doesn't track dirty-ness; a synced
    /// row with unsynced edits still reports `pushed: true`.
    pub pushed: bool,
    /// Discriminator that tells the frontend which editor component to render.
    /// Unknown synced kinds now fail at the DB boundary instead of being treated
    /// as valid typed data.
    #[serde(default = "default_note_kind")]
    pub note_kind: NoteKind,
}

pub fn default_note_kind() -> NoteKind {
    NoteKind::Markdown
}

pub fn default_note_kind_string() -> String {
    default_note_kind().as_str().to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    #[serde(flatten)]
    pub summary: NoteSummary,
    pub body: String,
    /// Encoded yrs Doc state. Empty for never-edited notes. The editor
    /// uses this to hydrate the y-prosemirror Doc on open.
    #[serde(default)]
    pub yrs_state: Vec<u8>,
    /// 1 = legacy Y.Text format, 2 = y-prosemirror XmlFragment.
    /// The editor reads this to decide whether to migrate.
    #[serde(default = "default_payload_schema")]
    pub payload_schema: u32,
    /// The number of the note's latest change to its title or content
    /// (`change_seq`). A save hands it back as `UpdateNote::base_revision`
    /// to say what it was made from.
    #[serde(default)]
    pub revision: i64,
}

fn default_payload_schema() -> u32 {
    1
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateNote {
    pub title: Option<String>,
    pub body: Option<String>,
    pub parent_collection_id: Option<String>,
    /// Optional discriminator. Omitted ⇒ defaults to "markdown" in
    /// `create()`, matching existing call sites that don't know about
    /// kinds. The frontend sets this for non-markdown note variants such
    /// as drawings, ink notes, and imported PDFs.
    #[serde(default)]
    pub note_kind: Option<NoteKind>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateNote {
    pub id: String,
    pub title: Option<String>,
    pub body: Option<String>,
    /// Outer Some => change parent. Inner Option is the new value (None = root).
    /// Outer Some => change parent. Inner Option = the new value
    /// (`Some(id)` to a specific folder, `None` for root).
    /// The custom deserializer is needed because plain
    /// `Option<Option<T>>` collapses `null` into outer `None`,
    /// which would silently turn a 'move to root' into a no-op.
    #[serde(default, deserialize_with = "double_option")]
    pub parent_collection_id: Option<Option<String>>,
    pub position: Option<i64>,
    pub tags: Option<Vec<String>>,
    /// When the live-collab editor is driving the save, it supplies the
    /// yrs Doc state alongside the rendered markdown body. Presence of
    /// this field also flips the row's payload_schema to 2, so future
    /// pushes use the v2 NotePayload format. Absence preserves the
    /// legacy Rust-side "diff old vs new markdown into Y.Text" path.
    #[serde(default)]
    pub yrs_state: Option<Vec<u8>>,
    /// Toggle the favourite bit. Some(true)/Some(false) writes; None
    /// leaves the existing value untouched.
    pub favourite: Option<bool>,
    /// The [`Note::revision`] this edit was made from. When the note has
    /// changed since, as when a sync merged another device's edit under an
    /// open editor, the content is not written over what is there: a state
    /// is merged with the stored one, and a body alone is refused with the
    /// reason `stale_note`, for the caller to load the note and apply its
    /// change again. Without it the save replaces, as an import does.
    #[serde(default)]
    pub base_revision: Option<i64>,
}

pub(crate) fn row_to_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<NoteSummary> {
    let trashed_at: Option<i64> = row.get("trashed_at")?;
    let favourite: i64 = row.get("favourite")?;
    let etebase_uid: Option<String> = row.get("etebase_uid")?;
    Ok(NoteSummary {
        id: row.get("id")?,
        parent_collection_id: row.get("parent_collection_id")?,
        title: row.get("title")?,
        position: row.get("position")?,
        created: crate::time::column(row, "created")?,
        modified: crate::time::column(row, "modified")?,
        tags: Vec::new(),
        trashed: trashed_at.is_some(),
        favourite: favourite != 0,
        pushed: etebase_uid.is_some(),
        note_kind: row.get("note_kind")?,
    })
}

pub fn load_tags(conn: &Connection, note_id: &str) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare("SELECT tag FROM note_tags WHERE note_id = ?1 ORDER BY tag")?;
    let rows = stmt.query_map(params![note_id], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Every note's tags in one pass, keyed by note id.
///
/// [`list`] used to call [`load_tags`] per row, which re-prepared the same
/// statement and ran a query for every note in the vault — and `list` backs
/// `load_tree`, which the frontend refetches after *every* mutation. One
/// grouped scan replaces N+1 round trips under the global connection lock.
///
/// Notes without tags are simply absent from the map; callers default to an
/// empty vec.
fn load_all_tags(conn: &Connection) -> AppResult<HashMap<String, Vec<String>>> {
    let mut stmt = conn.prepare("SELECT note_id, tag FROM note_tags ORDER BY note_id, tag")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for row in rows {
        let (note_id, tag) = row?;
        out.entry(note_id).or_default().push(tag);
    }
    Ok(out)
}

const LIST_ALL_SQL: &str = "SELECT id, parent_collection_id, title, position, created, modified,
        trashed_at, favourite, etebase_uid, note_kind
 FROM notes
 ORDER BY parent_collection_id, position, title";

pub fn list(conn: &Connection, include_trashed: bool) -> AppResult<Vec<NoteSummary>> {
    let sql = if include_trashed {
        LIST_ALL_SQL
    } else {
        "SELECT id, parent_collection_id, title, position, created, modified,
                trashed_at, favourite, etebase_uid, note_kind
         FROM active_notes
         ORDER BY parent_collection_id, position, title"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], row_to_summary)?;
    let mut summaries = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut tags_by_note = load_all_tags(conn)?;
    for s in &mut summaries {
        s.tags = tags_by_note.remove(&s.id).unwrap_or_default();
    }
    Ok(summaries)
}

/// Cheap fetch of just the `yrs_state` blob for a note id, skipping
/// the rest of the row + the serde-derive overhead of building a
/// `Note`. Used by ink-note open (`drawing_show`) to dodge the
/// ~200KB/MB-class IPC cost of shipping a heavy `yrs_state` from
/// SQLite → JS → back across Tauri's JSON-encoded IPC. Returns an
/// empty `Vec` for a missing note or a null yrs_state column —
/// matching the "fresh doc" treatment downstream.
pub fn load_yrs_state(conn: &Connection, id: &str) -> AppResult<Vec<u8>> {
    let state: Option<Option<Vec<u8>>> = conn
        .query_row(
            "SELECT yrs_state FROM notes WHERE id = ?1",
            params![id],
            |row| row.get::<_, Option<Vec<u8>>>(0),
        )
        .optional()?;
    Ok(state.flatten().unwrap_or_default())
}

pub fn load(conn: &Connection, id: &str) -> AppResult<Note> {
    let mut stmt = conn.prepare(
        "SELECT id, parent_collection_id, title, position, created, modified,
                trashed_at, favourite, etebase_uid, note_kind,
                body, yrs_state, payload_schema, change_seq
         FROM notes WHERE id = ?1",
    )?;
    let row_data = stmt
        .query_row(params![id], |row| {
            let summary = row_to_summary(row)?;
            let body: String = row.get("body")?;
            let yrs_state: Option<Vec<u8>> = row.get("yrs_state")?;
            let payload_schema: i64 = row.get("payload_schema")?;
            let revision: i64 = row.get("change_seq")?;
            Ok((summary, body, yrs_state, payload_schema, revision))
        })
        .optional()?;

    match row_data {
        Some((mut summary, body, yrs_state, payload_schema, revision)) => {
            summary.tags = load_tags(conn, id)?;
            Ok(Note {
                summary,
                body,
                yrs_state: yrs_state.unwrap_or_default(),
                payload_schema: payload_schema.max(1) as u32,
                revision,
            })
        }
        None => Err(AppError::NotFound(format!("note {id}"))),
    }
}

use crate::{tags_crdt, yrs_doc};
/// Cheap-write helper for ink notes: merges incoming Yrs bytes into
/// the existing `yrs_state`, then updates JUST that column plus
/// `modified` / `dirty`, no body / tags / parent shuffling.
/// Used by the drawing save worker to flush in-memory `StrokesDoc`
/// bytes to disk without going through the full `update` path
/// (which is shaped for general note updates incl. body diffing,
/// payload-schema bumping, parent moves, …).
///
/// The merge matters because Android/native and desktop web can both
/// produce full-state Yrs updates for the same note. Overwriting here
/// would make the last saver win; applying the incoming state onto
/// the row's current state lets Yjs/Yrs converge instead.
///
/// Returns `Ok(false)` if the note id doesn't exist (caller's
/// pending save has nothing to land on — note was deleted while the
/// debounce was pending). Returns `Ok(true)` on a successful row
/// update.
pub fn save_yrs_state(conn: &mut Connection, id: &str, bytes: &[u8]) -> AppResult<bool> {
    crate::sharing::ensure_note_writable(conn, id)?;
    let now = crate::time::now_ms();
    let tx = conn.transaction()?;
    let existing_row: Option<Option<Vec<u8>>> = tx
        .query_row(
            "SELECT yrs_state FROM notes WHERE id = ?1",
            params![id],
            |row| row.get::<_, Option<Vec<u8>>>(0),
        )
        .optional()?;
    let Some(existing_state) = existing_row else {
        return Ok(false);
    };
    let existing_state = existing_state.unwrap_or_default();
    let (_, normalized) = crate::assets::normalize_asset_ids_for_note(&tx, id, "", Some(bytes))?;
    let bytes = normalized.as_deref().unwrap_or(bytes);
    let merged_state = if existing_state.is_empty() {
        bytes.to_vec()
    } else if bytes.is_empty() {
        existing_state
    } else {
        yrs_doc::merge_remote(&existing_state, bytes)
    };
    tx.execute(
        "UPDATE notes SET yrs_state = ?1, modified = ?2, dirty = 1 WHERE id = ?3",
        params![merged_state, now, id],
    )?;
    crate::assets::register_body_refs(&tx, id, "")?;
    tx.commit()?;
    Ok(true)
}

pub fn create(conn: &Connection, input: CreateNote) -> AppResult<Note> {
    create_as(conn, format!("note_{}", uuid::Uuid::new_v4()), input, None)
}

/// [`create`] for a caller that had to name the note before it existed, and
/// may have its editor document (`payload_schema` 2) already.
pub fn create_as(
    conn: &Connection,
    id: String,
    input: CreateNote,
    yrs_state: Option<Vec<u8>>,
) -> AppResult<Note> {
    crate::sharing::ensure_parent_writable(conn, input.parent_collection_id.as_deref())?;
    let now = crate::time::now_ms();
    let position = next_position(conn, input.parent_collection_id.as_deref())?;
    let title = input.title.unwrap_or_else(|| "Untitled".to_string());
    let body = input.body.unwrap_or_default();
    let note_kind = input.note_kind.unwrap_or_else(default_note_kind);
    // Without a state the live editor (markdown OR freeform) hydrates a
    // fresh Y.Doc on first open and writes the resulting v2 state back
    // through `update`. Pre-seeding a v1 Y.Text here would fight the
    // editor's initialisation, and is meaningless for freeform notes anyway.
    let payload_schema = if yrs_state.is_some() { 2 } else { 1 };
    // If the new note is being created directly under the trash
    // collection (rare in practice — UI normally moves an existing note
    // there), stamp `trashed_at` up front so the retention sweep can
    // age it out. Saves a separate stamping pass through the
    // collections::stamp_trashed_at_on_parent_change helper.
    let trashed_at: Option<i64> =
        if input.parent_collection_id.as_deref() == Some(crate::collections::TRASH_ID) {
            Some(now)
        } else {
            None
        };
    // Inherit the parent folder's share scope so a note created inside a shared
    // folder is routed into that scope's collection (and pulled by recipients)
    // rather than the vault. Root / vault parent → NULL, i.e. vault-local.
    let share_scope_id = match input.parent_collection_id.as_deref() {
        Some(parent) => crate::sharing::collection_scope(conn, parent)?,
        None => None,
    };
    conn.execute(
        "INSERT INTO notes(id, parent_collection_id, title, body, position,
                            created, modified, dirty, note_kind, trashed_at, share_scope_id,
                            yrs_state, payload_schema)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, 1, ?7, ?8, ?9, ?10, ?11)",
        params![
            id,
            input.parent_collection_id,
            title,
            body,
            position,
            now,
            note_kind,
            trashed_at,
            share_scope_id,
            yrs_state,
            payload_schema,
        ],
    )?;
    load(conn, &id)
}

pub fn update(conn: &mut Connection, input: UpdateNote) -> AppResult<Note> {
    crate::sharing::ensure_note_writable(conn, &input.id)?;
    if let Some(parent) = &input.parent_collection_id {
        crate::sharing::ensure_parent_writable(conn, parent.as_deref())?;
    }
    let now = crate::time::now_ms();
    let tx = conn.transaction()?;

    // The edit was made from a revision that is no longer the latest, see
    // `UpdateNote::base_revision`. Asked before anything is written: a title
    // in the same save moves the revision on.
    let stale = match input.base_revision {
        Some(base) if input.body.is_some() || input.yrs_state.is_some() => {
            let latest: i64 = tx.query_row(
                "SELECT change_seq FROM notes WHERE id = ?1",
                params![input.id],
                |r| r.get(0),
            )?;
            latest != base
        }
        _ => false,
    };
    if stale && input.yrs_state.is_none() {
        return Err(AppError::Refused {
            reason: "stale_note",
            message: "The note changed since it was opened.".into(),
        });
    }
    // What a stale state is merged with. Nothing when the save is not stale.
    let stored_state = |tx: &Connection| -> AppResult<Vec<u8>> {
        if !stale {
            return Ok(Vec::new());
        }
        Ok(tx
            .query_row(
                "SELECT yrs_state FROM notes WHERE id = ?1",
                params![input.id],
                |r| r.get::<_, Option<Vec<u8>>>(0),
            )?
            .unwrap_or_default())
    };

    if let Some(title) = &input.title {
        tx.execute(
            "UPDATE notes SET title = ?1, modified = ?2 WHERE id = ?3",
            params![title, now, input.id],
        )?;
    }
    if let Some(new_body) = &input.body {
        let (new_body, supplied_state) = crate::assets::normalize_asset_ids_for_note(
            &tx,
            &input.id,
            new_body,
            input.yrs_state.as_deref(),
        )?;
        // Two paths converge here:
        //   * The live-collab editor supplies its own yrs_state — it
        //     already owns the Doc, has applied the user's keystrokes
        //     through y-prosemirror, and computed the new state directly.
        //     We trust those bytes and stamp payload_schema=2.
        //   * Legacy callers (browser fallback, programmatic edits) just
        //     send the new markdown body. We diff old → new at byte
        //     granularity and replay against the v1 Y.Text Doc for CRDT
        //     correctness on offline-edit reconciliation.
        if let Some(supplied_state) = &supplied_state {
            let supplied_state = match stored_state(&tx)? {
                stored if !stored.is_empty() => yrs_doc::merge_remote(&stored, supplied_state),
                _ => supplied_state.clone(),
            };
            tx.execute(
                "UPDATE notes
                 SET body = ?1, yrs_state = ?2, modified = ?3, payload_schema = 2
                 WHERE id = ?4",
                params![new_body, supplied_state, now, input.id],
            )?;
        } else {
            let (old_body, old_state) = tx.query_row(
                "SELECT body, yrs_state FROM notes WHERE id = ?1",
                params![input.id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<Vec<u8>>>(1)?)),
            )?;
            let base_state = match old_state {
                Some(s) if !s.is_empty() => s,
                _ => yrs_doc::init_with_markdown(&old_body),
            };
            let new_state = yrs_doc::apply_local_edit(&base_state, &old_body, &new_body);
            // The diff path produces a Y.Text "body" doc — the v1 NotePayload
            // shape — so any row that gets here has to be marked v1, even if
            // it was previously a v2 (y-prosemirror) row. Otherwise the next
            // editor open would see payload_schema=2 + a v1-shaped state,
            // try to hydrate it as XmlFragment, get nothing, and silently
            // fall back to the body field. Stamping the schema keeps row
            // metadata in sync with the bytes we actually wrote.
            tx.execute(
                "UPDATE notes
                 SET body = ?1, yrs_state = ?2, modified = ?3, payload_schema = 1
                 WHERE id = ?4",
                params![new_body, new_state, now, input.id],
            )?;
        }
        // Claim every asset the new body mentions. Additive only — an image
        // the user just deleted keeps its (now stale) row until the
        // reconciliation sweep, because the authoritative check also has to
        // read the note's history snapshots and that is far too expensive to
        // do on a save. See assets::register_body_refs.
        crate::assets::register_body_refs(&tx, &input.id, &new_body)?;
    } else if let Some(supplied_state) = &input.yrs_state {
        // Editor supplies a fresh yrs_state but no body — used by
        // note kinds whose document content lives entirely in the
        // CRDT and has no body equivalent (ink notes from C2 of the
        // native-egui-layer roadmap; future shape-only kinds). We
        // trust the supplied bytes verbatim; nothing about the
        // payload_schema discriminator (markdown v1 / v2) applies
        // here so we leave it alone.
        let body: String = tx.query_row(
            "SELECT body FROM notes WHERE id = ?1",
            params![input.id],
            |r| r.get(0),
        )?;
        let (_, normalized_state) = crate::assets::normalize_asset_ids_for_note(
            &tx,
            &input.id,
            &body,
            Some(supplied_state),
        )?;
        let state = match (normalized_state, stored_state(&tx)?) {
            (Some(state), stored) if !stored.is_empty() => {
                Some(yrs_doc::merge_remote(&stored, &state))
            }
            (state, _) => state,
        };
        tx.execute(
            "UPDATE notes
             SET yrs_state = ?1, modified = ?2
             WHERE id = ?3",
            params![state, now, input.id],
        )?;
    }
    crate::assets::register_body_refs(&tx, &input.id, "")?;
    if let Some(parent) = &input.parent_collection_id {
        let was_in = crate::placements::folder_of(&tx, "notes", &input.id)?;
        tx.execute(
            "UPDATE notes SET parent_collection_id = ?1, modified = ?2 WHERE id = ?3",
            params![parent, now, input.id],
        )?;
        // Mirror of the collection path: stamp `trashed_at` when the note
        // moves into the trash, clear it on the way out.
        crate::collections::stamp_trashed_at_on_parent_change(
            &tx,
            crate::collections::TrashTable::Notes,
            &input.id,
            parent.as_deref(),
            now,
        )?;
        // Re-home the note (and its assets) if the move crossed a share-scope
        // boundary — same reasoning as the collection move path. A note is
        // never a share anchor, so no anchor guard is needed here.
        let new_scope = match parent.as_deref() {
            Some(parent_id) => crate::sharing::collection_scope(&tx, parent_id)?,
            None => None,
        };
        let old_scope = crate::sharing::note_scope(&tx, &input.id)?;
        if new_scope != old_scope {
            crate::sharing::rehome_note_subtree(&tx, &input.id, new_scope.as_deref())?;
        } else {
            crate::placements::moved_within(&tx, "notes", &input.id, was_in.as_deref())?;
        }
    }
    if let Some(position) = input.position {
        tx.execute(
            "UPDATE notes SET position = ?1, modified = ?2 WHERE id = ?3",
            params![position, now, input.id],
        )?;
    }
    if let Some(tags) = &input.tags {
        let old_tags = load_tags(&tx, &input.id)?;
        let old_tags_state: Vec<u8> = tx
            .query_row(
                "SELECT tags_state FROM notes WHERE id = ?1",
                params![input.id],
                |r| r.get::<_, Option<Vec<u8>>>(0),
            )?
            .unwrap_or_default();
        let tags_state = tags_crdt::apply_full_list(&old_tags_state, &old_tags, tags);
        tx.execute(
            "DELETE FROM note_tags WHERE note_id = ?1",
            params![input.id],
        )?;
        let mut stmt = tx.prepare("INSERT INTO note_tags(note_id, tag) VALUES (?1, ?2)")?;
        for tag in tags {
            stmt.execute(params![input.id, tag])?;
        }
        drop(stmt);
        tx.execute(
            "UPDATE notes SET tags_state = ?1, modified = ?2 WHERE id = ?3",
            params![tags_state, now, input.id],
        )?;
    }
    if let Some(fav) = input.favourite {
        tx.execute(
            "UPDATE notes SET favourite = ?1, modified = ?2 WHERE id = ?3",
            params![fav as i64, now, input.id],
        )?;
    }
    // Any update is a sync candidate. Doing this once at the end keeps the
    // per-field UPDATEs above unchanged and avoids a half-marked row if one
    // of them no-ops (e.g. UpdateNote with everything None).
    tx.execute(
        "UPDATE notes SET dirty = 1 WHERE id = ?1",
        params![input.id],
    )?;

    tx.commit()?;
    load(conn, &input.id)
}

/// Move a note to the trash, as a batch move there does: out of a shared
/// folder it goes to the vault, whose trash it is, and the move is written
/// down.
pub fn trash(conn: &Connection, id: &str) -> AppResult<()> {
    crate::sharing::ensure_note_writable(conn, id)?;
    let now = crate::time::now_ms();
    crate::tree_batch::move_note(conn, id, Some(crate::collections::TRASH_ID), now)
}

/// Take a note out of the trash, back into the folder it was in when it
/// went there if it can still go there. See `tree_batch::restore_target`.
pub fn restore(conn: &Connection, id: &str) -> AppResult<()> {
    crate::sharing::ensure_note_writable(conn, id)?;
    let now = crate::time::now_ms();
    let origin = crate::tree_batch::trashed_from(conn, "notes", id)?;
    let target = crate::tree_batch::restore_target(conn, origin, None)?;
    let was_in = crate::placements::folder_of(conn, "notes", id)?;
    let n = conn.execute(
        "UPDATE notes SET parent_collection_id = ?1, trashed_at = NULL, modified = ?2, dirty = 1 WHERE id = ?3",
        params![target, now, id],
    )?;
    if n == 0 {
        return Err(AppError::NotFound(format!("note {id}")));
    }
    if !crate::tree_batch::rehome_note_if_scope_changed(conn, id, target.as_deref())? {
        crate::placements::moved_within(conn, "notes", id, was_in.as_deref())?;
    }
    Ok(())
}

pub fn purge(conn: &Connection, id: &str) -> AppResult<()> {
    crate::sharing::ensure_note_writable(conn, id)?;
    if conn.is_autocommit() {
        let tx = conn.unchecked_transaction()?;
        purge(&tx, id)?;
        tx.commit()?;
        return Ok(());
    }
    crate::placements::deleted(conn, "notes", id)?;
    purge_unrecorded(conn, id)
}

/// [`purge`] with nothing written down, for sync, which deletes a row
/// because of a record.
pub fn purge_unrecorded(conn: &Connection, id: &str) -> AppResult<()> {
    let etebase_uid: Option<String> = conn
        .query_row(
            "SELECT etebase_uid FROM notes WHERE id = ?1",
            params![id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten();
    if let Some(uid) = etebase_uid {
        crate::tombstones::queue_tombstone(conn, "note", &uid)?;
    }

    // Release this note's claim on its assets BEFORE the DELETE, while both
    // the reference rows and the assets' etebase_uids are still readable.
    //
    // Assets no longer cascade off the owning note (see the assets module
    // docs): an image pasted into two notes has to survive the first one
    // being purged. `release_note_assets` deletes only what nothing else
    // references, tombstones those, and re-anchors the survivors.
    crate::assets::release_note_assets(conn, id)?;

    let n = conn.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
    if n == 0 {
        return Err(AppError::NotFound(format!("note {id}")));
    }
    Ok(())
}

pub fn next_position(conn: &Connection, parent: Option<&str>) -> AppResult<i64> {
    let max: Option<i64> = if let Some(p) = parent {
        conn.query_row(
            "SELECT MAX(position) FROM notes WHERE parent_collection_id = ?1",
            params![p],
            |r| r.get(0),
        )
        .optional()?
        .flatten()
    } else {
        conn.query_row(
            "SELECT MAX(position) FROM notes WHERE parent_collection_id IS NULL",
            [],
            |r| r.get(0),
        )
        .optional()?
        .flatten()
    };
    Ok(max.unwrap_or(-1) + 1)
}

#[cfg(test)]
mod list_tests {
    use super::*;

    fn plan(conn: &Connection, sql: &str) -> String {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let rows = stmt.query_map([], |row| row.get::<_, String>(3)).unwrap();
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .join("\n")
    }

    /// The tree's listing. A summary column missing from idx_notes_summary
    /// sends it back through every note body, which made large vaults slow
    /// to open.
    #[test]
    fn summaries_are_listed_from_the_covering_index() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let plan = plan(&conn, LIST_ALL_SQL);
        assert_eq!(plan, "SCAN notes USING COVERING INDEX idx_notes_summary");
    }
}
