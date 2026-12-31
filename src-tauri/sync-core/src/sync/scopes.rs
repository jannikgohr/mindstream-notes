//! Syncing shared folders.
//!
//! A shared folder (see `crate::sharing`) is one collection, and its
//! folders, notes and attachments are items in it. Being a member of the
//! collection is what having the folder means, for the owner and for
//! everyone invited alike. A sync visits the shared collections the server
//! says changed and the ones this device has something to send to, and
//! pulls and pushes each. The pull is the vault's own `pull_space`, told
//! which scope the rows belong to.
//!
//! Rows of a shared folder carry its collection's uid as `space_id`.
//! The vault's pull and push leave those rows alone and the ones here take
//! only them, so a row lives in one collection.
//!
//! The work is done in the same phases as the vault's, and `sync::run`
//! runs each phase for the vault and for every shared folder before it
//! starts the next: pull, then deletions, then what is new.
//!
//! All of this is best effort. What goes wrong with a shared folder is
//! logged, never passed on, so a broken share cannot stop the user's own
//! notes from syncing.

use std::collections::HashSet;

use etebase::managers::{CollectionManager, ItemManager};
use etebase::{Account, Collection, CollectionAccessLevel};
use mindstream_storage_core::note_schema;
use mindstream_storage_core::spaces;
use mindstream_storage_core::sync_items::unchanged;
use rusqlite::{params, Connection, OptionalExtension};

use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::sharing::{
    decode_manifest, keep_unpushed_notes, lost_folders_wait, open_space, purge_lost_shares,
    reconcile_revoked_shares, rename_space, share_access_level_to_db, ShareAccessLevel,
};

use super::format::{self, FormatHold, Standing};
use super::{
    drain_retiring_absorbing, pull_space, push_assets, push_folders, push_notes, record_replaced,
    room_keys, scopes_to_fetch, scopes_with_local_work, Changes, Held, LimitReached, ShareTop,
    Sources, SpacePull, SyncDelta,
};

/// A shared folder this sync has pulled, and may have to push to.
pub(super) struct OpenScope {
    collection: Collection,
    im: ItemManager,
    access: CollectionAccessLevel,
    root_folder_id: String,
    /// The folder is at an older format that only its owner can raise, see
    /// [`format`]. What this device changed in it waits.
    waits_for_owner: bool,
}

impl OpenScope {
    pub(super) fn scope(&self) -> &str {
        self.collection.uid()
    }

    /// Someone who may only read cannot upload. Pushing anyway fails on the
    /// server and leaves the edited row unsent, so every later sync would
    /// retry the same doomed push. Such a member pulls and never pushes.
    fn writable(&self) -> bool {
        !matches!(self.access, CollectionAccessLevel::ReadOnly)
    }

    fn pushes(&self) -> bool {
        self.writable() && !self.waits_for_owner
    }
}

/// The shared folders a sync pulled, for its push phase.
pub(super) struct PulledScopes {
    pub(super) open: Vec<OpenScope>,
    /// Whether every folder that had to be visited was pulled. When one
    /// failed, the account's cursor must stay where it is, so the next sync
    /// is told about that folder again.
    pub(super) complete: bool,
}

/// Pull the shared folders that need it, and drop the ones the account has
/// stopped being a member of. Items a pull could not apply yet go into
/// `held`.
///
/// Which folders need it depends on the list the sync opened with:
///
/// - A list of everything, the first of each run. Every folder is pulled,
///   and a folder this device holds that the list does not have is one the
///   account lost.
/// - A list of what changed. The changed folders are pulled, and so are the
///   ones this device has something to send to: a pull goes before every
///   push. The server names the folders the account lost.
#[allow(clippy::too_many_arguments)]
#[maybe_async::maybe_async]
pub(super) async fn pull_scopes(
    db: &Db,
    account: &Account,
    cm: &CollectionManager,
    changes: &Changes,
    delta: &mut SyncDelta,
    self_username: Option<&str>,
    held: &mut Vec<Held>,
    seal: Option<&room_keys::Seal>,
    show: &dyn Fn(bool),
) -> AppResult<PulledScopes> {
    let mut pulled = PulledScopes {
        open: Vec::new(),
        complete: true,
    };
    let mut live: HashSet<String> = HashSet::new();
    let mut gone: Vec<String> = changes.removed.clone();

    for collection in &changes.shared {
        // Its rows would be the vault's. Mindstream's server makes no such
        // collection.
        if collection.uid() == spaces::VAULT {
            log::warn!("[sync] skipping a shared folder with the vault's id");
            continue;
        }
        if collection.is_deleted() {
            gone.push(collection.uid().to_string());
            continue;
        }
        live.insert(collection.uid().to_string());
        visit_scope(
            db,
            account,
            cm,
            collection.clone(),
            delta,
            self_username,
            held,
            &mut pulled,
            seal,
            show,
        )
        .await;
    }

    if changes.full {
        // The list ran to its end, or `account_changes` would have failed.
        // That matters: a folder is removed here for being absent from it.
        // A folder shared or accepted while this sync ran is absent too,
        // for having come after the list, so each one is asked for itself.
        for scope in crate::sharing::local_shared_scopes(db)? {
            if live.contains(&scope) {
                continue;
            }
            match open_space(cm, &scope).await {
                Ok(None) => continue,
                Ok(Some(_)) => {}
                // Not known either way. The folder stays, and the account's
                // cursor with it, so the next sync lists everything again.
                Err(e) => {
                    log::warn!("[sync] shared folder {scope} could not be confirmed gone: {e}");
                    pulled.complete = false;
                }
            }
            live.insert(scope);
        }
        reconcile_revoked_shares(db, &live)?;
        say_lost(db, show)?;
        return Ok(pulled);
    }

    // Folders the server did not name, with something to send.
    let changed: Vec<&str> = changes.shared.iter().map(Collection::uid).collect();
    for scope in scopes_to_fetch(&changed, &scopes_with_local_work(db)?) {
        if gone.contains(&scope) {
            continue;
        }
        match open_space(cm, &scope).await {
            Ok(Some(collection)) => {
                visit_scope(
                    db,
                    account,
                    cm,
                    collection,
                    delta,
                    self_username,
                    held,
                    &mut pulled,
                    seal,
                    show,
                )
                .await
            }
            // Gone without the list saying so. Left for the next full list
            // to remove, which does not act on one answer alone.
            Ok(None) => {
                // Deletes queued for a folder whose rows this device has
                // let go of already have nothing left to delete.
                if crate::sharing::forget_emptied_scope(db, &scope)? {
                    continue;
                }
                log::warn!("[sync] shared folder {scope} has work to send and is gone");
                pulled.complete = false;
            }
            Err(e) => {
                log::warn!("[sync] shared folder {scope} could not be fetched: {e}");
                pulled.complete = false;
            }
        }
    }

    purge_lost_shares(db, &gone)?;
    say_lost(db, show)?;
    Ok(pulled)
}

/// Say `false` if folders with unsent changes were lost. The tree waits for
/// the end of the sync, which names the copies, and the caller can note the
/// folders now: what comes next can take long, and the app may end in it.
fn say_lost(db: &Db, show: &dyn Fn(bool)) -> AppResult<()> {
    if db.with_conn(lost_folders_wait)? {
        show(false);
    }
    Ok(())
}

/// Pull one shared folder, and fail when that does not work. For a caller
/// about to delete the folder's collection, which deletes what was not
/// pulled. A folder that is gone already has nothing to pull.
#[maybe_async::maybe_async]
pub(crate) async fn pull_shared_folder(
    db: &Db,
    cm: &CollectionManager,
    scope: &str,
    self_username: Option<&str>,
) -> AppResult<()> {
    let Some(collection) = open_space(cm, scope).await? else {
        return Ok(());
    };
    if format::standing(collection.format()) == Standing::AppTooOld {
        return Err(AppError::InvalidArg(
            "a newer app upgraded this shared folder; update the app first".into(),
        ));
    }
    let mut delta = SyncDelta::default();
    let mut held = Vec::new();
    pull_one_scope(
        db,
        cm,
        collection,
        false,
        &mut delta,
        self_username,
        &mut held,
        None,
        &|_| {},
    )
    .await?;
    // An item that could not be applied is content not pulled. Its cursor
    // has not moved, so the next sync brings it again and settles it.
    if held.iter().any(Held::refuses_items) {
        return Err(AppError::InvalidArg(
            "the shared folder has changes that could not be applied yet; sync again".into(),
        ));
    }
    // What the caller takes along is the top folder's subtree.
    super::refile(db, &delta.unfiled)?;
    db.with_conn(super::claim::file_at_top)
}

#[allow(clippy::too_many_arguments)]
#[maybe_async::maybe_async]
async fn visit_scope(
    db: &Db,
    account: &Account,
    cm: &CollectionManager,
    collection: Collection,
    delta: &mut SyncDelta,
    self_username: Option<&str>,
    held: &mut Vec<Held>,
    pulled: &mut PulledScopes,
    seal: Option<&room_keys::Seal>,
    show: &dyn Fn(bool),
) {
    let uid = collection.uid().to_string();
    let standing = match format::settle(db, account, &collection, Some(&uid), self_username).await {
        Ok(standing) => standing,
        Err(e) => {
            log::warn!("[sync] shared folder {uid}: {e}");
            pulled.complete = false;
            return;
        }
    };
    let root = (standing != Standing::Current)
        .then(|| decode_manifest(&collection).ok())
        .flatten()
        .map(|manifest| manifest.root_folder_id);
    // Left alone until the app is updated. Its cursor stays where it is, so
    // the update pulls what came meanwhile.
    if standing == Standing::AppTooOld {
        delta
            .formats
            .extend(FormatHold::new(db, standing, root.as_deref()));
        return;
    }
    let waits = standing == Standing::WaitingForOwner;
    let pull = pull_one_scope(
        db,
        cm,
        collection,
        waits,
        delta,
        self_username,
        held,
        seal,
        show,
    );
    match pull.await {
        Ok(scope) => pulled.open.push(scope),
        Err(e) => {
            log::warn!("[sync] shared folder {uid} pull failed: {e}");
            pulled.complete = false;
        }
    }
    // After the pull, which brings the folder's name and owner on the first
    // sync of a share.
    if waits {
        delta
            .formats
            .extend(FormatHold::new(db, standing, root.as_deref()));
    }
}

#[allow(clippy::too_many_arguments)]
#[maybe_async::maybe_async]
async fn pull_one_scope(
    db: &Db,
    cm: &CollectionManager,
    collection: Collection,
    waits_for_owner: bool,
    delta: &mut SyncDelta,
    self_username: Option<&str>,
    held: &mut Vec<Held>,
    seal: Option<&room_keys::Seal>,
    show: &dyn Fn(bool),
) -> AppResult<OpenScope> {
    let manifest = decode_manifest(&collection)?;
    let im = cm
        .item_manager(&collection)
        .map_err(|e| AppError::InvalidArg(format!("item_manager(shared folder): {e}")))?;
    let open = OpenScope {
        access: collection.access_level(),
        root_folder_id: manifest.root_folder_id.clone(),
        collection,
        im,
        waits_for_owner,
    };
    let scope = open.scope();
    let owned = owned_by(open.collection.owner(), open.access, self_username);
    let shows = db.with_conn(|c| {
        spaces::add_shared(c, scope)?;
        shows_while_pulled(c, scope, open.collection.owner(), open.access, owned)
    })?;

    // In a folder that is read-only here, an unsent row is a bug or what is
    // left of one. Drop those edits, rewind the cursor, and let the pull
    // below put the server's content back.
    if !open.writable() {
        let repair = discard_read_only_scope_edits(db, scope)?;
        if repair.total() > 0 {
            log::warn!(
                "[sync] discarded {} local edit(s) from read-only shared folder {scope}; pulling it afresh",
                repair.total()
            );
        }
    }

    let space = SpacePull {
        scope: Some(scope),
        preserve_local_edits: open.writable(),
        root: Some(ShareTop {
            id: &manifest.root_folder_id,
            owned,
        }),
        seal,
        pulled: shows.then_some(show),
    };
    delta.pause_tree(show);
    held.extend(pull_space(db, &open.im, &space, delta).await?);

    // The pull brings the root folder like any other, with a name and a
    // place and nothing that says it is shared. That it is, by whom and
    // with what rights is the server's to say, so it is written onto the
    // space here.
    project_shared_root(
        db,
        scope,
        &manifest.root_folder_id,
        open.collection.owner(),
        open.access,
        self_username,
    )?;
    delta.show(db, show)?;
    Ok(open)
}

/// Whether the share `scope` can be shown while it is pulled. The first pull
/// of one somebody else shares says before its rows come whose it is, or it
/// would show as a folder of this account's own. One that is read-only now
/// says so before the pull too, which would write over an edit saved during
/// it. One this account shares is shown once it is all here: from then on the
/// clean-up of the trash may delete from it.
fn shows_while_pulled(
    conn: &Connection,
    scope: &str,
    owner: Option<&str>,
    access: CollectionAccessLevel,
    owned: bool,
) -> AppResult<bool> {
    let known = "SELECT role IS NOT NULL FROM spaces WHERE id = ?1";
    if owned {
        return Ok(conn.query_row(known, params![scope], |r| r.get(0))?);
    }
    conn.execute(
        "UPDATE spaces SET owner = ?2, role = ?3
          WHERE id = ?1 AND (role IS NULL OR ?3 = 'read_only')",
        params![
            scope,
            owner,
            share_access_level_to_db(ShareAccessLevel::from(access))
        ],
    )?;
    Ok(true)
}

/// Push the deletions queued for each shared folder this device may write
/// to. Runs for every folder before anything new is pushed to any, see
/// `sync::run`. A folder that fails is logged and the others go on.
#[maybe_async::maybe_async]
pub(super) async fn drain_scope_retiring(db: &Db, scopes: &[OpenScope], delta: &mut SyncDelta) {
    for open in scopes.iter().filter(|open| open.pushes()) {
        for kind in ["folder", "note", "asset"] {
            let scope = Some(open.scope());
            let absorbed = Some(&mut delta.notes_pulled_ids);
            let room = &mut delta.room;
            if let Err(e) =
                drain_retiring_absorbing(db, &open.im, kind, scope, absorbed, room).await
            {
                log::warn!(
                    "[sync] shared folder {}: deleting {kind}s failed: {e}",
                    open.scope()
                );
            }
        }
        too_large_held(db, open, delta);
    }
}

/// Tell the user an item of the shared folder was too large to go up.
fn too_large_held(db: &Db, open: &OpenScope, delta: &mut SyncDelta) {
    if let Some(reason) = delta
        .room
        .take_too_large()
        .as_ref()
        .and_then(AppError::limit)
    {
        let notice = LimitReached::in_folder(db, &open.root_folder_id, reason);
        delta.limit_reached(notice);
    }
}

/// The shared folders this sync may write to, for the moves that start in
/// them.
pub(super) fn add_sources<'a>(scopes: &'a [OpenScope], sources: &mut Sources<'a>) {
    for open in scopes.iter().filter(|open| open.pushes()) {
        sources.add(Some(open.scope()), &open.im);
    }
}

/// Push what changed locally in each shared folder this device may write
/// to. A folder that fails is logged and the others go on.
#[maybe_async::maybe_async]
pub(super) async fn push_scopes(
    db: &Db,
    cm: &CollectionManager,
    scopes: &[OpenScope],
    delta: &mut SyncDelta,
    seal: Option<&room_keys::Seal>,
    sources: &Sources<'_>,
) {
    for open in scopes {
        if let Err(e) = push_one_scope(db, cm, open, delta, seal, sources).await {
            log::warn!("[sync] shared folder {} push failed: {e}", open.scope());
            // The one failure the user can do something about, or ask the
            // folder's owner to.
            if let Some(reason) = e.limit() {
                delta.limit_reached(LimitReached::in_folder(db, &open.root_folder_id, reason));
            }
        }
        too_large_held(db, open, delta);
    }
}

#[maybe_async::maybe_async]
async fn push_one_scope(
    db: &Db,
    cm: &CollectionManager,
    open: &OpenScope,
    delta: &mut SyncDelta,
    seal: Option<&room_keys::Seal>,
    sources: &Sources<'_>,
) -> AppResult<()> {
    if !open.pushes() {
        return Ok(());
    }
    let scope = open.scope();
    // Folders first, so nobody pulls a note whose folder the server has not
    // been told about.
    // A kind that did not get through leaves the rest for the next sync.
    let folders_done = push_folders(db, &open.im, delta, Some(scope), sources).await?;
    if folders_done && push_notes(db, &open.im, delta, Some(scope), sources, seal).await? {
        push_assets(db, &open.im, delta, Some(scope)).await?;
    }

    // An invitation shows the collection's name, so it follows the root
    // folder's. Only an admin may change it.
    if folders_done && matches!(open.access, CollectionAccessLevel::Admin) {
        if let Some(name) = local_root_name(db, &open.root_folder_id)? {
            rename_space(cm, &open.collection, &name).await?;
        }
    }
    Ok(())
}

fn local_root_name(db: &Db, root_folder_id: &str) -> AppResult<Option<String>> {
    db.with_conn(|conn| {
        Ok(conn
            .query_row(
                "SELECT name FROM collections WHERE id = ?1",
                params![root_folder_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?)
    })
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct ReadOnlyScopeRepair {
    folders_discarded: usize,
    folders_reset: usize,
    /// Notes with unpushed changes that went to the vault as copies; the
    /// pull brings the shared note back.
    notes_kept: usize,
    notes_discarded: usize,
    notes_reset: usize,
    assets_discarded: usize,
    assets_reset: usize,
    deletes_discarded: usize,
}

impl ReadOnlyScopeRepair {
    fn total(self) -> usize {
        self.folders_discarded
            + self.folders_reset
            + self.notes_kept
            + self.notes_discarded
            + self.notes_reset
            + self.assets_discarded
            + self.assets_reset
            + self.deletes_discarded
    }
}

fn discard_read_only_scope_edits(db: &Db, scope: &str) -> AppResult<ReadOnlyScopeRepair> {
    db.with_conn_mut(|conn| {
        let tx = conn.transaction()?;

        // A member who could edit and now only reads keeps the notes that
        // never synced, as one who loses the folder does. Not when this
        // account knows nothing of the space: its rows are another account's,
        // all marked unsent when this one signed in, which drops what the
        // device knew of the server (`sync_items::forget_account`). A
        // sign-out keeps that.
        let pulled_before: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_items WHERE space_id = ?1)",
            params![scope],
            |r| r.get(0),
        )?;
        let kept = if pulled_before {
            keep_unpushed_notes(&tx, scope, None)?
        } else {
            Vec::new()
        };
        for (old, new) in &kept {
            record_replaced(&tx, old, new)?;
        }

        let deletes_discarded = tx.execute(
            "DELETE FROM sync_items WHERE space_id = ?1 AND state = 'retiring'",
            params![scope],
        )?;
        let assets_discarded = tx.execute(
            // An image added to a note that waits to leave waits with it.
            &format!(
                "DELETE FROM assets
             WHERE space_id = ?1 AND rev > pushed_rev AND {} IS NULL
               AND NOT EXISTS(SELECT 1 FROM notes n
                               WHERE n.id = assets.owning_note_id AND n.claim != 'home')",
                mindstream_storage_core::sync_items::asset_live_uid_sql("assets")
            ),
            params![scope],
        )?;
        let notes_discarded = tx.execute(
            &format!(
                "DELETE FROM notes
                  WHERE space_id = ?1 AND rev > pushed_rev AND NOT {} AND claim = 'home'",
                mindstream_storage_core::sync_items::has_live_sql("note", "notes.id")
            ),
            params![scope],
        )?;
        let folders_discarded = tx.execute(
            &format!(
                "DELETE FROM collections
                  WHERE space_id = ?1 AND rev > pushed_rev AND NOT {} AND claim = 'home'",
                mindstream_storage_core::sync_items::has_live_sql("folder", "collections.id")
            ),
            params![scope],
        )?;

        let reset: Vec<String> = tx
            .prepare(
                "SELECT id FROM notes
                  WHERE space_id = ?1 AND rev > pushed_rev AND claim = 'home'",
            )?
            .query_map(params![scope], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let notes_reset = note_schema::write_pulled(&tx, reset.iter().map(String::as_str), || {
            Ok(tx.execute(
                "UPDATE notes
                    SET pushed_rev = rev, yrs_state = NULL, tags_state = NULL,
                        plugin_data_state = NULL
                  WHERE space_id = ?1 AND rev > pushed_rev AND claim = 'home'",
                params![scope],
            )?)
        })?;
        let folders_reset = tx.execute(
            "UPDATE collections
                SET pushed_rev = rev
              WHERE space_id = ?1 AND rev > pushed_rev AND claim = 'home'",
            params![scope],
        )?;
        let assets_reset = tx.execute(
            "UPDATE assets
                SET pushed_rev = rev
              WHERE space_id = ?1 AND rev > pushed_rev
                AND NOT EXISTS(SELECT 1 FROM notes n
                                WHERE n.id = assets.owning_note_id AND n.claim != 'home')",
            params![scope],
        )?;

        let repair = ReadOnlyScopeRepair {
            folders_discarded,
            folders_reset,
            notes_kept: kept.len(),
            notes_discarded,
            notes_reset,
            assets_discarded,
            assets_reset,
            deletes_discarded,
        };
        // The pull starts over and puts the server's rows back, in the same
        // commit so that a sync cut off after it still does.
        if repair.total() > 0 {
            tx.execute(
                "UPDATE spaces SET stoken = NULL WHERE id = ?1",
                params![scope],
            )?;
            tx.execute(
                "UPDATE sync_items SET pushed_etag = NULL
                  WHERE space_id = ?1 AND pushed_etag IS NOT NULL",
                params![scope],
            )?;
        }
        tx.commit()?;
        Ok(repair)
    })
}

/// Whether a share is this account's own: the server names it the owner and
/// lists it as admin.
fn owned_by(
    owner: Option<&str>,
    access_level: CollectionAccessLevel,
    self_username: Option<&str>,
) -> bool {
    access_level == CollectionAccessLevel::Admin
        && owner
            .zip(self_username)
            .is_some_and(|(owner, me)| owner.eq_ignore_ascii_case(me))
}

/// Write what the server says about the share onto its space, and mark the
/// local root folder as its top, so the folder shows as shared. The
/// frontend files a folder under "shared with me" by its role and share.
///
/// The owner is the server's: the username of the account that created the
/// collection. The folder is this account's own when that is the signed-in
/// account and the server lists it as admin, which covers the owner's other
/// devices too. Nothing a member writes, the manifest included, decides it.
fn project_shared_root(
    db: &Db,
    scope: &str,
    root_folder_id: &str,
    owner: Option<&str>,
    access_level: CollectionAccessLevel,
    self_username: Option<&str>,
) -> AppResult<()> {
    let role_db = share_access_level_to_db(ShareAccessLevel::from(access_level));
    let by_me = owned_by(owner, access_level, self_username);
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE spaces SET owner = ?2, role = ?3, shared_by_me = ?4 WHERE id = ?1",
            params![scope, owner, role_db, by_me],
        )?;
        mark_top(conn, scope, root_folder_id)
    })
}

/// Mark the folder `root` as the top of the share `scope`, if it arrived
/// through the share. Also for a top folder the pull held back
/// (`settle_held`), which comes after the share's projection.
pub(super) fn mark_top(conn: &Connection, scope: &str, root: &str) -> AppResult<()> {
    conn.execute(
        "UPDATE collections SET anchor = 1 WHERE id = ?1 AND space_id = ?2",
        params![root, scope],
    )?;
    // Where the top folder sits outside the share is its owner's to say.
    // Any member may write the item, and a folder of another space named
    // there would hold the share, and go with it when deleted. Inside its
    // own share it would sit in a folder of its own subtree.
    conn.execute(
        &format!(
            "UPDATE collections SET parent_collection_id = NULL, {}
              WHERE id = ?1 AND space_id = ?2 AND anchor = 1
                AND EXISTS(SELECT 1 FROM collections p
                            WHERE p.id = collections.parent_collection_id
                              AND (p.space_id = ?2
                                   OR NOT (SELECT shared_by_me FROM spaces WHERE id = ?2)))",
            unchanged("collections")
        ),
        params![root, scope],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
