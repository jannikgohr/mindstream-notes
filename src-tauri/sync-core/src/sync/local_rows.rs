//! Reading the local rows that need pushing and the spaces' pull cursors.
//!
//! Everything push needs to know about the SQLite side lives here: the
//! `Unpushed*` row structs, their loaders, and the cursors. Keeping it separate
//! from `push` means the SQL can be tested without an Etebase account.

use super::*;
use mindstream_storage_core::moves::{read_key, MoveKey, KEY_COLUMNS};

// ---------- Local row reading ----------

pub(super) struct UnpushedFolder {
    pub(super) id: String,
    pub(super) parent_collection_id: Option<String>,
    pub(super) name: String,
    pub(super) position: i64,
    pub(super) created: i64,
    pub(super) modified: i64,
    pub(super) etebase_uid: Option<String>,
    /// The `rev` read, which the push acknowledges.
    pub(super) rev: i64,
    pub(super) trashed_at: Option<i64>,
    pub(super) order: MoveKey,
    /// The item this row's item came from, see `claim::arrived`.
    pub(super) came_from: Option<Link>,
    pub(super) unknown: Unknown,
}

#[derive(Clone, Copy)]
pub(super) struct VaultCollectionCandidate {
    pub(super) is_deleted: bool,
    pub(super) access_level: CollectionAccessLevel,
}

impl From<&Collection> for VaultCollectionCandidate {
    fn from(collection: &Collection) -> Self {
        Self {
            is_deleted: collection.is_deleted(),
            access_level: collection.access_level(),
        }
    }
}

/// Whether a collection of the vault's type can be this account's vault.
/// One the account can only read is somebody else's, shared by a client that
/// is not this app.
pub(super) fn usable_vault_collection(candidate: &VaultCollectionCandidate) -> bool {
    !candidate.is_deleted && !matches!(candidate.access_level, CollectionAccessLevel::ReadOnly)
}

pub(super) struct UnpushedNote {
    pub(super) id: String,
    pub(super) parent_collection_id: Option<String>,
    pub(super) title: String,
    pub(super) position: i64,
    pub(super) created: i64,
    pub(super) modified: i64,
    pub(super) trashed_at: Option<i64>,
    pub(super) yrs_state: Vec<u8>,
    pub(super) etebase_uid: Option<String>,
    pub(super) rev: i64,
    pub(super) tags: Vec<String>,
    /// Rendered markdown snapshot, pushed so peers don't have to render
    /// markdown from the XmlFragment.
    pub(super) body: String,
    pub(super) note_kind: String,
    pub(super) payload_schema: Option<u32>,
    pub(super) tags_state: Vec<u8>,
    /// The row has no tags state: `tags_state` was made from its tags.
    pub(super) tags_state_made: bool,
    pub(super) plugin_data_state: Vec<u8>,
    pub(super) order: MoveKey,
    /// The item this row's item came from, see `claim::arrived`.
    pub(super) came_from: Option<Link>,
    pub(super) unknown: Unknown,
}

impl UnpushedNote {
    /// The tags state to store once it went up. Not one without a tag: it
    /// is the same for every note, and storing it would write the row whole.
    pub(super) fn new_tags_state(&self) -> Option<&[u8]> {
        (self.tags_state_made && !self.tags.is_empty()).then_some(&self.tags_state)
    }
}

fn stored_link(space: Option<String>, uid: Option<String>) -> Option<Link> {
    Some(Link {
        space: space?,
        uid: uid?,
    })
}

pub(super) fn load_tags_for_note(conn: &Connection, note_id: &str) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare("SELECT tag FROM note_tags WHERE note_id = ?1 ORDER BY tag")?;
    let rows = stmt.query_map(params![note_id], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Whether a folder from `{parent}` up waits for an item of another space,
/// see `claim`. Nothing in it is sent meanwhile.
fn in_waiting_folder(parent: &str) -> String {
    format!(
        "EXISTS(WITH RECURSIVE up(id) AS (
                    SELECT {parent}
                    UNION
                    SELECT c.parent_collection_id FROM collections c JOIN up ON c.id = up.id
                )
                SELECT 1 FROM up JOIN collections w ON w.id = up.id WHERE w.claim != 'home')"
    )
}

pub(super) fn load_unpushed_folders(
    db: &Db,
    scope: Option<&str>,
) -> AppResult<Vec<UnpushedFolder>> {
    db.with_conn(|c| {
        // The scope predicate routes each row to its home collection: a NULL `scope`
        // matches only unscoped (vault) rows, a scope id matches only that
        // scope's rows.
        let mut stmt = c.prepare(&format!(
            "SELECT id, parent_collection_id, name, position, created, modified, {},
                    trashed_at, {KEY_COLUMNS}, from_space, from_uid, rev, unknown_fields
             FROM collections WHERE rev > pushed_rev
               AND NOT {}
               AND space_id = ?1",
            live_uid_sql("folder", "collections.id"),
            in_waiting_folder("collections.id")
        ))?;
        let rows = stmt.query_map(params![spaces::id(scope)], |r| {
            Ok(UnpushedFolder {
                id: r.get(0)?,
                parent_collection_id: r.get(1)?,
                name: r.get(2)?,
                position: r.get(3)?,
                created: r.get(4)?,
                modified: r.get(5)?,
                etebase_uid: r.get(6)?,
                rev: r.get(14)?,
                trashed_at: r.get(7)?,
                order: read_key(r, 8)?,
                came_from: stored_link(r.get(12)?, r.get(13)?),
                unknown: unknown_from_column(r.get(15)?),
            })
        })?;
        let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        parents_first(c, &mut rows)?;
        Ok(rows)
    })
}

/// Put every folder after the folders above it, as the tree stands when
/// `rows` were read. A batch cut for size then leaves the server a tree
/// after each part: a folder that goes up finds its new parents there.
fn parents_first(c: &Connection, rows: &mut [UnpushedFolder]) -> AppResult<()> {
    let mut stmt = c.prepare("SELECT id, parent_collection_id FROM collections")?;
    let parents = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let parents: HashMap<String, Option<String>> = parents.collect::<rusqlite::Result<_>>()?;
    let depth = |id: &str| {
        let mut depth = 0;
        let mut at = parents.get(id).cloned().flatten();
        while let Some(parent) = at.filter(|_| depth <= parents.len()) {
            depth += 1;
            at = parents.get(&parent).cloned().flatten();
        }
        depth
    };
    rows.sort_by_cached_key(|row| depth(&row.id));
    Ok(())
}

/// Whether the folder of a note has yet to go up in the note's space. The
/// folders go up first, so it was held back, and the note waits with it:
/// another device would leave the note at the top of the space for good.
fn in_unsent_folder() -> String {
    format!(
        "EXISTS(SELECT 1 FROM collections p
                 WHERE p.id = notes.parent_collection_id AND p.space_id = notes.space_id
                   AND p.rev > p.pushed_rev AND NOT {})",
        has_live_sql("folder", "p.id")
    )
}

pub(super) fn load_unpushed_notes(db: &Db, scope: Option<&str>) -> AppResult<Vec<UnpushedNote>> {
    // A note's tags have to be the ones it had when it was read: a tags state
    // made from later ones would give a tag an insertion besides its own.
    let (mut rows, mut by_id) = db.with_conn(|c| {
        let snapshot = c.unchecked_transaction()?;
        let rows = unpushed_note_rows(&snapshot, scope)?;
        let tags = if rows.is_empty() {
            HashMap::new()
        } else {
            unpushed_note_tags(&snapshot, scope)?
        };
        Ok((rows, tags))
    })?;
    // A plugin document goes up with its text history: one without a state,
    // made or pulled body-only, gets the seed every device builds alike from
    // the same body. The row keeps what it has, as nothing in it changed.
    for row in &mut rows {
        if row.yrs_state.is_empty()
            && !row.body.is_empty()
            && crate::notes::is_valid_plugin_note_kind(&row.note_kind)
            && mindstream_storage_core::note_schema::is_known(
                &row.note_kind,
                row.payload_schema.map(i64::from),
            )
        {
            row.yrs_state = yrs_doc::seed(&row.id, &row.body);
        }
    }
    Ok(rows
        .into_iter()
        .map(|mut n| {
            n.tags = by_id.remove(&n.id).unwrap_or_default();
            if n.tags_state.is_empty() {
                n.tags_state = tags_crdt::init(&n.tags);
                n.tags_state_made = true;
            }
            n
        })
        .collect())
}

fn unpushed_note_rows(c: &Connection, scope: Option<&str>) -> AppResult<Vec<UnpushedNote>> {
    let mut stmt = c.prepare(&format!(
        "SELECT id, parent_collection_id, title, position, created, modified,
                trashed_at, yrs_state, {}, body, note_kind,
                tags_state, {KEY_COLUMNS}, from_space, from_uid, rev, unknown_fields,
                plugin_data_state, payload_schema
         FROM notes WHERE rev > pushed_rev AND claim = 'home'
           AND NOT {}
           AND NOT {}
           AND space_id = ?1",
        live_uid_sql("note", "notes.id"),
        in_waiting_folder("notes.parent_collection_id"),
        in_unsent_folder()
    ))?;
    let rows = stmt.query_map(params![spaces::id(scope)], |r| {
        Ok(UnpushedNote {
            id: r.get(0)?,
            parent_collection_id: r.get(1)?,
            title: r.get(2)?,
            position: r.get(3)?,
            created: r.get(4)?,
            modified: r.get(5)?,
            trashed_at: r.get(6)?,
            yrs_state: r.get::<_, Option<Vec<u8>>>(7)?.unwrap_or_default(),
            etebase_uid: r.get(8)?,
            rev: r.get(18)?,
            tags: Vec::new(),
            body: r.get(9)?,
            note_kind: r.get(10)?,
            tags_state: r.get::<_, Option<Vec<u8>>>(11)?.unwrap_or_default(),
            tags_state_made: false,
            order: read_key(r, 12)?,
            came_from: stored_link(r.get(16)?, r.get(17)?),
            unknown: unknown_from_column(r.get(19)?),
            plugin_data_state: r.get::<_, Option<Vec<u8>>>(20)?.unwrap_or_default(),
            payload_schema: r.get(21)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Only the notes being pushed need tags. Walking the entire tag table once
/// per visited space makes a small edit cost the size of the vault.
fn unpushed_note_tags(
    c: &Connection,
    scope: Option<&str>,
) -> AppResult<HashMap<String, Vec<String>>> {
    let mut by_id: HashMap<String, Vec<String>> = HashMap::new();
    let mut stmt = c.prepare(
        "SELECT t.note_id, t.tag FROM notes n
         JOIN note_tags t ON t.note_id = n.id
         WHERE n.rev > n.pushed_rev
           AND n.space_id = ?1
         ORDER BY t.tag",
    )?;
    let mut rs = stmt.query(params![spaces::id(scope)])?;
    while let Some(r) = rs.next()? {
        by_id.entry(r.get(0)?).or_default().push(r.get(1)?);
    }
    Ok(by_id)
}

pub(super) struct UnpushedAsset {
    pub(super) id: String,
    pub(super) owning_note_id: String,
    pub(super) mime_type: String,
    /// How many bytes it is, for [`load_asset_bytes`] to read.
    pub(super) weight: usize,
    pub(super) size: i64,
    pub(super) created: i64,
    pub(super) modified: i64,
    pub(super) etebase_uid: Option<String>,
    pub(super) rev: i64,
    pub(super) unknown: Unknown,
}

pub(super) fn load_unpushed_assets(db: &Db, scope: Option<&str>) -> AppResult<Vec<UnpushedAsset>> {
    db.with_conn(|c| {
        // owning_note_id IS NOT NULL filters out assets orphaned by a
        // note delete that hasn't been swept yet. AssetPayload requires a
        // live anchor, and an orphan is about to be freed anyway: the sweep
        // retires its item when it goes.
        let mut stmt = c.prepare(&format!(
            "SELECT id, owning_note_id, mime_type, length(bytes), size,
                    created, modified, {}, rev, unknown_fields
             FROM assets WHERE rev > pushed_rev
               AND owning_note_id IS NOT NULL
               AND NOT EXISTS(SELECT 1 FROM notes n
                               WHERE n.id = assets.owning_note_id
                                 AND (n.claim != 'home' OR n.space_id != assets.space_id
                                      OR NOT {}))
               AND space_id = ?1",
            sync_items::asset_live_uid_sql("assets"),
            has_live_sql("note", "n.id")
        ))?;
        let rows = stmt.query_map(params![spaces::id(scope)], |r| {
            Ok(UnpushedAsset {
                id: r.get(0)?,
                owning_note_id: r.get(1)?,
                mime_type: r.get(2)?,
                weight: r.get::<_, i64>(3)? as usize,
                size: r.get(4)?,
                created: r.get(5)?,
                modified: r.get(6)?,
                etebase_uid: r.get(7)?,
                rev: r.get(8)?,
                unknown: unknown_from_column(r.get(9)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// The content of the attachment `id` as [`load_unpushed_assets`] saw it at
/// `rev`. `None` when it has changed or gone since.
pub(super) fn load_asset_bytes(
    db: &Db,
    scope: Option<&str>,
    id: &str,
    rev: i64,
) -> AppResult<Option<Vec<u8>>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT bytes FROM assets WHERE space_id = ?1 AND id = ?2 AND rev = ?3",
            params![spaces::id(scope), id, rev],
            |r| r.get(0),
        )
        .optional()?)
    })
}

pub(super) struct UnpushedSignature {
    pub(super) id: String,
    pub(super) data: String,
    pub(super) created: i64,
    pub(super) modified: i64,
    pub(super) etebase_uid: Option<String>,
    pub(super) rev: i64,
    pub(super) unknown: Unknown,
}

pub(super) fn load_unpushed_signatures(db: &Db) -> AppResult<Vec<UnpushedSignature>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT id, data, created, modified, {}, rev, unknown_fields
             FROM signatures WHERE rev > pushed_rev",
            live_uid_sql("signature", "signatures.id")
        ))?;
        let rows = stmt.query_map([], |r| {
            Ok(UnpushedSignature {
                id: r.get(0)?,
                data: r.get(1)?,
                created: r.get(2)?,
                modified: r.get(3)?,
                etebase_uid: r.get(4)?,
                rev: r.get(5)?,
                unknown: unknown_from_column(r.get(6)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

pub(super) struct UnpushedFavourite {
    /// The note's id.
    pub(super) id: String,
    pub(super) created: i64,
    pub(super) etebase_uid: Option<String>,
    pub(super) rev: i64,
    pub(super) unknown: Unknown,
}

pub(super) fn load_unpushed_favourites(db: &Db) -> AppResult<Vec<UnpushedFavourite>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT id, created, {}, rev, unknown_fields
             FROM favourites WHERE rev > pushed_rev",
            live_uid_sql("favourite", "favourites.id")
        ))?;
        let rows = stmt.query_map([], |r| {
            Ok(UnpushedFavourite {
                id: r.get(0)?,
                created: r.get(1)?,
                etebase_uid: r.get(2)?,
                rev: r.get(3)?,
                unknown: unknown_from_column(r.get(4)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

// ---------- cursors ----------

/// The pull cursor of the space `scope`.
pub(super) fn load_cursor(db: &Db, scope: Option<&str>) -> AppResult<Option<String>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT stoken FROM spaces WHERE id = ?1",
            params![spaces::id(scope)],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
    })
}

pub(super) fn save_cursor(db: &Db, scope: Option<&str>, stoken: Option<&str>) -> AppResult<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET stoken = ?2 WHERE id = ?1",
            params![spaces::id(scope), stoken],
        )?;
        Ok(())
    })
}

/// Drop the cursor of the space `scope` if it is to be read again
/// (`restored`). It stays marked until [`was_read`].
pub(super) fn read_again(db: &Db, scope: Option<&str>) -> AppResult<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET stoken = NULL, read_again = 2 WHERE id = ?1 AND read_again > 0",
            params![spaces::id(scope)],
        )?;
        Ok(())
    })
}

/// A pull of the space `scope` went through. Returns whether something it
/// brought asks for another one from the start.
pub(super) fn was_read(db: &Db, scope: Option<&str>) -> AppResult<bool> {
    db.with_conn(|c| {
        let scope = spaces::id(scope);
        c.execute(
            "UPDATE spaces SET read_again = 0 WHERE id = ?1 AND read_again = 2",
            [scope],
        )?;
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM spaces WHERE id = ?1 AND read_again = 1)",
            [scope],
            |r| r.get(0),
        )?)
    })
}

// ---------- what waits to be sent ----------
//
// A sync only visits a space the server changed or this device has work
// for. These say whether it has. They must name every row the pushes above
// would send: a row they miss is not sent until the next sync that visits
// its space for another reason. Naming one row too many only costs a visit.

/// Whether the vault has anything to send: a row to upload or a deletion to
/// pass on.
pub(super) fn vault_has_local_work(db: &Db) -> AppResult<bool> {
    db.with_conn(vault_work)
}

/// Whether a sync has anything to send, wherever it is.
pub fn anything_to_send(c: &Connection) -> AppResult<bool> {
    Ok(vault_work(c)? || !scopes_work(c)?.is_empty())
}

fn vault_work(c: &Connection) -> AppResult<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM collections
                            WHERE rev > pushed_rev AND space_id = 'vault')
                 OR EXISTS(SELECT 1 FROM notes WHERE rev > pushed_rev AND space_id = 'vault')
                 OR EXISTS(SELECT 1 FROM assets
                            WHERE rev > pushed_rev AND owning_note_id IS NOT NULL
                              AND space_id = 'vault')
                 OR EXISTS(SELECT 1 FROM signatures WHERE rev > pushed_rev)
                 OR EXISTS(SELECT 1 FROM favourites WHERE rev > pushed_rev)
                 OR EXISTS(SELECT 1 FROM trash_retention WHERE pick IS NOT NULL)
                 OR EXISTS(SELECT 1 FROM spaces WHERE id = 'vault' AND read_again > 0)
                 OR EXISTS(SELECT 1 FROM sync_items
                            WHERE space_id = 'vault' AND state = 'retiring')",
        [],
        |r| r.get(0),
    )?)
}

/// The shared folders that have anything to send.
pub(super) fn scopes_with_local_work(db: &Db) -> AppResult<Vec<String>> {
    db.with_conn(scopes_work)
}

fn scopes_work(c: &Connection) -> AppResult<Vec<String>> {
    let mut stmt = c.prepare(
        "SELECT space_id FROM collections
              WHERE rev > pushed_rev AND space_id != 'vault'
             UNION
             SELECT space_id FROM notes
              WHERE rev > pushed_rev AND space_id != 'vault'
             UNION
             SELECT space_id FROM assets
              WHERE rev > pushed_rev AND owning_note_id IS NOT NULL
                AND space_id != 'vault'
             UNION
             SELECT space_id FROM sync_items
              WHERE space_id != 'vault' AND state = 'retiring'
             UNION
             SELECT id FROM spaces WHERE id != 'vault' AND read_again > 0
             ORDER BY 1",
    )?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}
