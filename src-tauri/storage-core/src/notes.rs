//! Note models and read queries shared by the app and browser worker.
use crate::error::{AppError, AppResult};
use crate::serde_helpers::double_option;
use rusqlite::{
    params,
    types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef},
    Connection, OptionalExtension,
};
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use std::{
    collections::{HashMap, HashSet},
    str::FromStr,
};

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

    /// Whether the note's content is the document in `yrs_state`, with `body`
    /// only the text or the attachment it names. The body is the content of
    /// the other kinds, and their editor document can be made from it.
    fn is_document(&self) -> bool {
        !matches!(self, Self::Markdown | Self::Plugin(_))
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
    /// The space the note belongs to, `vault` or a shared folder's uid. It
    /// decides who may restore or purge the note, not the folder it is in.
    #[serde(default)]
    pub space_id: String,
    /// Marked by this account, see `favourites`.
    pub favourite: bool,
    /// True while the note has an item in its space (`sync_items`), from its
    /// first push or pull on. The frontend watches this to
    /// know when live collab becomes reachable for a fresh note —
    /// `note_room_info` resolves the room key off the server payload,
    /// which only exists post-push. Says nothing of unsent edits: a synced
    /// row with unsynced edits still reports `pushed: true`.
    pub pushed: bool,
    /// Discriminator that tells the frontend which editor component to render.
    /// Unknown synced kinds now fail at the DB boundary instead of being treated
    /// as valid typed data.
    #[serde(default = "default_note_kind")]
    pub note_kind: NoteKind,
    /// Of a version this app cannot write (`note_schema`): shown read-only,
    /// with a request to update.
    #[serde(default)]
    pub newer_version: bool,
    /// A Markdown note kept as a Folio block tree (`note_schema::FOLIO`).
    #[serde(default)]
    pub folio: bool,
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
    /// The number of the note's latest change to its title or content
    /// (`change_seq`). A save hands it back as `UpdateNote::base_revision`
    /// to say what it was made from.
    #[serde(default)]
    pub revision: i64,
}

/// What a save answers: the note as [`Note`], with its state only when that is
/// not the one sent. It then holds what the save was merged with, which the
/// editor has to take in before it saves again.
#[derive(Debug, Clone, Serialize)]
pub struct SavedNote {
    #[serde(flatten)]
    pub summary: NoteSummary,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub yrs_state: Option<Vec<u8>>,
    pub revision: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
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
    /// Written with the note, so it never exists untagged.
    #[serde(default)]
    pub tags: Vec<String>,
    /// One plugin's data, written with the note, so a note found by it
    /// never exists unmarked.
    #[serde(default)]
    pub plugin_data: Option<crate::plugin_data::Initial>,
    /// A Markdown note kept as a Folio block tree, seeded from the body here.
    #[serde(default)]
    pub folio: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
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
    /// The editor's yrs Doc state, sent beside the rendered body. Without
    /// it, a plugin document's body is diffed into its Y.Text, and a
    /// Markdown note that has a state refuses the body (see [`update`]).
    #[serde(default)]
    pub yrs_state: Option<Vec<u8>>,
    /// The [`Note::revision`] this edit was made from. When the note has
    /// changed since, as when a sync merged another device's edit under an
    /// open editor, the content is not written over what is there: a state
    /// is merged with the stored one, and a body alone is refused with the
    /// reason `stale_note`, for the caller to load the note and apply its
    /// change again. Without it the save replaces, as an import does.
    #[serde(default)]
    pub base_revision: Option<i64>,
    /// The version `yrs_state` is of, from an editor that may have converted
    /// the note. It raises the note's version and never lowers it; what the
    /// note held before goes into its history.
    #[serde(default)]
    pub payload_schema: Option<i64>,
}

pub(crate) fn row_to_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<NoteSummary> {
    let trashed_at: Option<i64> = row.get("trashed_at")?;
    Ok(NoteSummary {
        id: row.get("id")?,
        parent_collection_id: row.get("parent_collection_id")?,
        title: row.get("title")?,
        position: row.get("position")?,
        created: crate::time::column(row, "created")?,
        modified: crate::time::column(row, "modified")?,
        tags: Vec::new(),
        trashed: trashed_at.is_some(),
        space_id: row.get("space_id")?,
        favourite: row.get("favourite")?,
        pushed: row.get("pushed")?,
        newer_version: !crate::note_schema::is_known(
            &row.get::<_, String>("note_kind")?,
            row.get("payload_schema")?,
        ),
        folio: crate::note_schema::is_folio(
            &row.get::<_, String>("note_kind")?,
            row.get("payload_schema")?,
        ),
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
fn col_str<'a>(row: &'a rusqlite::Row<'_>, idx: usize) -> AppResult<&'a str> {
    row.get_ref(idx)?.as_str().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
            .into()
    })
}

fn col_opt_str<'a>(row: &'a rusqlite::Row<'_>, idx: usize) -> AppResult<Option<&'a str>> {
    row.get_ref(idx)?.as_str_or_null().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
            .into()
    })
}

fn col_opt_i64(row: &rusqlite::Row<'_>, idx: usize) -> AppResult<Option<i64>> {
    row.get_ref(idx)?.as_i64_or_null().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Integer, Box::new(e))
            .into()
    })
}

/// Compact tag index for every note in one scan.
///
/// Stores each unique tag string once in `interned`, packs all per-note tag
/// indices into one flat `Vec<u32>`, and maps each note id to its `(start, len)`
/// slice in `indices`. Avoids duplicating tag strings and allocating a `Vec`
/// per note during large-vault tree snapshots.
struct TagTable {
    interned: Vec<String>,
    indices: Vec<u32>,
    ranges: HashMap<Box<str>, (u32, u32)>,
}

impl TagTable {
    fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    fn len(&self) -> usize {
        self.ranges.len()
    }

    fn tags_for<'a>(&'a self, note_id: &str) -> impl Iterator<Item = &'a str> + 'a {
        let slice = self
            .ranges
            .get(note_id)
            .map(|&(start, len)| &self.indices[start as usize..(start + len) as usize])
            .unwrap_or(&[]);
        slice
            .iter()
            .map(|&idx| self.interned[idx as usize].as_str())
    }

    fn owned_tags_for(&self, note_id: &str) -> Vec<String> {
        let Some(&(start, len)) = self.ranges.get(note_id) else {
            return Vec::new();
        };
        let slice = &self.indices[start as usize..(start + len) as usize];
        let mut out = Vec::with_capacity(slice.len());
        for &idx in slice {
            out.push(self.interned[idx as usize].clone());
        }
        out
    }
}

fn load_all_tags(conn: &Connection) -> AppResult<TagTable> {
    // PRIMARY KEY (note_id, tag) serves this order directly from the index,
    // so consecutive rows for one note are adjacent and already tag-sorted.
    let mut stmt = conn.prepare("SELECT note_id, tag FROM note_tags ORDER BY note_id, tag")?;
    let mut rows = stmt.query([])?;
    let mut interned: Vec<String> = Vec::new();
    let mut tag_ids: HashMap<String, u32> = HashMap::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut ranges: HashMap<Box<str>, (u32, u32)> = HashMap::new();
    let mut current_id: Option<String> = None;
    let mut current_start: u32 = 0;
    while let Some(row) = rows.next()? {
        let note_id = col_str(row, 0)?;
        let tag = col_str(row, 1)?;
        let tag_idx = if let Some(&idx) = tag_ids.get(tag) {
            idx
        } else {
            let idx = interned.len() as u32;
            let owned = tag.to_string();
            interned.push(owned.clone());
            tag_ids.insert(owned, idx);
            idx
        };
        if current_id.as_deref() != Some(note_id) {
            if let Some(prev_id) = current_id.replace(note_id.to_string()) {
                let len = indices.len() as u32 - current_start;
                ranges.insert(prev_id.into_boxed_str(), (current_start, len));
            }
            current_start = indices.len() as u32;
        }
        indices.push(tag_idx);
    }
    if let Some(prev_id) = current_id {
        let len = indices.len() as u32 - current_start;
        ranges.insert(prev_id.into_boxed_str(), (current_start, len));
    }
    Ok(TagTable {
        interned,
        indices,
        ranges,
    })
}

fn load_favourite_ids(conn: &Connection) -> AppResult<HashSet<String>> {
    let mut stmt = conn.prepare("SELECT id FROM favourites")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<HashSet<_>>>()?)
}

fn load_pushed_note_ids(conn: &Connection) -> AppResult<HashSet<String>> {
    let mut stmt =
        conn.prepare("SELECT row_id FROM sync_items WHERE kind = 'note' AND state = 'live'")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<HashSet<_>>>()?)
}

const LIST_ALL_SQL: &str = "SELECT id, parent_collection_id, title, position, created, modified,
        trashed_at, space_id, note_kind, payload_schema
 FROM notes
 ORDER BY parent_collection_id, position, title";

const LIST_ACTIVE_SQL: &str = "SELECT id, parent_collection_id, title, position, created, modified,
        trashed_at, space_id, note_kind, payload_schema
 FROM active_notes
 ORDER BY parent_collection_id, position, title";

fn list_with_sql(conn: &Connection, sql: &str) -> AppResult<Vec<NoteSummary>> {
    let favourites = load_favourite_ids(conn)?;
    let pushed = load_pushed_note_ids(conn)?;
    let tags_by_note = load_all_tags(conn)?;
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |row| {
        let id: String = row.get(0)?;
        let trashed_at: Option<i64> = row.get(6)?;
        let note_kind_raw: String = row.get(8)?;
        let payload_schema: Option<i64> = row.get(9)?;
        let newer_version = !crate::note_schema::is_known(&note_kind_raw, payload_schema);
        let folio = crate::note_schema::is_folio(&note_kind_raw, payload_schema);
        let note_kind = NoteKind::from_str(&note_kind_raw).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(8, rusqlite::types::Type::Text, Box::new(err))
        })?;
        let is_fav = !favourites.is_empty() && favourites.contains(&id);
        let is_pushed = !pushed.is_empty() && pushed.contains(&id);
        let tags = if tags_by_note.is_empty() {
            Vec::new()
        } else {
            tags_by_note.owned_tags_for(&id)
        };
        Ok(NoteSummary {
            id,
            parent_collection_id: row.get(1)?,
            title: row.get(2)?,
            position: row.get(3)?,
            created: crate::time::to_rfc3339(row.get(4)?),
            modified: crate::time::to_rfc3339(row.get(5)?),
            tags,
            trashed: trashed_at.is_some(),
            space_id: row.get(7)?,
            favourite: is_fav,
            pushed: is_pushed,
            note_kind,
            newer_version,
            folio,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn list(conn: &Connection, include_trashed: bool) -> AppResult<Vec<NoteSummary>> {
    list_with_sql(
        conn,
        if include_trashed {
            LIST_ALL_SQL
        } else {
            LIST_ACTIVE_SQL
        },
    )
}

fn push_json_str(out: &mut Vec<u8>, s: &str) -> AppResult<()> {
    let bytes = s.as_bytes();
    if bytes.iter().all(|&b| b >= 0x20 && b != b'"' && b != b'\\') {
        out.push(b'"');
        out.extend_from_slice(bytes);
        out.push(b'"');
        return Ok(());
    }
    serde_json::to_writer(out, s)
        .map_err(|e| AppError::InvalidArg(format!("Cannot encode string: {e}")))
}

fn push_json_rfc3339(out: &mut Vec<u8>, ms: i64) {
    out.push(b'"');
    if let Some(buf) = crate::time::format_rfc3339_buf(ms) {
        out.extend_from_slice(&buf);
    } else {
        out.extend_from_slice(crate::time::to_rfc3339(ms).as_bytes());
    }
    out.push(b'"');
}

fn push_json_i64(out: &mut Vec<u8>, value: i64) {
    use std::io::Write;
    let _ = write!(out, "{value}");
}

/// Streams every note summary directly into a JSON array in `out` without
/// allocating intermediate `NoteSummary` structs or per-row `String`s.
/// Produces the exact same JSON representation as `serde_json::to_string(&list(conn, true)?)`.
pub fn write_all_summaries_json(conn: &Connection, out: &mut Vec<u8>) -> AppResult<()> {
    write_all_summaries_json_mode(conn, out, false)
}

/// Streams every note summary in a compact JSON representation that omits
/// default-valued fields (`parent_collection_id: null`, `position: 0`,
/// `modified == created`, `tags: []`, `trashed: false`, `space_id: "vault"`,
/// `favourite: false`, `pushed: false`, `note_kind: "markdown"`,
/// `newer_version: false`, `folio: false`). Used by `load_tree` to cut peak wire and parser
/// memory roughly in half on large vaults.
pub fn write_all_summaries_compact_json(conn: &Connection, out: &mut Vec<u8>) -> AppResult<()> {
    write_all_summaries_json_mode(conn, out, true)
}

fn write_all_summaries_json_mode(
    conn: &Connection,
    out: &mut Vec<u8>,
    compact: bool,
) -> AppResult<()> {
    let favourites = load_favourite_ids(conn)?;
    let pushed = load_pushed_note_ids(conn)?;
    let tags_by_note = load_all_tags(conn)?;
    if !tags_by_note.is_empty() {
        let per_row = if compact { 180 } else { 420 };
        out.reserve(tags_by_note.len().saturating_mul(per_row));
    }
    let mut stmt = conn.prepare(LIST_ALL_SQL)?;
    let mut rows = stmt.query([])?;
    out.push(b'[');
    let mut first = true;
    while let Some(row) = rows.next()? {
        let id = col_str(row, 0)?;
        let parent = col_opt_str(row, 1)?;
        let title = col_str(row, 2)?;
        let position: i64 = row.get(3)?;
        let created_ms: i64 = row.get(4)?;
        let modified_ms: i64 = row.get(5)?;
        let trashed = col_opt_i64(row, 6)?.is_some();
        let space_id = col_str(row, 7)?;
        let note_kind_raw = col_str(row, 8)?;
        let payload_schema = col_opt_i64(row, 9)?;
        // Validate note_kind identically to `list_with_sql`.
        if !matches!(
            note_kind_raw,
            "markdown" | "freeform" | "ink" | "pdf" | "kanban"
        ) && !is_valid_plugin_note_kind(note_kind_raw)
        {
            return Err(AppError::InvalidArg(format!(
                "unknown note kind {note_kind_raw}"
            )));
        }
        let newer_version = !crate::note_schema::is_known(note_kind_raw, payload_schema);
        let folio = crate::note_schema::is_folio(note_kind_raw, payload_schema);
        let is_fav = !favourites.is_empty() && favourites.contains(id);
        let is_pushed = !pushed.is_empty() && pushed.contains(id);

        if !first {
            out.push(b',');
        }
        first = false;

        out.extend_from_slice(br#"{"id":"#);
        push_json_str(out, id)?;
        if !compact || parent.is_some() {
            out.extend_from_slice(br#","parent_collection_id":"#);
            match parent {
                Some(p) => push_json_str(out, p)?,
                None => out.extend_from_slice(b"null"),
            }
        }
        out.extend_from_slice(br#","title":"#);
        push_json_str(out, title)?;
        if !compact || position != 0 {
            out.extend_from_slice(br#","position":"#);
            push_json_i64(out, position);
        }
        out.extend_from_slice(br#","created":"#);
        push_json_rfc3339(out, created_ms);
        if !compact || modified_ms != created_ms {
            out.extend_from_slice(br#","modified":"#);
            push_json_rfc3339(out, modified_ms);
        }
        let has_tags = !tags_by_note.is_empty() && tags_by_note.ranges.contains_key(id);
        if !compact || has_tags {
            out.extend_from_slice(br#","tags":["#);
            if has_tags {
                for (idx, tag) in tags_by_note.tags_for(id).enumerate() {
                    if idx > 0 {
                        out.push(b',');
                    }
                    push_json_str(out, tag)?;
                }
            }
            out.push(b']');
        }
        if compact {
            if trashed {
                out.extend_from_slice(br#","trashed":true"#);
            }
            if space_id != "vault" {
                out.extend_from_slice(br#","space_id":"#);
                push_json_str(out, space_id)?;
            }
            if is_fav {
                out.extend_from_slice(br#","favourite":true"#);
            }
            if is_pushed {
                out.extend_from_slice(br#","pushed":true"#);
            }
            if note_kind_raw != "markdown" {
                out.extend_from_slice(br#","note_kind":"#);
                push_json_str(out, note_kind_raw)?;
            }
            if newer_version {
                out.extend_from_slice(br#","newer_version":true"#);
            }
            if folio {
                out.extend_from_slice(br#","folio":true"#);
            }
            out.push(b'}');
        } else {
            out.extend_from_slice(if trashed {
                br#","trashed":true,"space_id":"#
            } else {
                br#","trashed":false,"space_id":"#
            });
            push_json_str(out, space_id)?;
            out.extend_from_slice(match (is_fav, is_pushed) {
                (false, false) => br#","favourite":false,"pushed":false,"note_kind":"#,
                (false, true) => br#","favourite":false,"pushed":true,"note_kind":"#,
                (true, false) => br#","favourite":true,"pushed":false,"note_kind":"#,
                (true, true) => br#","favourite":true,"pushed":true,"note_kind":"#,
            });
            push_json_str(out, note_kind_raw)?;
            out.extend_from_slice(if newer_version {
                br#","newer_version":true"#
            } else {
                br#","newer_version":false"#
            });
            out.extend_from_slice(if folio {
                br#","folio":true}"#
            } else {
                br#","folio":false}"#
            });
        }
    }
    out.push(b']');
    Ok(())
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

/// The id of a copy that keeps `body` of the note `note_id`. Every device
/// that copies the same text gives it the same id, so two devices holding
/// the same leftover make one copy, and a device that sees it later finds
/// it instead of making another.
pub fn copy_id(note_id: &str, body: &str) -> String {
    format!("note_{}", derived_uuid(&[note_id, body]))
}

/// Whether `id` is one [`copy_id`] gives: its uuid is the custom version 8,
/// which no other note id has.
pub fn is_copy_id(id: &str) -> bool {
    id.strip_prefix("note_")
        .and_then(|uuid| uuid::Uuid::parse_str(uuid).ok())
        .is_some_and(|uuid| uuid.get_version_num() == 8)
}

fn derived_uuid(parts: &[&str]) -> uuid::Uuid {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            hash.update([0]);
        }
        hash.update(part);
    }
    let digest = hash.finalize();
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

/// The columns [`row_to_summary`] reads.
const SUMMARY_COLUMNS: &str = "id, parent_collection_id, title, position, created, modified,
        trashed_at, space_id,
        EXISTS(SELECT 1 FROM favourites f WHERE f.id = notes.id) AS favourite,
        note_kind, payload_schema,
        EXISTS(SELECT 1 FROM sync_items s
                WHERE s.kind = 'note' AND s.row_id = notes.id AND s.state = 'live')
            AS pushed";

/// The note `id` as [`list`] gives it.
pub fn summary(conn: &Connection, id: &str) -> AppResult<NoteSummary> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {SUMMARY_COLUMNS} FROM notes WHERE id = ?1"
    ))?;
    let summary = stmt.query_row(params![id], row_to_summary).optional()?;
    let mut summary = summary.ok_or_else(|| AppError::NotFound(format!("note {id}")))?;
    summary.tags = load_tags(conn, id)?;
    Ok(summary)
}

pub fn load(conn: &Connection, id: &str) -> AppResult<Note> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SUMMARY_COLUMNS}, body, yrs_state, change_seq FROM notes WHERE id = ?1"
    ))?;
    let row_data = stmt
        .query_row(params![id], |row| {
            let summary = row_to_summary(row)?;
            let body: String = row.get("body")?;
            let yrs_state: Option<Vec<u8>> = row.get("yrs_state")?;
            let revision: i64 = row.get("change_seq")?;
            Ok((summary, body, yrs_state, revision))
        })
        .optional()?;

    match row_data {
        Some((mut summary, body, yrs_state, revision)) => {
            summary.tags = load_tags(conn, id)?;
            Ok(Note {
                summary,
                body,
                yrs_state: yrs_state.unwrap_or_default(),
                revision,
            })
        }
        None => Err(AppError::NotFound(format!("note {id}"))),
    }
}

/// Refuse a note this device does not have.
pub fn ensure_exists(conn: &Connection, id: &str) -> AppResult<()> {
    let found = conn
        .query_row("SELECT 1 FROM notes WHERE id = ?1", params![id], |_| Ok(()))
        .optional()?;
    found.ok_or_else(|| AppError::NotFound(format!("note {id}")))
}

use crate::{tags_crdt, yrs_doc};
/// Cheap-write helper for ink notes: merges incoming Yrs bytes into
/// the existing `yrs_state`, then updates JUST that column plus
/// `modified`, no body / tags / parent shuffling.
/// Used by the drawing save worker to flush in-memory `StrokesDoc`
/// bytes to disk without going through the full `update` path
/// (which is shaped for general note updates incl. body diffing,
/// parent moves, …).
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
    let merged_state = if existing_state.is_empty() {
        bytes.to_vec()
    } else if bytes.is_empty() {
        existing_state
    } else {
        yrs_doc::merge_remote(&existing_state, bytes)
    };
    tx.execute(
        "UPDATE notes SET yrs_state = ?1, modified = ?2 WHERE id = ?3",
        params![merged_state, now, id],
    )?;
    crate::assets::register_body_refs(&tx, id, "")?;
    tx.commit()?;
    Ok(true)
}

pub fn create(conn: &Connection, input: CreateNote) -> AppResult<Note> {
    create_as(conn, format!("note_{}", uuid::Uuid::new_v4()), input, None)
}

/// [`create`] for a note made from the note `source`, such as a template. A
/// kind whose content is its editor document gets a copy of the document and
/// its text, whatever body `input` has; the others start from that body. In
/// another space than `source` it takes copies of the attachments it shows,
/// and of those a sync has yet to bring once they are here.
pub fn create_from(conn: &Connection, mut input: CreateNote, source: &str) -> AppResult<Note> {
    let tx = conn.unchecked_transaction()?;
    type Source = (NoteKind, String, Option<Vec<u8>>, String, Option<i64>);
    let found: Option<Source> = tx
        .query_row(
            "SELECT note_kind, body, yrs_state, space_id, payload_schema FROM notes WHERE id = ?1",
            params![source],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((kind, body, state, from, version)) = found else {
        let note = create(&tx, input)?;
        tx.commit()?;
        return Ok(note);
    };
    let mut document = None;
    if kind.is_document() && input.note_kind.as_ref() == Some(&kind) {
        if !crate::note_schema::content_writable(&tx, source)? {
            return Err(crate::note_schema::unknown_version());
        }
        document = state
            .filter(|state| !state.is_empty())
            .map(|state| {
                yrs_doc::copy(&state).ok_or_else(|| {
                    AppError::InvalidArg(format!("the document of note {source} cannot be read"))
                })
            })
            .transpose()?;
        input.body = Some(body);
    }
    let copied = document.is_some();
    let id = format!("note_{}", uuid::Uuid::new_v4());
    let note = create_as(&tx, id.clone(), input, document)?;
    if copied && version.is_some() {
        crate::note_schema::write_converted(&tx, &id, || {
            tx.execute(
                "UPDATE notes SET payload_schema = ?2 WHERE id = ?1",
                params![id, version],
            )?;
            Ok(())
        })?;
    }
    if note.summary.space_id != from {
        crate::sharing::bring_shown_assets(&tx, &id, &from)?;
        crate::sharing::await_assets(&tx, &id, source, &from, crate::assets::shown_by(&tx, &id)?)?;
    }
    let note = load(&tx, &id)?;
    tx.commit()?;
    Ok(note)
}

/// [`create`] for a caller that had to name the note before it existed, and
/// may have its editor document already.
pub fn create_as(
    conn: &Connection,
    id: String,
    input: CreateNote,
    yrs_state: Option<Vec<u8>>,
) -> AppResult<Note> {
    // Tags, plugin data and the attachments the body shows go in with the row.
    if conn.is_autocommit() {
        let tx = conn.unchecked_transaction()?;
        let note = create_as(&tx, id, input, yrs_state)?;
        tx.commit()?;
        return Ok(note);
    }
    crate::sharing::ensure_parent_writable(conn, input.parent_collection_id.as_deref())?;
    let now = crate::time::now_ms();
    let position = next_position(conn, input.parent_collection_id.as_deref())?;
    let title = input.title.unwrap_or_else(|| "Untitled".to_string());
    let body = input.body.unwrap_or_default();
    let note_kind = input.note_kind.unwrap_or_else(default_note_kind);
    // Inherit the parent folder's share scope so a note created inside a shared
    // folder is routed into that scope's collection (and pulled by recipients)
    // rather than the vault. Root / vault parent → the vault.
    let scope = match input.parent_collection_id.as_deref() {
        Some(parent) => crate::sharing::collection_scope(conn, parent)?,
        None => None,
    };
    let folio = input.folio && note_kind.is_markdown();
    // A plugin document goes up with its text history from the start. A
    // Folio note gets its one seed here, see `yrs_doc::folio::seed`.
    let yrs_state = yrs_state.or_else(|| {
        if folio {
            Some(yrs_doc::folio::seed(&body))
        } else {
            (matches!(note_kind, NoteKind::Plugin(_)) && !body.is_empty())
                .then(|| yrs_doc::seed(&id, &body))
        }
    });
    let payload_schema = folio.then_some(crate::note_schema::FOLIO);
    let tags_state = (!input.tags.is_empty()).then(|| tags_crdt::init(&input.tags));
    let tags = tags_state
        .as_deref()
        .map(tags_crdt::tags)
        .unwrap_or_default();
    let plugin_data_state = input
        .plugin_data
        .as_ref()
        .map(crate::plugin_data::initial_state)
        .transpose()?;
    conn.execute(
        "INSERT INTO notes(id, parent_collection_id, title, body, position,
                            created, modified, note_kind, space_id, yrs_state, tags_state,
                            plugin_data_state, payload_schema)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            id,
            input.parent_collection_id,
            title,
            body,
            position,
            now,
            note_kind,
            crate::spaces::id(scope.as_deref()),
            yrs_state,
            tags_state,
            plugin_data_state,
            payload_schema,
        ],
    )?;
    let mut stmt = conn.prepare("INSERT INTO note_tags(note_id, tag) VALUES (?1, ?2)")?;
    for tag in &tags {
        stmt.execute(params![id, tag])?;
    }
    drop(stmt);
    // What the body shows is the note's too, as after a save.
    crate::assets::register_body_refs(conn, &id, &body)?;
    if plugin_data_state.is_some() {
        crate::plugin_data::settle(conn)?;
    }
    load(conn, &id)
}

pub fn update(conn: &mut Connection, input: UpdateNote) -> AppResult<Note> {
    if let Some(parent) = &input.parent_collection_id {
        let note = [crate::tree_batch::TreeItemRef::Note {
            id: input.id.clone(),
        }];
        crate::move_rules::ensure_move_allowed(conn, &note, parent.as_deref())?;
    }
    crate::sharing::ensure_note_writable(conn, &input.id)?;
    let now = crate::time::now_ms();
    let tx = conn.transaction()?;
    if let Some(state) = input.yrs_state.as_deref().filter(|s| !s.is_empty()) {
        ensure_layout(&tx, &input.id, state)?;
    }

    let raised = match input.payload_schema {
        Some(version) => raises_version(&tx, &input.id, version)?.then_some(version),
        None => None,
    };
    if raised.is_some() {
        let (kind, before) = crate::history::current_note_snapshot(&tx, &input.id)?;
        let empty = crate::history::build_snapshot(kind.clone(), String::new(), None)?;
        if before != empty {
            crate::history::capture(&tx, &input.id, kind, "edited", None, &before)?;
        }
    }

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
        if let Some(supplied_state) = &input.yrs_state {
            let rendered = match stored_state(&tx)? {
                // Stale, and a sync stored content this save lacks. The body
                // comes from the merged document. When it cannot be rendered,
                // the stored body stays: it holds what arrived, and the next
                // save from an editor that has it writes a full one.
                stored if !yrs_doc::contains_state(supplied_state, &stored) => {
                    let merged = yrs_doc::merge_remote(&stored, supplied_state);
                    let body = yrs_doc::markdown_body(&merged);
                    tx.execute(
                        "UPDATE notes SET body = COALESCE(?1, body), yrs_state = ?2, modified = ?3
                         WHERE id = ?4",
                        params![body, merged, now, input.id],
                    )?;
                    body
                }
                _ => {
                    tx.execute(
                        "UPDATE notes SET body = ?1, yrs_state = ?2, modified = ?3 WHERE id = ?4",
                        params![new_body, supplied_state, now, input.id],
                    )?;
                    None
                }
            };
            if let Some(body) = rendered {
                crate::assets::register_body_refs(&tx, &input.id, &body)?;
            }
        } else {
            let (old_body, old_state, kind) = tx.query_row(
                "SELECT body, yrs_state, note_kind FROM notes WHERE id = ?1",
                params![input.id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<Vec<u8>>>(1)?.unwrap_or_default(),
                        r.get::<_, String>(2)?,
                    ))
                },
            )?;
            // A Markdown note's state is the editor's fragment, which only
            // the editor can write. Until it has one, its body is the note.
            let new_state = if kind == NoteKind::Markdown.as_str() {
                if !old_state.is_empty() {
                    return Err(AppError::Refused {
                        reason: "markdown_state_required",
                        message: "A Markdown note is saved with its editor state.".into(),
                    });
                }
                None
            } else {
                let base_state = if old_state.is_empty() {
                    yrs_doc::seed(&input.id, &old_body)
                } else {
                    old_state
                };
                Some(yrs_doc::apply_local_edit(&base_state, &old_body, new_body))
            };
            tx.execute(
                "UPDATE notes SET body = ?1, yrs_state = ?2, modified = ?3 WHERE id = ?4",
                params![new_body, new_state, now, input.id],
            )?;
        }
        // Claim every asset the new body mentions. Additive only — an image
        // the user just deleted keeps its (now stale) row until the
        // reconciliation sweep, because the authoritative check also has to
        // read the note's history snapshots and that is far too expensive to
        // do on a save. See assets::register_body_refs.
        crate::assets::register_body_refs(&tx, &input.id, new_body)?;
    } else if let Some(supplied_state) = &input.yrs_state {
        // Editor supplies a fresh yrs_state but no body — used by
        // note kinds whose document content lives entirely in the
        // CRDT and has no body equivalent (ink notes from C2 of the
        // native-egui-layer roadmap; future shape-only kinds). We
        // trust the supplied bytes verbatim.
        let stored = stored_state(&tx)?;
        let state = if stored.is_empty() {
            supplied_state.clone()
        } else {
            yrs_doc::merge_remote(&stored, supplied_state)
        };
        tx.execute(
            "UPDATE notes
             SET yrs_state = ?1, modified = ?2
             WHERE id = ?3",
            params![state, now, input.id],
        )?;
    }
    if let Some(version) = raised {
        crate::note_schema::write_converted(&tx, &input.id, || {
            tx.execute(
                "UPDATE notes SET payload_schema = ?1 WHERE id = ?2",
                params![version, input.id],
            )?;
            Ok(())
        })?;
    }
    crate::assets::register_body_refs(&tx, &input.id, "")?;
    if let Some(parent) = &input.parent_collection_id {
        let was_in = crate::moves::folder_of(&tx, "notes", &input.id)?;
        tx.execute(
            "UPDATE notes SET parent_collection_id = ?1, modified = ?2 WHERE id = ?3",
            params![parent, now, input.id],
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
            crate::moves::moved_within(&tx, "notes", &input.id, was_in.as_deref())?;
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
        let mut remove = tx.prepare("DELETE FROM note_tags WHERE note_id = ?1 AND tag = ?2")?;
        for tag in old_tags.iter().filter(|tag| !tags.contains(tag)) {
            remove.execute(params![input.id, tag])?;
        }
        drop(remove);
        let mut add = tx.prepare("INSERT INTO note_tags(note_id, tag) VALUES (?1, ?2)")?;
        for tag in tags.iter().filter(|tag| !old_tags.contains(tag)) {
            add.execute(params![input.id, tag])?;
        }
        drop(add);
        tx.execute(
            "UPDATE notes SET tags_state = ?1, modified = ?2 WHERE id = ?3",
            params![tags_state, now, input.id],
        )?;
    }
    // Any update is a sync candidate, even one that changed nothing.
    tx.execute(
        "UPDATE notes SET rev = rev + 1 WHERE id = ?1",
        params![input.id],
    )?;

    tx.commit()?;
    load(conn, &input.id)
}

/// [`update`] for an editor or another caller across the app's border.
pub fn save(conn: &mut Connection, input: UpdateNote) -> AppResult<SavedNote> {
    let sent = input.yrs_state.clone();
    let note = update(conn, input)?;
    Ok(SavedNote {
        yrs_state: (sent.as_ref() != Some(&note.yrs_state)).then_some(note.yrs_state),
        summary: note.summary,
        body: note.body,
        revision: note.revision,
    })
}

/// Whether a save of the note `id` at `version` makes its version a higher
/// one. Refuses a version the note's content does not merge into, and one
/// this app could not open again.
fn raises_version(conn: &Connection, id: &str, version: i64) -> AppResult<bool> {
    use crate::note_schema::{is_known, merges, unknown_version};
    let found: Option<(String, Option<i64>)> = conn
        .query_row(
            "SELECT note_kind, payload_schema FROM notes WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((kind, stored)) = found else {
        return Ok(false);
    };
    if !is_known(&kind, stored) {
        return Err(unknown_version());
    }
    if !is_known(&kind, Some(version)) || !merges(&kind, stored, Some(version)) {
        return Err(AppError::InvalidArg(format!(
            "a {kind} note cannot be saved at version {version}"
        )));
    }
    Ok(stored < Some(version))
}

/// Refuse an editor state of the other layout than the note's: an editor that
/// was open while the note was converted. Refused as a note of another
/// version is, so the editor keeps the edit as a copy. So is a state with
/// both layouts, which neither editor shows all of.
fn ensure_layout(conn: &Connection, id: &str, state: &[u8]) -> AppResult<()> {
    let found: Option<(String, Option<i64>)> = conn
        .query_row(
            "SELECT note_kind, payload_schema FROM notes WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((kind, schema)) = found else {
        return Ok(());
    };
    if kind != NoteKind::Markdown.as_str() {
        return Ok(());
    }
    use yrs_doc::folio::Kind;
    let found = yrs_doc::folio::kind(state);
    if found != Kind::Mixed && (found == Kind::Folio) == crate::note_schema::is_folio(&kind, schema)
    {
        return Ok(());
    }
    Err(AppError::Refused {
        reason: crate::note_schema::REASON,
        message: "The note was converted to another editor while it was open.".into(),
    })
}

/// Turn a Markdown note into a Folio note (`folio`) or back into one the
/// classic editor keeps. The body carries the content across: a Folio note is
/// seeded from it, and a classic note gets no state, so its editor seeds one
/// from the body as it does for an imported note. The body before goes into
/// the note's history first.
pub fn convert(conn: &mut Connection, id: &str, folio: bool) -> AppResult<Note> {
    crate::sharing::ensure_note_writable(conn, id)?;
    let tx = conn.transaction()?;
    let (kind, schema, body): (String, Option<i64>, String) = tx.query_row(
        "SELECT note_kind, payload_schema, body FROM notes WHERE id = ?1",
        params![id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if kind != NoteKind::Markdown.as_str() || !crate::note_schema::is_known(&kind, schema) {
        return Err(AppError::Refused {
            reason: "note_not_convertible",
            message: "Only a Markdown note this app can write converts.".into(),
        });
    }
    if crate::note_schema::is_folio(&kind, schema) == folio {
        drop(tx);
        return load(conn, id);
    }
    crate::history::capture(&tx, id, NoteKind::Markdown, "edited", None, &body)?;
    let (state, body, schema) = if folio {
        let state = yrs_doc::folio::seed(&body);
        let body = yrs_doc::folio::body(&state).unwrap_or(body);
        (Some(state), body, Some(crate::note_schema::FOLIO))
    } else {
        (None, body, None)
    };
    crate::note_schema::write_converted(&tx, id, || {
        tx.execute(
            "UPDATE notes SET body = ?1, yrs_state = ?2, payload_schema = ?3,
                    modified = ?4, rev = rev + 1
             WHERE id = ?5",
            params![body, state, schema, crate::time::now_ms(), id],
        )?;
        Ok(())
    })?;
    crate::assets::register_body_refs(&tx, id, &body)?;
    tx.commit()?;
    load(conn, id)
}

/// Put a note in the trash where it is.
pub fn trash(conn: &Connection, id: &str) -> AppResult<()> {
    crate::sharing::ensure_note_writable(conn, id)?;
    crate::tree_batch::trash_row(conn, "notes", id, crate::time::now_ms())
}

/// Take a note out of the trash, see `tree_batch::restore_many_items`.
pub fn restore(conn: &Connection, id: &str) -> AppResult<()> {
    crate::sharing::ensure_note_writable(conn, id)?;
    crate::tree_batch::restore_row(conn, "notes", id, crate::time::now_ms())
}

pub fn purge(conn: &Connection, id: &str) -> AppResult<()> {
    crate::sharing::ensure_note_writable(conn, id)?;
    if conn.is_autocommit() {
        let tx = conn.unchecked_transaction()?;
        purge(&tx, id)?;
        tx.commit()?;
        return Ok(());
    }
    Purge::of(conn, &[id.to_string()])?.note(conn, id)
}

/// Notes that are all deleted for good in one transaction, which reads the
/// vault once for all of them ([`crate::assets::Release`]) and writes the
/// search index once ([`crate::search::forget`]).
pub struct Purge {
    release: crate::assets::Release,
}

impl Purge {
    /// Search no longer finds the notes `ids` from here on, so each of them
    /// has to go before the transaction ends.
    pub fn of(conn: &Connection, ids: &[String]) -> AppResult<Self> {
        crate::search::forget(conn, ids)?;
        Ok(Self {
            release: crate::assets::Release::of(ids.iter().map(String::as_str)),
        })
    }

    /// Delete `id`, one of the notes this is of.
    pub fn note(&mut self, conn: &Connection, id: &str) -> AppResult<()> {
        crate::sharing::ensure_note_writable(conn, id)?;
        crate::moves::deleted(conn, "notes", id)?;

        // Release this note's claim on its assets BEFORE the DELETE, while the
        // reference rows are still readable.
        //
        // Assets no longer cascade off the owning note (see the assets module
        // docs): an image pasted into two notes has to survive the first one
        // being purged. The release deletes only what nothing else
        // references, tombstones those, and re-anchors the survivors.
        self.release.note(conn, id)?;

        let n = conn.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
        if n == 0 {
            return Err(AppError::NotFound(format!("note {id}")));
        }
        Ok(())
    }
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

    #[test]
    fn streamed_summaries_json_matches_serde_output() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        conn.execute(
            "INSERT INTO spaces (id, kind, collection_uid) VALUES ('shared-1', 'shared', 'shared-1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO collections (id, name, position, created, modified)
             VALUES ('f1', 'Folder', 0, 1000, 2000)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO notes (id, title, body, parent_collection_id, position, created, modified, trashed_at, note_kind, payload_schema)
             VALUES
               ('n1', 'Plain title', '', NULL, 0, 1, 1796126400123, NULL, 'markdown', 1),
               ('n2', 'Quote \" \\ \n ümlaut', '', 'f1', -3, 100, 200, 300, 'plugin.com.example.card', 999),
               ('n3', 'Folio', '', NULL, 1, 1, 1, NULL, 'markdown', 3)",
            [],
        )
        .unwrap();
        crate::favourites::set(&conn, "n1", true).unwrap();
        conn.execute(
            "INSERT INTO note_tags (note_id, tag) VALUES ('n1', 'z/tag'), ('n1', 'a\"tag')",
            [],
        )
        .unwrap();
        let expected = serde_json::to_string(&list(&conn, true).unwrap()).unwrap();
        let mut out = Vec::new();
        write_all_summaries_json(&conn, &mut out).unwrap();
        let actual = String::from_utf8(out).unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn compact_summaries_json_omits_defaults_and_preserves_non_defaults() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        conn.execute(
            "INSERT INTO spaces (id, kind, collection_uid) VALUES ('shared-1', 'shared', 'shared-1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO collections (id, name, position, created, modified)
             VALUES ('f1', 'Folder', 0, 1000, 2000)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO notes (id, title, body, parent_collection_id, position, created, modified, trashed_at, note_kind, payload_schema, space_id)
             VALUES
               ('n_default', 'Default', '', NULL, 0, 1000, 1000, NULL, 'markdown', 1, 'vault'),
               ('n_custom', 'Custom', '', 'f1', 7, 1000, 2000, 3000, 'freeform', 999, 'shared-1'),
               ('n_folio', 'Folio', '', NULL, 0, 1000, 1000, NULL, 'markdown', 3, 'vault')",
            [],
        )
        .unwrap();
        crate::favourites::set(&conn, "n_custom", true).unwrap();
        conn.execute(
            "INSERT INTO note_tags (note_id, tag) VALUES ('n_custom', 'b'), ('n_custom', 'a')",
            [],
        )
        .unwrap();

        let mut out = Vec::new();
        write_all_summaries_compact_json(&conn, &mut out).unwrap();
        let parsed: Vec<serde_json::Value> = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed.len(), 3);

        let default_row = parsed.iter().find(|r| r["id"] == "n_default").unwrap();
        let default_obj = default_row.as_object().unwrap();
        assert_eq!(default_obj.len(), 3);
        assert_eq!(default_obj["id"], "n_default");
        assert_eq!(default_obj["title"], "Default");
        assert!(default_obj.contains_key("created"));

        let custom_row = parsed.iter().find(|r| r["id"] == "n_custom").unwrap();
        assert_eq!(custom_row["parent_collection_id"], "f1");
        assert_eq!(custom_row["position"], 7);
        assert_ne!(custom_row["modified"], custom_row["created"]);
        assert_eq!(custom_row["tags"], serde_json::json!(["a", "b"]));
        assert_eq!(custom_row["trashed"], true);
        assert_eq!(custom_row["space_id"], "shared-1");
        assert_eq!(custom_row["favourite"], true);
        assert_eq!(custom_row["note_kind"], "freeform");
        assert_eq!(custom_row["newer_version"], true);
        assert!(custom_row.get("folio").is_none());

        let folio_row = parsed.iter().find(|r| r["id"] == "n_folio").unwrap();
        assert_eq!(folio_row["folio"], true);
        assert!(folio_row.get("newer_version").is_none());
    }
}

#[cfg(test)]
mod create_tests {
    use super::*;

    /// A note made with a body that shows another note's image, such as a
    /// copy of an edit, keeps that image when the other note goes.
    #[test]
    fn a_note_created_with_a_body_keeps_the_images_it_shows() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let input = |body: Option<String>| CreateNote {
            title: None,
            body,
            parent_collection_id: None,
            note_kind: None,
            tags: Vec::new(),
            plugin_data: None,
            folio: false,
        };
        let first = create(&conn, input(None)).unwrap().summary.id;
        let image = crate::assets::store_deduped(&conn, &first, "image/png", &[1, 2, 3])
            .unwrap()
            .id;
        let copy = create(
            &conn,
            input(Some(format!("![pic](asset:mindstream/{image})"))),
        )
        .unwrap()
        .summary
        .id;
        purge(&conn, &first).unwrap();
        let space = crate::spaces::id(None);
        assert!(crate::assets::load(&conn, space, &image).is_ok(), "{copy}");
    }

    #[test]
    fn a_note_is_created_with_its_tags_in_one_write() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let note = create(
            &conn,
            CreateNote {
                title: Some("Standup".into()),
                body: None,
                parent_collection_id: None,
                note_kind: None,
                tags: vec!["work".into(), " meeting ".into(), "work".into()],
                plugin_data: None,
                folio: false,
            },
        )
        .unwrap();
        assert_eq!(note.summary.tags, ["meeting", "work"]);
        let (rev, tags_state): (i64, Vec<u8>) = conn
            .query_row(
                "SELECT rev, tags_state FROM notes WHERE id = ?1",
                params![note.summary.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(rev, 1, "the note is pushed as one revision, already tagged");
        assert_eq!(tags_crdt::tags(&tags_state), ["meeting", "work"]);
    }
}

#[cfg(test)]
mod update_tests {
    use super::*;
    use crate::yrs_doc;

    fn save(
        conn: &mut Connection,
        id: &str,
        body: &str,
        state: Vec<u8>,
        base_revision: Option<i64>,
    ) -> Note {
        update(
            conn,
            UpdateNote {
                id: id.into(),
                title: None,
                body: Some(body.into()),
                parent_collection_id: None,
                position: None,
                tags: None,
                yrs_state: Some(state),
                base_revision,
                payload_schema: None,
            },
        )
        .unwrap()
    }

    fn draft(conn: &mut Connection) -> String {
        create(
            conn,
            CreateNote {
                title: Some("Draft".into()),
                body: None,
                parent_collection_id: None,
                note_kind: None,
                tags: Vec::new(),
                plugin_data: None,
                folio: false,
            },
        )
        .unwrap()
        .summary
        .id
    }

    #[test]
    fn a_stale_editor_save_stores_the_body_of_the_merged_document() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let id = draft(&mut conn);
        let base = yrs_doc::editor_state_for_tests("Draft");
        let opened = save(&mut conn, &id, "Draft\n", base.clone(), None);
        // A sync stores another device's paragraph while the editor is open.
        let theirs = yrs_doc::append_editor_block_for_tests(&base, 7, "Their line", None);
        conn.execute(
            "UPDATE notes SET body = ?1, yrs_state = ?2 WHERE id = ?3",
            params!["Draft\n\nTheir line\n", theirs, id],
        )
        .unwrap();

        let mine = yrs_doc::append_editor_block_for_tests(&base, 9, "My line", None);
        let saved = save(
            &mut conn,
            &id,
            "Draft\n\nMy line\n",
            mine,
            Some(opened.revision),
        );

        assert!(
            saved.body.contains("Their line") && saved.body.contains("My line"),
            "{}",
            saved.body
        );
        assert_eq!(Some(saved.body), yrs_doc::markdown_body(&saved.yrs_state));
    }

    #[test]
    fn a_stale_save_keeps_the_stored_body_when_the_merge_cannot_be_rendered() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let id = draft(&mut conn);
        let base = yrs_doc::editor_state_for_tests("Draft");
        let opened = save(&mut conn, &id, "Draft\n", base.clone(), None);
        // A newer app stores a node this one does not know.
        let theirs = {
            use yrs::updates::decoder::Decode;
            use yrs::{ReadTxn, Transact, Update, XmlElementPrelim, XmlFragment};
            let doc = yrs::Doc::with_client_id(7);
            doc.transact_mut()
                .apply_update(Update::decode_v1(&base).unwrap())
                .unwrap();
            let fragment = doc.get_or_insert_xml_fragment("prosemirror");
            fragment.push_back(&mut doc.transact_mut(), XmlElementPrelim::empty("spoiler"));
            let state = doc
                .transact()
                .encode_state_as_update_v1(&yrs::StateVector::default());
            state
        };
        conn.execute(
            "UPDATE notes SET body = ?1, yrs_state = ?2 WHERE id = ?3",
            params!["Draft\n\n>! hidden\n", theirs, id],
        )
        .unwrap();

        let mine = yrs_doc::append_editor_block_for_tests(&base, 9, "My line", None);
        let saved = save(
            &mut conn,
            &id,
            "Draft\n\nMy line\n",
            mine,
            Some(opened.revision),
        );

        assert!(yrs_doc::live_strings(&saved.yrs_state).contains("My line"));
        assert_eq!(saved.body, "Draft\n\n>! hidden\n");
    }

    #[test]
    fn a_save_after_a_rename_writes_its_body() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let id = create(
            &conn,
            CreateNote {
                title: Some("Draft".into()),
                body: None,
                parent_collection_id: None,
                note_kind: None,
                tags: Vec::new(),
                plugin_data: None,
                folio: false,
            },
        )
        .unwrap()
        .summary
        .id;
        let base = yrs_doc::editor_state_for_tests("Draft");
        let opened = save(&mut conn, &id, "Draft", base.clone(), None);
        // A rename moves the revision on without touching the document.
        update(
            &mut conn,
            UpdateNote {
                id: id.clone(),
                title: Some("Renamed".into()),
                body: None,
                parent_collection_id: None,
                position: None,
                tags: None,
                yrs_state: None,
                base_revision: None,
                payload_schema: None,
            },
        )
        .unwrap();

        let mine = yrs_doc::append_editor_block_for_tests(&base, 9, "My line", None);
        let saved = save(
            &mut conn,
            &id,
            "Draft\n\nMy line",
            mine,
            Some(opened.revision),
        );

        assert_eq!(saved.body, "Draft\n\nMy line");
    }

    /// A tag written again reindexes the note's whole text for nothing.
    #[test]
    fn a_tag_change_writes_only_the_tags_that_differ() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let id = draft(&mut conn);
        let mut set = |tags: &[&str]| {
            let ran = crate::db::statements_of(&mut conn, |conn| {
                let note = update(
                    conn,
                    UpdateNote {
                        id: id.clone(),
                        title: None,
                        body: None,
                        parent_collection_id: None,
                        position: None,
                        tags: Some(tags.iter().map(|tag| tag.to_string()).collect()),
                        yrs_state: None,
                        base_revision: None,
                        payload_schema: None,
                    },
                )
                .unwrap();
                assert_eq!(note.summary.tags, tags);
            });
            let count = |start: &str| ran.iter().filter(|sql| sql.starts_with(start)).count();
            (
                count("INSERT INTO note_tags"),
                count("DELETE FROM note_tags"),
            )
        };
        assert_eq!(set(&["a", "b", "c"]), (3, 0));
        assert_eq!(set(&["a", "b", "c", "d"]), (1, 0));
        assert_eq!(set(&["a", "c", "e"]), (1, 2));
        assert_eq!(set(&["a", "c", "e"]), (0, 0));
    }
}

#[cfg(test)]
mod seed_tests {
    use super::*;
    use crate::yrs_doc;

    const KIND: &str = "plugin.acme.board.doc";

    fn vault() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        conn
    }

    fn state(conn: &Connection, id: &str) -> Option<Vec<u8>> {
        conn.query_row(
            "SELECT yrs_state FROM notes WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn new_note(conn: &Connection, kind: &str, body: &str) -> String {
        create(
            conn,
            CreateNote {
                title: None,
                body: Some(body.into()),
                parent_collection_id: None,
                note_kind: Some(kind.parse().unwrap()),
                tags: Vec::new(),
                plugin_data: None,
                folio: false,
            },
        )
        .unwrap()
        .summary
        .id
    }

    #[test]
    fn a_plugin_document_made_with_a_body_has_its_history_from_the_start() {
        let conn = vault();
        let id = new_note(&conn, KIND, "base");
        assert_eq!(state(&conn, &id), Some(yrs_doc::seed(&id, "base")));
        let empty = new_note(&conn, KIND, "");
        assert_eq!(state(&conn, &empty), None);
        let markdown = new_note(&conn, "markdown", "base");
        assert_eq!(
            state(&conn, &markdown),
            None,
            "only the editor builds that one"
        );
    }

    #[test]
    fn the_first_save_of_a_body_only_document_seeds_alike_everywhere() {
        // A row another app pushed body-only, pulled by two devices.
        let edit = |body: &str| {
            let mut conn = vault();
            conn.execute(
                "INSERT INTO notes (id, title, body, created, modified, note_kind)
                 VALUES ('n', 'N', 'base', 1, 1, ?1)",
                params![KIND],
            )
            .unwrap();
            update(
                &mut conn,
                UpdateNote {
                    id: "n".into(),
                    title: None,
                    body: Some(body.into()),
                    parent_collection_id: None,
                    position: None,
                    tags: None,
                    yrs_state: None,
                    base_revision: None,
                    payload_schema: None,
                },
            )
            .unwrap();
            state(&conn, "n").unwrap()
        };
        let (here, there) = (edit("here\nbase"), edit("base\nthere"));
        assert!(yrs_doc::share_history(&here, &there));
        assert_eq!(
            yrs_doc::to_markdown(&yrs_doc::merge_remote(&here, &there)),
            "here\nbase\nthere"
        );
    }
}

#[cfg(test)]
mod create_from_tests {
    use super::*;
    use std::collections::HashMap;
    use yrs::types::ToJson;
    use yrs::{Any, Array, Doc, Map, MapPrelim, ReadTxn, StateVector, Text, Transact};

    fn vault() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        crate::spaces::share_for_tests(&conn, "F", Some("read_write"), None, false).unwrap();
        conn.execute(
            "INSERT INTO collections (id, name, created, modified, space_id, anchor)
             VALUES ('F', 'F', 1, 1, 'F', 1)",
            [],
        )
        .unwrap();
        conn
    }

    fn input(kind: &str, folder: Option<&str>, body: &str) -> CreateNote {
        CreateNote {
            title: Some("Copy".into()),
            body: Some(body.into()),
            parent_collection_id: folder.map(Into::into),
            note_kind: Some(kind.into()),
            tags: Vec::new(),
            plugin_data: None,
            folio: false,
        }
    }

    fn object(fields: &[(&str, Any)]) -> Any {
        let fields = fields.iter().map(|(k, v)| (k.to_string(), v.clone()));
        Any::from(fields.collect::<HashMap<_, _>>())
    }

    fn encode(doc: &Doc) -> Vec<u8> {
        doc.transact()
            .encode_state_as_update_v1(&StateVector::default())
    }

    /// A document as the editor of `kind` writes it, showing `asset`.
    fn document(kind: &str, asset: &str) -> Vec<u8> {
        let doc = Doc::new();
        let map = |root: &str, key: &str, value: Any| {
            let root = doc.get_or_insert_map(root);
            root.insert(&mut doc.transact_mut(), key, value);
        };
        let push = |root: &str, fields: &[(&str, Any)]| {
            let root = doc.get_or_insert_array(root);
            let fields = fields.iter().map(|(k, v)| (k.to_string(), v.clone()));
            root.push_back(
                &mut doc.transact_mut(),
                MapPrelim::from_iter(fields.collect::<HashMap<_, _>>()),
            );
        };
        match kind {
            "kanban" => {
                push(
                    "kanban:columns",
                    &[("id", "todo".into()), ("order", 0.0.into())],
                );
                push(
                    "kanban:cards",
                    &[("id", "gone".into()), ("column", "todo".into())],
                );
                for id in ["one", "two"] {
                    push(
                        "kanban:cards",
                        &[
                            ("id", id.into()),
                            ("column", "todo".into()),
                            ("tags", Any::from(vec![Any::from("blue")])),
                        ],
                    );
                }
                let cards = doc.get_or_insert_array("kanban:cards");
                let mut txn = doc.transact_mut();
                cards.remove(&mut txn, 0);
                // A description somebody changed, see `note_schema::BOARD`.
                let card = cards.get(&txn, 0).unwrap().cast::<yrs::MapRef>().unwrap();
                card.insert(&mut txn, "description:", yrs::TextPrelim::new("Shared"));
            }
            "freeform" => {
                map("excalidraw:scene", "elementOrder", vec!["el"].into());
                map(
                    "excalidraw:elements",
                    "el",
                    object(&[("id", "el".into()), ("fileId", "file".into())]),
                );
                map(
                    "excalidraw:files",
                    "file",
                    object(&[("assetId", asset.into())]),
                );
            }
            "ink" => {
                map("ink:meta", "schema", 2.0.into());
                let background = object(&[("assetId", asset.into()), ("pageIndex", 0.0.into())]);
                let page = object(&[
                    ("id", "p1".into()),
                    ("width", 1190.0.into()),
                    ("height", 1684.0.into()),
                    ("background", background),
                ]);
                map("ink:pages", "p1", page);
                for id in ["a", "b"] {
                    push(
                        "strokes",
                        &[
                            ("id", id.into()),
                            ("pageId", "p1".into()),
                            ("payload", Any::from(vec![2u8, 0, 255])),
                        ],
                    );
                }
            }
            "pdf" => {
                map(
                    "pdf_annotations",
                    "note",
                    object(&[("text", "Read this".into())]),
                );
                map("pdf_form_values", "name", "Ada".into());
                // An older app wrote the body into the state of any kind.
                let text = doc.get_or_insert_text("body");
                text.insert(&mut doc.transact_mut(), 0, "old");
            }
            other => panic!("{other} keeps its content in the body"),
        }
        encode(&doc)
    }

    /// What a document shows, by its roots.
    fn content(state: &[u8]) -> HashMap<String, Any> {
        let doc = Doc::new();
        let update = <yrs::Update as yrs::updates::decoder::Decode>::decode_v1(state).unwrap();
        doc.transact_mut().apply_update(update).unwrap();
        for root in ["kanban:columns", "kanban:cards", "strokes"] {
            doc.get_or_insert_array(root);
        }
        for root in [
            "excalidraw:scene",
            "excalidraw:elements",
            "excalidraw:files",
            "ink:meta",
            "ink:pages",
            "pdf_annotations",
            "pdf_form_values",
        ] {
            doc.get_or_insert_map(root);
        }
        doc.get_or_insert_text("body");
        let Any::Map(roots) = doc.to_json(&doc.transact()) else {
            unreachable!()
        };
        roots.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    const DOCUMENT_KINDS: [&str; 4] = ["kanban", "freeform", "ink", "pdf"];

    /// A template of `kind` in `folder`, and the attachment it shows.
    fn template(conn: &mut Connection, kind: &str, folder: Option<&str>) -> (String, String) {
        let id = create(conn, input(kind, folder, "")).unwrap().summary.id;
        let asset = crate::assets::store_deduped(conn, &id, "image/png", kind.as_bytes())
            .unwrap()
            .id;
        let body = match kind {
            "pdf" => serde_json::json!({ "pdfAssetId": asset }).to_string(),
            "kanban" => format!("- one {{{{date}}}} ![](asset:mindstream/{asset})"),
            _ => String::new(),
        };
        update(
            conn,
            UpdateNote {
                id: id.clone(),
                title: None,
                body: Some(body),
                parent_collection_id: None,
                position: None,
                tags: None,
                yrs_state: Some(document(kind, &asset)),
                base_revision: None,
                payload_schema: (kind == "kanban").then_some(crate::note_schema::BOARD),
            },
        )
        .unwrap();
        (id, asset)
    }

    fn version(conn: &Connection, id: &str) -> Option<i64> {
        let sql = "SELECT payload_schema FROM notes WHERE id = ?1";
        conn.query_row(sql, [id], |r| r.get(0)).unwrap()
    }

    /// The new note is a document of its own: it holds what the template
    /// shows and shares no change with it, so nothing takes one for a later
    /// version of the other. The attachment stays when the template goes.
    #[test]
    fn a_note_made_from_one_that_is_a_document_gets_a_copy_of_it() {
        for kind in DOCUMENT_KINDS {
            for folder in [None, Some("F")] {
                let mut conn = vault();
                let (source, asset) = template(&mut conn, kind, None);
                let original = load(&conn, &source).unwrap();

                let copy = create_from(&conn, input(kind, folder, "rendered"), &source).unwrap();
                assert_eq!(copy.summary.title, "Copy");
                assert_eq!(copy.body, original.body, "{kind}: the text of its document");
                assert_eq!(version(&conn, &copy.summary.id), version(&conn, &source));
                assert_eq!(
                    content(&copy.yrs_state),
                    content(&original.yrs_state),
                    "{kind}"
                );
                assert!(!yrs_doc::share_history(
                    &copy.yrs_state,
                    &original.yrs_state
                ));
                assert_eq!(
                    load(&conn, &source).unwrap().yrs_state,
                    original.yrs_state,
                    "{kind}: the template is as it was"
                );

                purge(&conn, &source).unwrap();
                let shown = crate::assets::load_for_note(&conn, &copy.summary.id, &asset);
                assert!(shown.is_ok(), "{kind} in {folder:?}");
            }
        }
    }

    /// A note this app cannot copy makes no note, rather than an empty one.
    #[test]
    fn a_document_this_app_cannot_read_is_refused() {
        let mut conn = vault();
        let (newer, _) = template(&mut conn, "kanban", None);
        let (broken, _) = template(&mut conn, "kanban", None);
        conn.execute(
            "UPDATE notes SET yrs_state = x'ff' WHERE id = ?1",
            params![broken],
        )
        .unwrap();
        crate::note_schema::write_pulled(&conn, [newer.as_str()], || {
            conn.execute(
                "UPDATE notes SET payload_schema = 99 WHERE id = ?1",
                params![newer],
            )?;
            Ok(())
        })
        .unwrap();
        let count = |conn: &Connection| -> i64 {
            conn.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))
                .unwrap()
        };
        let before = count(&conn);
        assert!(matches!(
            create_from(&conn, input("kanban", None, ""), &newer),
            Err(AppError::Refused {
                reason: crate::note_schema::REASON,
                ..
            })
        ));
        assert!(create_from(&conn, input("kanban", None, ""), &broken).is_err());
        assert_eq!(count(&conn), before);
    }

    /// The caller fills in the text of these, and the note starts from it.
    #[test]
    fn a_note_whose_body_is_its_text_is_made_from_the_body_it_is_given() {
        let conn = vault();
        for kind in ["markdown", "plugin.acme.board.doc"] {
            let source = create(&conn, input(kind, None, "{{date}}")).unwrap();
            let copy = create_from(&conn, input(kind, None, "today"), &source.summary.id).unwrap();
            assert_eq!(copy.body, "today");
        }
    }
}

#[cfg(test)]
mod folio_tests {
    use super::*;

    fn vault() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        conn
    }

    fn create_markdown(conn: &Connection, body: &str, folio: bool) -> Note {
        create(
            conn,
            CreateNote {
                title: None,
                body: Some(body.into()),
                parent_collection_id: None,
                note_kind: None,
                tags: Vec::new(),
                plugin_data: None,
                folio,
            },
        )
        .unwrap()
    }

    fn schema(conn: &Connection, id: &str) -> Option<i64> {
        conn.query_row(
            "SELECT payload_schema FROM notes WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn versions(conn: &Connection, id: &str) -> usize {
        crate::history::list(conn, id).unwrap().len()
    }

    #[test]
    fn a_folio_note_is_made_with_its_state_and_version() {
        let conn = vault();
        let note = create_markdown(&conn, "Some *text*\n", true);
        assert!(note.summary.folio && !note.summary.newer_version);
        assert_eq!(
            schema(&conn, &note.summary.id),
            Some(crate::note_schema::FOLIO)
        );
        assert_eq!(
            yrs_doc::markdown_body(&note.yrs_state).as_deref(),
            Some("Some *text*\n")
        );
    }

    #[test]
    fn a_note_converts_to_folio_and_back_with_its_text_in_history() {
        let mut conn = vault();
        let id = create_markdown(&conn, "Text\n", false).summary.id;
        let folio = convert(&mut conn, &id, true).unwrap();
        assert!(folio.summary.folio);
        assert!(yrs_doc::folio::is_layout(&folio.yrs_state));
        assert_eq!(folio.body, "Text\n");
        assert_eq!(versions(&conn, &id), 1);

        let classic = convert(&mut conn, &id, false).unwrap();
        assert!(!classic.summary.folio);
        assert_eq!(schema(&conn, &id), None);
        // The classic editor seeds its state from the body, as for an import.
        assert!(classic.yrs_state.is_empty());
        assert_eq!(classic.body, "Text\n");
    }

    #[test]
    fn a_save_from_the_other_editor_is_refused_after_a_conversion() {
        let mut conn = vault();
        let id = create_markdown(&conn, "Text\n", false).summary.id;
        convert(&mut conn, &id, true).unwrap();
        let err = update(
            &mut conn,
            UpdateNote {
                id: id.clone(),
                title: None,
                body: Some("Text\n".into()),
                parent_collection_id: None,
                position: None,
                tags: None,
                yrs_state: Some(yrs_doc::editor_state_for_tests("Text")),
                base_revision: None,
                payload_schema: None,
            },
        )
        .unwrap_err();
        assert!(
            matches!(err, AppError::Refused { reason, .. } if reason == crate::note_schema::REASON)
        );
    }

    /// An editor of one kind that took in the other's document, from a pull
    /// or a live room, saves both. Neither editor would show the other's
    /// text, so the save is kept as a copy instead.
    #[test]
    fn a_save_holding_both_editors_documents_is_refused() {
        let mut conn = vault();
        let mixed = yrs_doc::merge_remote(
            &yrs_doc::editor_state_for_tests("Classic"),
            &yrs_doc::folio::seed("Folio\n"),
        );
        for folio in [true, false] {
            let id = create_markdown(&conn, "Text\n", folio).summary.id;
            let err = update(
                &mut conn,
                UpdateNote {
                    id: id.clone(),
                    title: None,
                    body: Some("Classic\n".into()),
                    parent_collection_id: None,
                    position: None,
                    tags: None,
                    yrs_state: Some(mixed.clone()),
                    base_revision: None,
                    payload_schema: None,
                },
            )
            .unwrap_err();
            assert!(
                matches!(err, AppError::Refused { reason, .. } if reason == crate::note_schema::REASON),
                "folio: {folio}"
            );
        }
    }

    #[test]
    fn only_a_markdown_note_becomes_a_folio_note() {
        let mut conn = vault();
        let id = create(
            &conn,
            CreateNote {
                title: None,
                body: Some("x".into()),
                parent_collection_id: None,
                note_kind: Some(NoteKind::Kanban),
                tags: Vec::new(),
                plugin_data: None,
                folio: true,
            },
        )
        .unwrap()
        .summary
        .id;
        assert_eq!(schema(&conn, &id), None, "only Markdown notes become Folio");
        assert!(convert(&mut conn, &id, true).is_err());
    }
}
