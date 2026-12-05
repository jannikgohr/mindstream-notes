//! Items a pull cannot read.
//!
//! Anyone who may write to a space can put an item into it that this app
//! cannot read: a member of a shared folder, a client with a bug, a disk
//! that flipped a bit on the server. Stopping the pull there would stop the
//! space for every device, so the item is set aside instead (`quarantine`)
//! and the pull goes on and moves its cursor past it.
//!
//! Only what is wrong with one item is set aside here. A space whose
//! collection key does not open, a server that cannot be reached, a session
//! that ended or a space at a newer format fail before any item is read,
//! as they always did.
//!
//! What this device has of the item stays as it was. A later revision of
//! the item comes with a later pull and is read again; one that reads ends
//! the entry. So does a push of the row over it. Someone who may write to
//! the space can also put an older revision that reads back
//! ([`recover`]).
//!
//! A move is two items, a delete where the row was and an item where it
//! went, and either may be the one that does not read. When the delete
//! does not, the item it went to is believed alone ([`source_set_aside`]):
//! only someone who may write where the row was can delete it there, and
//! they could have named the item themselves. When the item it went to does
//! not, the row would wait for it and give up. It goes there instead, as
//! it is here ([`arrive_where_awaited`]).

use super::*;

/// Which step of reading an item failed. Stored as [`Unreadable::code`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unreadable {
    /// The item's own key does not open with its space's key.
    Key,
    /// Its metadata does not verify, decrypt or decode.
    Meta,
    /// Its metadata names no kind of item this app knows.
    Kind,
    /// Its content does not verify or decrypt.
    Content,
    /// Its content decrypts and is not what its kind should hold.
    Payload,
}

impl Unreadable {
    pub(super) fn code(self) -> &'static str {
        match self {
            Unreadable::Key => "key",
            Unreadable::Meta => "meta",
            Unreadable::Kind => "kind",
            Unreadable::Content => "content",
            Unreadable::Payload => "payload",
        }
    }
}

/// What reading needs of a pulled item: an etebase [`Item`], or a stand-in
/// in tests.
pub(super) trait Remote {
    fn uid(&self) -> &str;
    fn etag(&self) -> &str;
    fn is_deleted(&self) -> bool;
    fn is_missing_content(&self) -> bool;
    fn meta_raw(&self) -> Result<Vec<u8>, String>;
    fn content(&self) -> Result<Vec<u8>, String>;
}

impl Remote for Item {
    fn uid(&self) -> &str {
        Item::uid(self)
    }
    fn etag(&self) -> &str {
        Item::etag(self)
    }
    fn is_deleted(&self) -> bool {
        Item::is_deleted(self)
    }
    fn is_missing_content(&self) -> bool {
        Item::is_missing_content(self)
    }
    fn meta_raw(&self) -> Result<Vec<u8>, String> {
        Item::meta_raw(self).map_err(|e| e.to_string())
    }
    fn content(&self) -> Result<Vec<u8>, String> {
        Item::content(self).map_err(|e| e.to_string())
    }
}

/// What a pulled item holds, read.
pub(super) enum Body {
    Deleted,
    /// Sent without its content. Nothing to apply.
    Missing,
    Folder(FolderPayload),
    Note(NotePayload),
    Asset(AssetPayload),
    Signature(SignaturePayload),
}

/// An item's kind and metadata.
pub(super) fn kind_of(item: &impl Remote) -> Result<(ItemKind, ItemMeta), Unreadable> {
    let raw = item.meta_raw().map_err(|_| Unreadable::Meta)?;
    let meta: ItemMeta = rmp_serde::from_slice(&raw).map_err(|_| Unreadable::Meta)?;
    let kind = ItemKind::from_item_type(meta.item_type.as_deref()).ok_or(Unreadable::Kind)?;
    Ok((kind, meta))
}

/// Read an item of the kind its metadata says it is. The error carries the
/// kind when that much was read.
pub(super) fn read(
    item: &impl Remote,
) -> Result<(ItemKind, ItemMeta, Body), (Option<ItemKind>, Unreadable)> {
    let (kind, meta) = kind_of(item).map_err(|why| (None, why))?;
    if item.is_deleted() {
        return Ok((kind, meta, Body::Deleted));
    }
    if item.is_missing_content() {
        return Ok((kind, meta, Body::Missing));
    }
    let raw = item
        .content()
        .map_err(|_| (Some(kind), Unreadable::Content))?;
    let body = match kind {
        ItemKind::Folder => FolderPayload::pulled(&raw).map(Body::Folder),
        ItemKind::Note => NotePayload::pulled(&raw).map(Body::Note),
        ItemKind::Asset => rmp_serde::from_slice(&raw)
            .map(Body::Asset)
            .map_err(|e| AppError::InvalidArg(e.to_string())),
        ItemKind::Signature => rmp_serde::from_slice(&raw)
            .map(Body::Signature)
            .map_err(|e| AppError::InvalidArg(e.to_string())),
    }
    .map_err(|_| (Some(kind), Unreadable::Payload))?;
    Ok((kind, meta, body))
}

fn item_kind(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Folder => "folder",
        ItemKind::Note => "note",
        ItemKind::Asset => "asset",
        ItemKind::Signature => "signature",
    }
}

/// Set the revision `etag` of the item `uid` of `scope` aside. `kind` is
/// what the item is, when that much was read; otherwise the item this
/// device has under the uid says.
#[allow(clippy::too_many_arguments)]
pub(super) fn set_aside(
    conn: &Connection,
    scope: Option<&str>,
    uid: &str,
    etag: &str,
    why: Unreadable,
    kind: Option<ItemKind>,
    deleted: bool,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO quarantine (space_id, uid, etag, reason, kind, deleted, seen_at)
         VALUES (?1, ?2, ?3, ?4,
                 COALESCE(?5, (SELECT kind FROM sync_items WHERE space_id = ?1 AND uid = ?2)),
                 ?6, ?7)
         ON CONFLICT (space_id, uid) DO UPDATE SET
            etag = excluded.etag, reason = excluded.reason,
            kind = COALESCE(excluded.kind, quarantine.kind), deleted = excluded.deleted,
            seen_at = excluded.seen_at",
        params![
            spaces::id(scope),
            uid,
            etag,
            why.code(),
            kind.map(item_kind),
            deleted,
            mindstream_storage_core::time::now_ms()
        ],
    )?;
    // A delete or move this device has queued for the item has nothing to
    // take from the revision, and goes over it rather than wait for one
    // that reads. One that names no revision waits for the item to say
    // which row it is, and this one cannot (`claim`).
    if !deleted {
        conn.execute(
            "UPDATE sync_items SET etag = ?3
              WHERE space_id = ?1 AND uid = ?2 AND state = 'retiring' AND etag IS NOT NULL",
            params![spaces::id(scope), uid, etag],
        )?;
        return Ok(());
    }
    // The row of this item may already have been seen moving on from where
    // a move this delete was half of put it.
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT kind, row_id FROM sync_items
              WHERE space_id = ?1 AND uid = ?2 AND state = 'live' AND kind IN ('note', 'folder')",
            params![spaces::id(scope), uid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((kind, id)) = row {
        let table = if kind == "note" {
            "notes"
        } else {
            "collections"
        };
        let left = Link {
            space: wire_space(conn, scope)?,
            uid: uid.to_string(),
        };
        if follow_missed_move(conn, table, &id, &left)? {
            clear(conn, scope, uid)?;
        }
    }
    // A delete that does not read leaves a move queued here from the same
    // item to meet the item that delete went with, which says where the
    // row went and when (`claim::pending_source`). With none, the move goes
    // up on its own once every space has been pulled (`push::origins`). A
    // delete for good queued here has nothing left to delete.
    conn.execute(
        "DELETE FROM sync_items
          WHERE space_id = ?1 AND uid = ?2 AND state = 'retiring' AND deleted_at IS NOT NULL",
        params![spaces::id(scope), uid],
    )?;
    Ok(())
}

/// The item `uid` of `scope` reads again, or was written over. Returns
/// whether it had been set aside.
pub(super) fn clear(conn: &Connection, scope: Option<&str>, uid: &str) -> AppResult<bool> {
    let removed = conn.execute(
        "DELETE FROM quarantine WHERE space_id = ?1 AND uid = ?2",
        params![spaces::id(scope), uid],
    )?;
    Ok(removed > 0)
}

/// Forget what was set aside in `scope`, before a pull from the start
/// finds again what is still there.
pub(super) fn clear_space(conn: &Connection, scope: Option<&str>) -> AppResult<()> {
    conn.execute(
        "DELETE FROM quarantine WHERE space_id = ?1",
        params![spaces::id(scope)],
    )?;
    Ok(())
}

/// Whether the item `uid` of `scope` was deleted by a revision that does
/// not read.
pub(super) fn unreadable_delete(
    conn: &Connection,
    scope: Option<&str>,
    uid: &str,
) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM quarantine
          WHERE space_id = ?1 AND uid = ?2 AND deleted = 1)",
        params![spaces::id(scope), uid],
        |r| r.get(0),
    )?)
}

/// [`unreadable_delete`], and a pull met it before `before` (ms).
pub(super) fn unreadable_delete_seen_before(
    conn: &Connection,
    scope: Option<&str>,
    uid: &str,
    before: i64,
) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM quarantine
          WHERE space_id = ?1 AND uid = ?2 AND deleted = 1 AND seen_at < ?3)",
        params![spaces::id(scope), uid, before],
        |r| r.get(0),
    )?)
}

/// Whether `came_from`, which an item names as where the row it carries
/// was, is a delete that did not read, of the item the row has there.
/// Then that item is all there is to go by, see the module docs. The entry
/// ends: the move it was half of is done.
pub(super) fn source_set_aside(
    conn: &Connection,
    came_from: &Link,
    row_scope: Option<&str>,
    row_uid: Option<&str>,
) -> AppResult<bool> {
    if row_uid != Some(came_from.uid.as_str()) || wire_space(conn, row_scope)? != came_from.space {
        return Ok(false);
    }
    let removed = conn.execute(
        "DELETE FROM quarantine WHERE space_id = ?1 AND uid = ?2 AND deleted = 1",
        params![spaces::id(row_scope), came_from.uid],
    )?;
    Ok(removed > 0)
}

/// Whether the row `id` of `table` is at home outside `scope` under an item
/// deleted by a revision that does not read, and `came_from` names that
/// item. A delete in `scope` that came from there and says it was this row
/// is then the next step of the move it missed. The entry ends: the row
/// follows that step.
pub(super) fn left_unreadably(
    conn: &Connection,
    table: &str,
    id: &str,
    scope: Option<&str>,
    came_from: Option<&Link>,
) -> AppResult<bool> {
    // Only the step that starts at the row's own item.
    let Some(came_from) = came_from else {
        return Ok(false);
    };
    let kind = if table == "notes" { "note" } else { "folder" };
    let left: Option<(String, String)> = conn
        .query_row(
            &format!(
                "SELECT t.space_id, t.uid FROM {table} r
                   JOIN sync_items t ON t.kind = ?2 AND t.row_id = r.id AND t.state = 'live'
                   JOIN quarantine q ON q.space_id = t.space_id AND q.uid = t.uid
                    AND q.deleted = 1
                  WHERE r.id = ?1 AND r.claim = 'home' AND r.space_id != ?3"
            ),
            params![id, kind, spaces::id(scope)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((space_id, uid)) = left else {
        return Ok(false);
    };
    let scope = spaces::scope(space_id);
    if came_from.uid != uid || wire_space(conn, scope.as_deref())? != came_from.space {
        return Ok(false);
    }
    clear(conn, scope.as_deref(), &uid)?;
    Ok(true)
}

/// Rows that wait for an item that did not read, see the module docs. Each
/// goes where it was moved, at the top of that space, as the item would
/// have put it but with what it holds here. Nothing of it goes up for that:
/// a push is the user's choice, and a push of it writes over the item.
pub(super) fn arrive_where_awaited(db: &Db) -> AppResult<()> {
    // A later move of this device that would go on from an item nobody can
    // read waits for that item to say it is the row (`claim`), which it
    // never can. Deleting it on the word of one end is what that wait
    // keeps from happening, so the earlier move stands and the row goes to
    // its item instead.
    db.with_conn(|c| {
        let stuck: Vec<(String, String, String, String)> = {
            let mut stmt = c.prepare(
                "SELECT t.kind, t.row_id, t.space_id, t.uid
                   FROM sync_items t JOIN quarantine q
                     ON q.space_id = t.space_id AND q.uid = t.uid
                    AND q.deleted = 0 AND q.reason != 'key'
                  WHERE t.state = 'retiring' AND t.etag IS NULL AND t.deleted_at IS NULL
                    AND t.kind IN ('note', 'folder') AND t.row_id IS NOT NULL",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (kind, row_id, space_id, uid) in stuck {
            let table = if kind == "note" {
                "notes"
            } else {
                "collections"
            };
            let space = wire_space(c, spaces::scope(space_id.clone()).as_deref())?;
            c.execute(
                "DELETE FROM sync_items WHERE space_id = ?1 AND uid = ?2 AND state = 'retiring'",
                params![space_id, uid],
            )?;
            c.execute(
                &format!(
                    "UPDATE {table} SET claim = 'awaiting', waited = 0,
                            awaits_space = ?2, awaits_uid = ?3
                      WHERE id = ?1"
                ),
                params![row_id, space, uid],
            )?;
        }
        Ok(())
    })?;
    let waiting: Vec<(String, String, String, String, Option<String>)> = db.with_conn(|c| {
        let mut found = Vec::new();
        for table in ["collections", "notes"] {
            let mut stmt = c.prepare(&format!(
                "SELECT r.id, q.uid, q.etag, q.space_id
                   FROM {table} r JOIN quarantine q
                     ON q.uid = r.awaits_uid AND q.deleted = 0 AND q.reason != 'key'
                   JOIN spaces s ON s.id = q.space_id
                  WHERE r.claim != 'home'
                    AND r.awaits_space = COALESCE(s.collection_uid, s.id)"
            ))?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    table.to_string(),
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    spaces::scope(r.get(3)?),
                ))
            })?;
            found.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        Ok(found)
    })?;
    for (table, id, uid, etag, scope) in waiting {
        let top: Option<String> = db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT id FROM collections WHERE space_id = ?1 AND anchor = 1",
                params![spaces::id(scope.as_deref())],
                |r| r.get(0),
            )
            .optional()?)
        })?;
        let (rev, unsent): (i64, bool) = db.with_conn(|c| {
            Ok(c.query_row(
                &format!("SELECT rev, rev > pushed_rev FROM {table} WHERE id = ?1"),
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })?;
        let pulled = if table == "notes" {
            let payload = db.with_conn(|c| note_as_it_is(c, &id, top))?;
            claim_note(db, &payload, &uid, &etag, scope.as_deref(), true)?.done()
        } else {
            let payload = db.with_conn(|c| folder_as_it_is(c, &id, top))?;
            claim_folder(db, payload, &uid, &etag, scope.as_deref(), true)?.done()
        };
        // The claim's own write moves `rev` by one. More means the row was
        // edited meanwhile, and that edit goes up.
        if pulled && !unsent {
            db.with_conn(|c| {
                c.execute(
                    &format!("UPDATE {table} SET pushed_rev = rev WHERE id = ?1 AND rev = ?2"),
                    params![id, rev + 1],
                )?;
                Ok(())
            })?;
        }
        if pulled {
            log::warn!(
                "[sync] {table} {id} went where it was moved, to item {uid} that does not read"
            );
        }
    }
    Ok(())
}

fn row_link(r: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<Option<Link>> {
    let space: Option<String> = r.get(first)?;
    let uid: Option<String> = r.get(first + 1)?;
    Ok(space.zip(uid).map(|(space, uid)| Link { space, uid }))
}

fn note_as_it_is(conn: &Connection, id: &str, parent: Option<String>) -> AppResult<NotePayload> {
    use mindstream_storage_core::moves::{read_key, KEY_COLUMNS};
    Ok(conn.query_row(
        &format!(
            "SELECT title, position, created, modified, tags_state, trashed_at, yrs_state, body,
                    favourite, note_kind, from_space, from_uid, {KEY_COLUMNS}, unknown_fields
               FROM notes WHERE id = ?1"
        ),
        params![id],
        |r| {
            Ok(NotePayload {
                id: id.to_string(),
                parent_folder_id: parent,
                title: r.get(0)?,
                position: r.get(1)?,
                created: r.get(2)?,
                modified: r.get(3)?,
                tags_state: r.get::<_, Option<Vec<u8>>>(4)?.unwrap_or_default(),
                trashed_at: r.get(5)?,
                yrs_state: r.get::<_, Option<Vec<u8>>>(6)?.unwrap_or_default(),
                body: r.get(7)?,
                crypto_key: Vec::new(),
                favourite: r.get(8)?,
                note_kind: r.get(9)?,
                came_from: row_link(r, 10)?,
                order: read_key(r, 12)?,
                unknown: unknown_from_column(r.get(16)?),
            })
        },
    )?)
}

fn folder_as_it_is(
    conn: &Connection,
    id: &str,
    parent: Option<String>,
) -> AppResult<FolderPayload> {
    use mindstream_storage_core::moves::{read_key, KEY_COLUMNS};
    Ok(conn.query_row(
        &format!(
            "SELECT name, position, created, modified, trashed_at, from_space, from_uid,
                    {KEY_COLUMNS}, unknown_fields
               FROM collections WHERE id = ?1"
        ),
        params![id],
        |r| {
            Ok(FolderPayload {
                id: id.to_string(),
                parent_folder_id: parent,
                name: r.get(0)?,
                position: r.get(1)?,
                created: r.get(2)?,
                modified: r.get(3)?,
                trashed_at: r.get(4)?,
                came_from: row_link(r, 5)?,
                order: read_key(r, 7)?,
                unknown: unknown_from_column(r.get(11)?),
            })
        },
    )?)
}

// ---------- what the UI shows ----------

/// An item set aside, and where this device has it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct QuarantinedItem {
    /// `None` for the vault, the shared folder's collection uid otherwise.
    pub space: Option<String>,
    pub uid: String,
    /// See [`Unreadable::code`].
    pub reason: String,
    /// `note`, `folder`, `asset` or `signature`, when known.
    pub kind: Option<String>,
    /// The revision that did not read deletes the item.
    pub deleted: bool,
    /// When a pull last met it, RFC 3339.
    pub seen_at: String,
    /// The note this device has of it: the note itself, or the note an
    /// attachment belongs to.
    pub note_id: Option<String>,
    /// The folder this device has of it.
    pub folder_id: Option<String>,
    /// That note's title or that folder's name.
    pub title: Option<String>,
    /// The top folder of the shared folder it is in. `None` in the vault.
    pub space_top: Option<String>,
    /// This account may write to the space, and so put an older revision
    /// back.
    pub writable: bool,
}

/// Every item set aside, newest first.
pub fn list(conn: &Connection) -> AppResult<Vec<QuarantinedItem>> {
    // The row an item names: the one under its uid, or one waiting for it.
    let mut stmt = conn.prepare(
        "SELECT q.space_id, q.uid, q.reason, q.kind, q.deleted, q.seen_at,
                COALESCE(
                    (SELECT n.id FROM sync_items t JOIN notes n ON n.id = t.row_id
                      WHERE t.space_id = q.space_id AND t.uid = q.uid AND t.kind = 'note'),
                    (SELECT a.owning_note_id FROM sync_items t JOIN assets a
                                                   ON a.id = t.row_id AND a.space_id = t.space_id
                      WHERE t.space_id = q.space_id AND t.uid = q.uid AND t.kind = 'asset'),
                    (SELECT n.id FROM notes n
                      WHERE n.claim != 'home' AND n.awaits_uid = q.uid
                        AND n.awaits_space = COALESCE(s.collection_uid, s.id))),
                COALESCE(
                    (SELECT c.id FROM sync_items t JOIN collections c ON c.id = t.row_id
                      WHERE t.space_id = q.space_id AND t.uid = q.uid AND t.kind = 'folder'),
                    (SELECT c.id FROM collections c
                      WHERE c.claim != 'home' AND c.awaits_uid = q.uid
                        AND c.awaits_space = COALESCE(s.collection_uid, s.id))),
                (SELECT c.id FROM collections c WHERE c.space_id = q.space_id AND c.anchor = 1),
                s.kind = 'vault' OR s.shared_by_me = 1 OR s.role IS NOT 'read_only'
           FROM quarantine q JOIN spaces s ON s.id = q.space_id
          ORDER BY q.seen_at DESC, q.uid",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(QuarantinedItem {
            space: spaces::scope(r.get(0)?),
            uid: r.get(1)?,
            reason: r.get(2)?,
            kind: r.get(3)?,
            deleted: r.get(4)?,
            seen_at: mindstream_storage_core::time::to_rfc3339(r.get(5)?),
            note_id: r.get(6)?,
            folder_id: r.get(7)?,
            title: None,
            space_top: r.get(8)?,
            writable: r.get(9)?,
        })
    })?;
    let mut items = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    for item in &mut items {
        item.title = match (&item.note_id, &item.folder_id) {
            (Some(note), _) => conn
                .query_row("SELECT title FROM notes WHERE id = ?1", [note], |r| {
                    r.get(0)
                })
                .optional()?,
            (None, Some(folder)) => conn
                .query_row(
                    "SELECT name FROM collections WHERE id = ?1",
                    [folder],
                    |r| r.get(0),
                )
                .optional()?,
            _ => None,
        };
    }
    Ok(items)
}

#[tauri::command]
pub fn quarantine_list(db: tauri::State<'_, Db>) -> CommandResult<Vec<QuarantinedItem>> {
    Ok(db.with_conn(list)?)
}

// ---------- recovery ----------

/// How many of an item's revisions recovery looks through, newest first.
const REVISIONS_LOOKED_AT: usize = 500;

/// The newest revision of an item that reads.
#[derive(Debug, Clone, Serialize)]
pub struct ReadableRevision {
    pub etag: String,
    pub kind: String,
    /// The note's title, the folder's name, the attachment's file type.
    pub label: Option<String>,
    /// When it was written, from its metadata, RFC 3339.
    pub written_at: Option<String>,
    /// It is the item's current revision: there is nothing to put back,
    /// and the next sync reads it.
    pub current: bool,
}

/// Whether an error says what the server sent does not read, rather than
/// that it could not be asked.
fn unreadable_error(error: &EtebaseError) -> bool {
    matches!(
        error,
        EtebaseError::MsgPack(_)
            | EtebaseError::ProgrammingError(_)
            | EtebaseError::MissingContent(_)
            | EtebaseError::Padding(_)
            | EtebaseError::Base64(_)
            | EtebaseError::Encryption(_)
    )
}

/// The item `uid` of `scope` as the server has it now, if its key opens.
fn current_item(im: &ItemManager, uid: &str) -> AppResult<Option<Item>> {
    let options = FetchOptions::new().prefetch(&etebase::PrefetchOption::Medium);
    match im.fetch(uid, Some(&options)) {
        Ok(item) => Ok(Some(item)),
        Err(e) if unreadable_error(&e) => Ok(None),
        Err(e) => Err(AppError::from_server("fetch item", e)),
    }
}

/// The newest revision of `item` that reads as a whole item, not a delete.
/// `None` when none of the ones looked at does.
fn newest_readable(im: &ItemManager, item: &Item) -> AppResult<Option<Item>> {
    let mut iterator: Option<String> = None;
    let mut looked_at = 0;
    loop {
        let options = FetchOptions::new().iterator(iterator.as_deref()).limit(50);
        let page = im
            .item_revisions(item, Some(&options))
            .map_err(|e| AppError::from_server("list revisions", e))?;
        for revision in page.data() {
            looked_at += 1;
            let revision = if held_back(revision) {
                whole(im, revision)?
            } else {
                revision.clone()
            };
            if let Ok((_, _, body)) = read(&revision) {
                if !matches!(body, Body::Deleted | Body::Missing) {
                    return Ok(Some(revision));
                }
            }
        }
        if page.done() || looked_at >= REVISIONS_LOOKED_AT {
            return Ok(None);
        }
        iterator = page.iterator().map(str::to_string);
    }
}

fn describe(revision: &Item, current_etag: &str) -> Option<ReadableRevision> {
    let (kind, meta, body) = read(revision).ok()?;
    let label = match body {
        Body::Note(note) => Some(note.title),
        Body::Folder(folder) => Some(folder.name),
        Body::Asset(asset) => Some(asset.mime_type),
        Body::Signature(_) | Body::Deleted | Body::Missing => None,
    };
    Some(ReadableRevision {
        etag: revision.etag().to_string(),
        kind: item_kind(kind).to_string(),
        label,
        written_at: meta
            .mtime
            .filter(|ms| *ms > 0)
            .map(mindstream_storage_core::time::to_rfc3339),
        current: revision.etag() == current_etag,
    })
}

/// The item manager of the space `scope`.
fn space_items(db: &Db, account: &Account, scope: Option<&str>) -> AppResult<ItemManager> {
    let cm = account
        .collection_manager()
        .map_err(|e| AppError::InvalidArg(format!("collection_manager: {e}")))?;
    let uid = match scope {
        Some(scope) => scope.to_string(),
        None => db
            .with_conn(|c| Ok(spaces::vault_collection(c)?))?
            .ok_or_else(|| AppError::InvalidArg("the vault has not synced yet".into()))?,
    };
    let collection = cm
        .fetch(&uid, None)
        .map_err(|e| AppError::from_server("fetch space", e))?;
    cm.item_manager(&collection)
        .map_err(|e| AppError::InvalidArg(format!("item_manager: {e}")))
}

fn may_write(db: &Db, scope: Option<&str>) -> AppResult<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT kind = 'vault' OR shared_by_me = 1 OR role IS NOT 'read_only'
               FROM spaces WHERE id = ?1",
            params![spaces::id(scope)],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(false))
    })
}

fn find_impl(
    db: &Db,
    account: &Account,
    scope: Option<&str>,
    uid: &str,
) -> AppResult<Option<ReadableRevision>> {
    let im = space_items(db, account, scope)?;
    let Some(current) = current_item(&im, uid)? else {
        return Ok(None);
    };
    Ok(newest_readable(&im, &current)?.and_then(|found| describe(&found, current.etag())))
}

fn restore_impl(
    db: &Db,
    account: &Account,
    scope: Option<&str>,
    uid: &str,
    etag: &str,
) -> AppResult<()> {
    if !may_write(db, scope)? {
        return Err(AppError::Refused {
            reason: "read_only",
            message: "this account may only read this shared folder".into(),
        });
    }
    let im = space_items(db, account, scope)?;
    let current = current_item(&im, uid)?;
    let found = match &current {
        Some(current) => newest_readable(&im, current)?,
        None => None,
    };
    let (Some(mut current), Some(found)) = (current, found) else {
        return Err(AppError::Refused {
            reason: "nothing_readable",
            message: format!("no revision of item {uid} reads"),
        });
    };
    // Only the revision the user was shown, and only while it is still the
    // newest that reads.
    if found.etag() != etag {
        return Err(AppError::Refused {
            reason: "changed",
            message: format!("item {uid} changed since it was looked at"),
        });
    }
    if current.etag() != found.etag() {
        let meta = found
            .meta_raw()
            .map_err(|e| AppError::InvalidArg(format!("read revision meta: {e}")))?;
        let content = found
            .content()
            .map_err(|e| AppError::InvalidArg(format!("read revision content: {e}")))?;
        current
            .set_meta_raw(&meta)
            .and_then(|()| current.set_content(&content))
            .map_err(|e| AppError::InvalidArg(format!("write revision: {e}")))?;
        im.transaction([&current].into_iter(), None)
            .map_err(|e| AppError::from_server("put revision back", e))?;
        log::info!("[sync] item {uid}: put revision {etag} back");
    }
    // The entry stays until a pull reads what is there now. That pull also
    // brings what was passed over while it did not read, see `pull_space`.
    Ok(())
}

#[cfg(test)]
pub(super) fn find_for_tests(
    db: &Db,
    account: &Account,
    scope: Option<&str>,
    uid: &str,
) -> AppResult<Option<ReadableRevision>> {
    find_impl(db, account, scope, uid)
}

#[cfg(test)]
pub(super) fn restore_for_tests(
    db: &Db,
    account: &Account,
    scope: Option<&str>,
    uid: &str,
    etag: &str,
) -> AppResult<()> {
    restore_impl(db, account, scope, uid, etag)
}

/// Run `task` with the account, while no sync runs.
async fn with_account<T: Send + 'static>(
    app: tauri::AppHandle,
    label: &'static str,
    task: impl FnOnce(&Db, &Account) -> AppResult<T> + Send + 'static,
) -> CommandResult<T> {
    let scheduler_state = app.state::<scheduler::SyncScheduler>();
    let _guard = scheduler_state.acquire_in_flight().await;
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    let app_for_blocking = app.clone();
    Ok(tauri::async_runtime::spawn_blocking(move || {
        let _job = job;
        let app = app_for_blocking;
        catch_blocking_panic(label, || {
            auth::check_session_server(&app).map_err(|e| e.to_string())?;
            let account = auth::try_restore(&app)
                .map_err(|e| format!("restore session: {e}"))?
                .ok_or_else(|| "not signed in".to_string())?;
            let db = app.state::<Db>();
            task(&db, &account).map_err(|e| e.to_string())
        })
    })
    .await
    .map_err(|e| format!("{label} task: {e}"))??)
}

/// The newest revision of a set-aside item that reads, for the user to
/// look at before putting it back. `None` when there is none.
#[tauri::command]
pub async fn quarantine_find_readable(
    app: tauri::AppHandle,
    space: Option<String>,
    uid: String,
) -> CommandResult<Option<ReadableRevision>> {
    with_account(app, "quarantine", move |db, account| {
        find_impl(db, account, space.as_deref(), &uid)
    })
    .await
}

/// Put the revision `etag` back as the item's current one. The caller syncs
/// next, which reads it.
#[tauri::command]
pub async fn quarantine_restore(
    app: tauri::AppHandle,
    space: Option<String>,
    uid: String,
    etag: String,
) -> CommandResult<()> {
    with_account(app, "quarantine", move |db, account| {
        restore_impl(db, account, space.as_deref(), &uid, &etag)
    })
    .await
}

/// Write an item that does not read into a space, as a broken or hostile
/// client would: metadata that does not read over the item `uid`, which
/// stays deleted if it was, or content that does not read over the note
/// `note_id`, or a new note item. Returns its uid. For the sync lab.
#[cfg(feature = "e2e-data-dir")]
#[tauri::command]
pub async fn e2e_write_unreadable(
    app: tauri::AppHandle,
    space: Option<String>,
    note_id: Option<String>,
    uid: Option<String>,
) -> CommandResult<String> {
    with_account(app, "e2e", move |db, account| {
        let im = space_items(db, account, space.as_deref())?;
        if let Some(uid) = uid {
            let mut item = im
                .fetch(&uid, None)
                .map_err(|e| AppError::from_server("fetch item", e))?;
            item.set_meta_raw(b"\xc1")
                .map_err(|e| AppError::InvalidArg(e.to_string()))?;
            im.batch([&item].into_iter(), None)
                .map_err(|e| AppError::from_server("write item", e))?;
            return Ok(uid);
        }
        let item = match note_id {
            Some(id) => {
                let (uid, _) = db
                    .with_conn(|c| Ok(sync_items::live(c, "note", &id)?))?
                    .ok_or_else(|| AppError::NotFound(format!("item of note {id}")))?;
                let mut item = im
                    .fetch(&uid, None)
                    .map_err(|e| AppError::from_server("fetch item", e))?;
                item.set_content(b"unreadable")
                    .map_err(|e| AppError::InvalidArg(e.to_string()))?;
                item
            }
            None => {
                let mut meta = ItemMetadata::new();
                meta.set_item_type(Some(ITEM_TYPE_NOTE));
                im.create(&meta, b"unreadable")
                    .map_err(|e| AppError::InvalidArg(e.to_string()))?
            }
        };
        im.batch([&item].into_iter(), None)
            .map_err(|e| AppError::from_server("write item", e))?;
        Ok(item.uid().to_string())
    })
    .await
}

/// The live item of the row `row_id` of `kind`, and its space.
#[cfg(feature = "e2e-data-dir")]
fn live_item(
    db: &Db,
    account: &Account,
    kind: &str,
    row_id: &str,
) -> AppResult<(ItemManager, Item)> {
    let (uid, space): (String, String) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT uid, space_id FROM sync_items
                  WHERE kind = ?1 AND row_id = ?2 AND state = 'live'",
                params![kind, row_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
        })?
        .ok_or_else(|| AppError::NotFound(format!("item of {kind} {row_id}")))?;
    let im = space_items(db, account, spaces::scope(space).as_deref())?;
    let item = im
        .fetch(&uid, None)
        .map_err(|e| AppError::from_server("fetch item", e))?;
    Ok((im, item))
}

/// The msgpack map `raw` with its `colour` set, as a later version that
/// knows that field writes it.
#[cfg(feature = "e2e-data-dir")]
fn with_colour(raw: &[u8], colour: &str) -> AppResult<Vec<u8>> {
    let Ok(rmpv::Value::Map(mut map)) = rmpv::decode::read_value(&mut &raw[..]) else {
        return Err(AppError::InvalidArg("not a msgpack map".into()));
    };
    map.retain(|(key, _)| key.as_str() != Some("colour"));
    map.push(("colour".into(), colour.into()));
    let mut out = Vec::new();
    rmpv::encode::write_value(&mut out, &rmpv::Value::Map(map))
        .map_err(|e| AppError::InvalidArg(e.to_string()))?;
    Ok(out)
}

#[cfg(feature = "e2e-data-dir")]
fn colour_of(raw: &[u8]) -> Option<String> {
    let rmpv::Value::Map(map) = rmpv::decode::read_value(&mut &raw[..]).ok()? else {
        return None;
    };
    map.into_iter()
        .find(|(key, _)| key.as_str() == Some("colour"))
        .and_then(|(_, value)| value.as_str().map(str::to_string))
}

/// Write as a later version of the app would, for the sync lab: a field
/// `colour` this version does not know in the content and metadata of the
/// row `row_id` of `kind`, or a new item of `item_type` in `space` (its uid
/// is returned), or the delete of the item `delete` there.
#[cfg(feature = "e2e-data-dir")]
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn e2e_write_later(
    app: tauri::AppHandle,
    space: Option<String>,
    kind: Option<String>,
    row_id: Option<String>,
    colour: Option<String>,
    item_type: Option<String>,
    delete: Option<String>,
) -> CommandResult<String> {
    with_account(app, "e2e", move |db, account| {
        let (im, item) = match (kind, row_id, item_type, delete) {
            (Some(kind), Some(row_id), ..) => {
                let colour = colour.unwrap_or_else(|| "teal".into());
                let (im, mut item) = live_item(db, account, &kind, &row_id)?;
                let content = item
                    .content()
                    .map_err(|e| AppError::InvalidArg(e.to_string()))?;
                let meta = item
                    .meta_raw()
                    .map_err(|e| AppError::InvalidArg(e.to_string()))?;
                let (content, meta) = (
                    with_colour(&content, &colour)?,
                    with_colour(&meta, &colour)?,
                );
                item.set_content(&content)
                    .and_then(|_| item.set_meta_raw(&meta))
                    .map_err(|e| AppError::InvalidArg(e.to_string()))?;
                (im, item)
            }
            (_, _, Some(item_type), _) => {
                let im = space_items(db, account, space.as_deref())?;
                let mut meta = ItemMetadata::new();
                meta.set_item_type(Some(item_type));
                let content = rmp_serde::to_vec_named(&std::collections::BTreeMap::from([(
                    "id",
                    "from-a-later-version",
                )]))
                .map_err(|e| AppError::InvalidArg(e.to_string()))?;
                let item = im
                    .create(&meta, &content)
                    .map_err(|e| AppError::InvalidArg(e.to_string()))?;
                (im, item)
            }
            (_, _, _, Some(uid)) => {
                let im = space_items(db, account, space.as_deref())?;
                let mut item = im
                    .fetch(&uid, None)
                    .map_err(|e| AppError::from_server("fetch item", e))?;
                item.delete()
                    .map_err(|e| AppError::InvalidArg(e.to_string()))?;
                (im, item)
            }
            _ => return Err(AppError::InvalidArg("nothing to write".into())),
        };
        im.batch([&item].into_iter(), None)
            .map_err(|e| AppError::from_server("write item", e))?;
        Ok(item.uid().to_string())
    })
    .await
}

/// Write a new note or folder item `id`, named `name`, into the shared space
/// `space` as a member of it could, filed under `parent` whatever space that
/// folder is in. Returns its uid. For the sync lab.
#[cfg(feature = "e2e-data-dir")]
#[tauri::command]
pub async fn e2e_write_filed(
    app: tauri::AppHandle,
    space: String,
    kind: String,
    id: String,
    name: String,
    parent: Option<String>,
) -> CommandResult<String> {
    with_account(app, "e2e", move |db, account| {
        let im = space_items(db, account, Some(&space))?;
        let now = mindstream_storage_core::time::now_ms();
        let (item_type, content) = match kind.as_str() {
            "note" => (
                ITEM_TYPE_NOTE,
                rmp_serde::to_vec_named(&NotePayload {
                    id,
                    parent_folder_id: parent,
                    title: name,
                    position: 0,
                    created: now,
                    modified: now,
                    tags_state: mindstream_storage_core::tags_crdt::init(&[]),
                    trashed_at: None,
                    yrs_state: Vec::new(),
                    body: String::new(),
                    crypto_key: Vec::new(),
                    favourite: false,
                    note_kind: "markdown".into(),
                    order: Default::default(),
                    came_from: None,
                    unknown: Default::default(),
                }),
            ),
            _ => (
                ITEM_TYPE_FOLDER,
                rmp_serde::to_vec_named(&FolderPayload {
                    id,
                    parent_folder_id: parent,
                    name,
                    position: 0,
                    created: now,
                    modified: now,
                    trashed_at: None,
                    order: Default::default(),
                    came_from: None,
                    unknown: Default::default(),
                }),
            ),
        };
        let content = content.map_err(|e| AppError::InvalidArg(e.to_string()))?;
        let mut meta = ItemMetadata::new();
        meta.set_item_type(Some(item_type));
        let item = im
            .create(&meta, &content)
            .map_err(|e| AppError::InvalidArg(e.to_string()))?;
        im.batch([&item].into_iter(), None)
            .map_err(|e| AppError::from_server("write item", e))?;
        Ok(item.uid().to_string())
    })
    .await
}

/// The `colour` the server's item of the row `row_id` of `kind` has in its
/// content and in its metadata, for the sync lab.
#[cfg(feature = "e2e-data-dir")]
#[tauri::command]
pub async fn e2e_later_colour(
    app: tauri::AppHandle,
    kind: String,
    row_id: String,
) -> CommandResult<(Option<String>, Option<String>)> {
    with_account(app, "e2e", move |db, account| {
        let (_, item) = live_item(db, account, &kind, &row_id)?;
        let content = item
            .content()
            .map_err(|e| AppError::InvalidArg(e.to_string()))?;
        let meta = item
            .meta_raw()
            .map_err(|e| AppError::InvalidArg(e.to_string()))?;
        Ok((colour_of(&content), colour_of(&meta)))
    })
    .await
}
