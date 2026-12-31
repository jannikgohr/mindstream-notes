//! Etebase sync — pull/push loop for everything the local store holds.
//!
//! The vault is one Etebase Collection, `mindstream.vault`. What kind of
//! thing an item is sits in its metadata:
//!
//!   * `ms-md-folder` — content is a msgpack-encoded `FolderPayload`. No
//!     body, just placement metadata.
//!   * `ms-md-note` — content is a msgpack-encoded `NotePayload`, which
//!     carries the yrs-encoded Doc state (the CRDT source of truth) plus
//!     parent/position/tags/trash.
//!   * `ms-md-asset` — an attachment, as an `AssetPayload`.
//!   * `ms-md-signature` — a saved signature.
//!   * `ms-md-favourite` — a note the account marked, as a `FavouritePayload`.
//!
//! On every sync we (1) find or create the collection, (2) pull by its one
//! stoken and apply remote items to SQLite in an order they can be applied
//! in, see [`pull`], then (3) push the rows that changed via
//! `ItemManager::transaction`, folders first.
//!
//! Conflict handling: the pull's apply is the only merge. A push that
//! finds a revision it has not seen, before its transaction or through the
//! transaction's `Error::Conflict`, applies it as a pull would and builds
//! the push again from the rows (see [`push`]). Except for folders and
//! moves, the rest of a batch goes up without the items a conflict names.

mod apply;
mod changes;
mod claim;
pub mod collab_room;
mod collections;
pub mod format;
mod later_kinds;
pub mod limits;
mod local_rows;
mod payloads;
mod pull;
mod push;
pub mod quarantine;
mod retention;
pub mod room_keys;
pub mod scopes;
pub mod tags_crdt;
mod tree_watch;
pub mod yrs_doc;

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use etebase::error::Error as EtebaseError;
use etebase::managers::{CollectionManager, ItemManager};
use etebase::utils::randombytes;
use etebase::{Account, Collection, CollectionAccessLevel, FetchOptions, Item, ItemMetadata};
use hkdf::Hkdf;
use mindstream_storage_core::spaces;
use mindstream_storage_core::sync_items::{
    self, has_live_sql, live_uid_sql, unchanged, EDITED, SYNCED,
};
use mindstream_storage_core::trash_retention;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use apply::*;
use changes::*;
pub use changes::{forget_account_cursor, sign_in};
pub(crate) use claim::record_replaced;
use claim::*;
pub use claim::{take_replaced, NoteReplaced};
pub use collections::{ensure_vault, VaultServer};
use limits::LimitReached;
pub use local_rows::anything_to_send;
use local_rows::*;
use payloads::*;
pub use pull::ItemKind;
use pull::*;
use push::*;
pub use tree_watch::TreeWatch;

use crate::db::Db;
use crate::error::{AppError, AppResult};

/// The one collection that holds an account's own folders, notes, assets,
/// signatures and favourites.
const COLLECTION_TYPE_VAULT: &str = "mindstream.vault";
const ITEM_TYPE_NOTE: &str = "ms-md-note";
const ITEM_TYPE_FOLDER: &str = "ms-md-folder";
const ITEM_TYPE_ASSET: &str = "ms-md-asset";
const ITEM_TYPE_SIGNATURE: &str = "ms-md-signature";
const ITEM_TYPE_FAVOURITE: &str = "ms-md-favourite";

// What kind of row a remote uid belongs to.
const KIND_NOTES: &str = "notes";
const KIND_FOLDERS: &str = "folders";
const KIND_ASSETS: &str = "assets";
const KIND_SIGNATURES: &str = "signatures";
const KIND_FAVOURITES: &str = "favourites";

// v2: a room's key comes from the note's key and uid alone. v1 also took
// eight bytes of an epoch, and a salt for a note in a shared folder.
const LIVE_COLLAB_KEY_INFO: &[u8] = b"mindstream-live-collab-key/v2";

/// Whether the server does not know the cursor a listing named: the user
/// switched accounts or servers, or the collection was made again there. The
/// client library gives the server's code for it only inside its message.
fn is_bad_stoken_error(err: &AppError) -> bool {
    matches!(
        err,
        AppError::Refused { reason: crate::server::REASON_SERVER_FAILED, message }
            if message.contains("'bad_stoken'")
    )
}

/// Signing in to the same account carries on where it was: the device keeps
/// what it knows of the server's items (`sync_items`), see
/// [`crate::session::reset_sync_cursors`]. Only another account signing in
/// drops it, see [`changes::sign_in`].
const SESSION_ENDED_MESSAGE: &str =
    "the server ended this device's session; sign in again to keep syncing";

/// Whether the server no longer takes this device's session: it was signed
/// out elsewhere, the password changed, the account was disabled, or the
/// server was set up again. Every later request fails the same way until the
/// user signs in.
pub fn is_auth_error(err: &AppError) -> bool {
    use etebase::refusal::{SESSION_ENDED, USER_DISABLED};
    matches!(
        err,
        AppError::ServerRefused { reason, .. } if reason == SESSION_ENDED || reason == USER_DISABLED
    )
}

/// Stringify a [`run`] failure for the IPC boundary, translating the
/// server's opaque 401 detail into something the user can act on.
pub fn describe_run_error(err: AppError) -> String {
    if is_auth_error(&err) {
        SESSION_ENDED_MESSAGE.to_string()
    } else {
        err.to_string()
    }
}

/// Why [`run`] stopped.
pub enum RunError {
    /// The request a sync opens with did not reach the server. Nothing was
    /// pulled or pushed. Carries the transport's words.
    Unreachable(String),
    Failed(AppError),
}

impl RunError {
    /// What the protocol check a sync opens with found, see
    /// [`crate::server::fetch_server_info`].
    pub fn from_server_check(err: AppError) -> Self {
        match err {
            AppError::Refused {
                reason: crate::server::REASON_UNREACHABLE,
                message,
            } => Self::Unreachable(message),
            other => Self::Failed(other),
        }
    }
}

impl From<AppError> for RunError {
    fn from(err: AppError) -> Self {
        Self::Failed(err)
    }
}

/// Result reported back to the UI after a sync attempt.
#[derive(Debug, Default, Clone, Serialize)]
pub struct SyncReport {
    pub folders_pulled: usize,
    pub folders_pushed: usize,
    pub notes_pulled: usize,
    pub notes_pushed: usize,
    pub assets_pulled: usize,
    pub assets_pushed: usize,
    pub signatures_pulled: usize,
    pub signatures_pushed: usize,
    pub favourites_pulled: usize,
    pub favourites_pushed: usize,
    pub conflicts_resolved: usize,
    /// Spaces the server took nothing new for because a limit was reached,
    /// see [`LimitReached`]. Their changes are still on the device, so a
    /// sync that reports any did not bring everything up to date, whatever
    /// the counts above say.
    pub held_back: usize,
    /// Items this sync pulled and could not read, see [`quarantine`].
    pub set_aside: usize,
}

/// Payload of the `sync-completed` Tauri event. JS listeners use this
/// to (a) refresh the file tree, (b) merge updated yrs_state into open
/// note Y.Docs, and (c) invalidate asset blob URLs in open editors so
/// the canvas / image element re-resolves freshly-pulled bytes without
/// the user having to close and reopen the note.
///
/// Emitted on every successful sync — including no-op syncs with empty
/// id vectors — so subscribers can clear any "syncing now" indicator
/// they show.
#[derive(Debug, Default, Clone, Serialize)]
pub struct SyncCompletedEvent {
    pub report: SyncReport,
    pub notes_pulled_ids: Vec<String>,
    pub assets_pulled_ids: Vec<String>,
    /// Whether anything the file tree shows changed. The report's counts
    /// miss some of it, such as a shared folder's discarded edits.
    pub tree_changed: bool,
    /// The spaces the server took nothing new for, see [`LimitReached`].
    /// Empty when everything went up, which is also what takes an earlier
    /// notice away.
    pub limits: Vec<LimitReached>,
    /// The spaces this sync left alone or did not push to for their format,
    /// see [`format`]. Empty takes an earlier notice away.
    pub formats: Vec<format::FormatHold>,
    /// Notes this sync replaced with a copy, because the note was moved
    /// where this device cannot follow and held unsent changes (`claim`).
    /// A tab open on the old id carries on in the copy.
    pub notes_replaced: Vec<NoteReplaced>,
}

/// Emitted when the pre-sync reachability probe fails — the active
/// vault's server didn't answer. The JS side turns this into a single
/// "can't reach your sync server" notification.
/// Payload of the `sync-unreachable` event: the server we couldn't reach
/// and the transport error detail (for logs / the notification body).
#[derive(Debug, Clone, Serialize)]
pub struct SyncUnreachableEvent {
    pub server_url: String,
    pub detail: String,
}

/// Payload of the `sync-incompatible` event: the server and why this app
/// will not sync with it, `server_protocol_too_old` or `_too_new`.
#[derive(Debug, Clone, Serialize)]
pub struct SyncIncompatibleEvent {
    pub server_url: String,
    pub reason: &'static str,
}

// ---------- Top-level orchestration ----------

/// Identifies what changed during a `run()` so the caller can emit a
/// `sync-completed` event that wakes open editors up to the freshness.
/// Empty vectors are common (nothing changed) and the event payload
/// callers MUST emit even on empty lists so subscribers can clear any
/// in-flight "syncing now" state.
#[derive(Debug, Default)]
pub struct SyncDelta {
    pub report: SyncReport,
    /// Note ids whose `yrs_state` was inserted or updated during pull.
    /// Open NoteEditor / FreeformNoteEditor instances merge the new
    /// state into their live Y.Doc via `Y.applyUpdate` (CRDT-safe).
    pub notes_pulled_ids: Vec<String>,
    /// Asset ids that were inserted or updated during pull. Open
    /// editors evict matching blob URLs from their AssetBridge cache
    /// and kick the corresponding image NodeView so it re-resolves.
    pub assets_pulled_ids: Vec<String>,
    /// Set by [`run_session`], see [`SyncCompletedEvent::tree_changed`].
    pub tree_changed: bool,
    /// The spaces whose push the server refused for a limit. Their rows
    /// stay unsent and go up with the first sync that has room.
    pub limits: Vec<LimitReached>,
    /// See [`SyncCompletedEvent::formats`].
    pub formats: Vec<format::FormatHold>,
    /// See [`SyncCompletedEvent::notes_replaced`].
    pub notes_replaced: Vec<NoteReplaced>,
    /// The key of each note this sync pulled or pushed, to be sealed and
    /// kept once it is over. See [`room_keys`].
    pub room_keys: room_keys::Learned,
    /// Pulled rows whose folder was not in their space when they came, see
    /// [`refile`].
    pub(crate) unfiled: Vec<Unfiled>,
    /// How many of `unfiled` [`SyncDelta::show`] has looked at.
    unfiled_seen: usize,
    /// The tree changed since it was last shown.
    to_show: bool,
    /// The last thing said was `true`, and a load may still be to come.
    shown: bool,
    /// Rows are out of their place until every space is pulled, so the tree
    /// is shown as it was until the sync ends.
    hold_tree: bool,
    /// Notes the push left for the next pull (`push::Unseen::waiting`).
    /// Their attachments wait with them.
    waiting_notes: HashSet<String>,
    /// Table and id of the folders and notes that were here when a pulled
    /// delete named them, see [`pull::count_deleted`].
    deleted: HashSet<(&'static str, String)>,
    /// What this sync learned of how large a request may be.
    room: Room,
}

impl SyncDelta {
    /// Say `true` if the tree changed and every row in it is where it ends
    /// up.
    fn show(&mut self, db: &Db, pulled: &dyn Fn(bool)) -> AppResult<()> {
        let unfiled = &self.unfiled[self.unfiled_seen..];
        if !self.hold_tree && !unfiled.is_empty() && db.with_conn(|c| may_be_filed(c, unfiled))? {
            self.hold_tree(Some(pulled));
        }
        self.unfiled_seen = self.unfiled.len();
        if std::mem::take(&mut self.to_show) && !self.hold_tree {
            pulled(true);
            self.shown = true;
        }
        Ok(())
    }

    /// Say `false` until the next [`SyncDelta::show`], which says what was
    /// here before as well. The folders that come next have no parent at
    /// first.
    fn pause_tree(&mut self, pulled: &dyn Fn(bool)) {
        if std::mem::take(&mut self.shown) && !self.hold_tree {
            pulled(false);
            self.to_show = true;
        }
    }

    /// Say `false` once: a load that was still to come would show rows out of
    /// their place.
    fn hold_tree(&mut self, pulled: Option<&dyn Fn(bool)>) {
        if !std::mem::replace(&mut self.hold_tree, true) {
            pulled.inspect(|pulled| pulled(false));
        }
    }

    /// Tell the user a limit held back some of a space's push, once per
    /// space.
    fn limit_reached(&mut self, notice: LimitReached) {
        if !self.limits.iter().any(|l| l.folder_id == notice.folder_id) {
            self.limits.push(notice);
        }
    }

    /// What follows a sync that went through: the notes' keys it saw are
    /// kept for opening their rooms, and what the window has to reload is
    /// worked out. Not keeping the keys costs requests later and nothing
    /// else, so a failure there is only logged.
    pub fn settle(
        &mut self,
        db: &Db,
        seal: Option<&room_keys::Seal>,
        tree: &TreeWatch,
    ) -> AppResult<()> {
        let learned = std::mem::take(&mut self.room_keys);
        if let Err(err) = room_keys::keep(db, seal, learned) {
            log::warn!("[sync] could not keep the room keys of this sync: {err}");
        }
        self.tree_changed = tree.moved(db);
        self.notes_replaced = db.with_conn(take_replaced)?;
        Ok(())
    }

    /// The `sync-completed` event for this sync.
    pub fn completed_event(&self) -> SyncCompletedEvent {
        SyncCompletedEvent {
            report: self.report.clone(),
            notes_pulled_ids: self.notes_pulled_ids.clone(),
            assets_pulled_ids: self.assets_pulled_ids.clone(),
            tree_changed: self.tree_changed,
            limits: self.limits.clone(),
            formats: self.formats.clone(),
            notes_replaced: self.notes_replaced.clone(),
        }
    }
}

/// The vault's collection, when this sync visits the vault: the server
/// changed it, this device has something to send to it, or the device has
/// not settled on a vault collection yet. `None` when it is left alone.
#[maybe_async::maybe_async]
async fn open_vault(
    db: &Db,
    cm: &CollectionManager,
    changes: &Changes,
) -> AppResult<Option<Collection>> {
    let settled = db.with_conn(spaces::vault_collection)?.is_some();
    let changed = !changes.vault.is_empty();
    if !visits_vault(changes.full, settled, changed, vault_has_local_work(db)?) {
        return Ok(None);
    }
    ensure_vault(db, cm, &changes.vault).await.map(Some)
}

/// Pull and push everything. The caller has checked the server's protocol
/// level first, see [`RunError::from_server_check`].
///
/// `pulled` hears `true` when folders and notes are here while the rest still
/// comes, many times in a long pull, and `false` when the tree is not to be
/// loaded before the next `true` or the end.
#[maybe_async::maybe_async]
pub async fn run(
    db: &Db,
    account: &Account,
    self_username: Option<&str>,
    seal: Option<&room_keys::Seal>,
    pulled: &dyn Fn(bool),
) -> Result<SyncDelta, RunError> {
    let started_at = mindstream_storage_core::time::now_ms();
    let mut delta = SyncDelta::default();
    let cm = account
        .collection_manager()
        .map_err(|e| AppError::InvalidArg(format!("collection_manager: {e}")))?;

    db.with_conn(later_kinds::known_now)?;
    // One request says which spaces changed since the last sync. A space
    // that did not, and that this device has nothing to send to, is not
    // visited. When that is every space, the sync ends here.
    let changes = account_changes(db, &cm).await?;

    let mut vault_writable = false;
    let mut retention = retention::Visit::default();
    let vault_im = match open_vault(db, &cm, &changes).await? {
        Some(vault_col) => {
            let standing = format::settle(db, account, &vault_col, None, self_username).await?;
            delta
                .formats
                .extend(format::FormatHold::new(db, standing, None));
            vault_writable = standing == format::Standing::Current;
            if standing == format::Standing::AppTooOld {
                retention = retention::unread(db)?;
                None
            } else {
                let im = cm
                    .item_manager(&vault_col)
                    .map_err(|e| AppError::InvalidArg(format!("item_manager(vault): {e}")))?;
                retention = retention::read(db, vault_col)?;
                Some(im)
            }
        }
        None => None,
    };
    let vault_push = vault_im.as_ref().filter(|_| vault_writable);

    // --- Pull phase ---
    // Every space that is visited is pulled before anything is pushed, the
    // ones with only something to send included. A row another device moved
    // is a delete in one space and a new item in another, and what this
    // device holds of it waits for the second (`claim`). Pushed any
    // earlier, it would go back up where it was.
    //
    // One stream for every kind. `pull_space` sees to it that a folder is
    // applied before the notes in it and a note before its assets.
    let vault = SpacePull {
        scope: None,
        preserve_local_edits: true,
        root: None,
        seal,
        pulled: Some(pulled),
    };
    let mut held: Vec<Held> = Vec::new();
    if let Some(vault_im) = &vault_im {
        held.extend(pull_space(db, vault_im, &vault, &mut delta).await?);
    }

    // The shared folders are kept apart from the vault's sync: a failure
    // there (a manifest that does not decode, a folder that cannot be
    // fetched) is logged and must never stop the user's own notes from
    // syncing.
    let scopes = scopes::pull_scopes(
        db,
        account,
        &cm,
        &changes,
        &mut delta,
        self_username,
        &mut held,
        seal,
        pulled,
    );
    let shared = match scopes.await {
        Ok(shared) => shared,
        Err(e) => {
            log::error!("[sync] shared folders not synced (vault sync unaffected): {e}");
            scopes::PulledScopes {
                open: Vec::new(),
                complete: false,
            }
        }
    };

    // Items whose row was still at home in another space when they came.
    // Every space has been pulled now, so the delete that says where a row
    // went has been seen, if it was there to see.
    let paused = delta.formats.iter().any(format::FormatHold::app_too_old);
    settle_held(db, held, shared.complete && !paused, &mut delta).await?;
    quarantine::arrive_where_awaited(db)?;
    db.with_conn_mut(follow_parent_space)?;
    db.with_conn_mut(|c| finish_waiting(c, shared.complete))?;
    db.with_conn(mindstream_storage_core::assets::adopt_ownerless)?;
    pull::count_deleted(db, &mut delta)?;
    if !holds_remain(db)? {
        db.with_conn(|c| forget_moves_seen(c, shared.complete))?;
    }
    db.with_conn(mindstream_storage_core::favourites::drop_deleted)?;
    // A shared space's members choose what its deletes say, so its record of
    // deleted notes is kept short.
    db.with_conn(mindstream_storage_core::deleted_notes::trim)?;

    // --- Push phase ---
    // Deletes for good first, in every space, and only then what is new.
    // A row that moves from one space to another goes up in one request
    // with the delete of the item it left (`push::send`).
    let mut sources = Sources::default();
    // A space paused for its format was not pulled either.
    sources.pulled_all = shared.complete && delta.formats.is_empty();
    sources.started_at = started_at;
    if let Some(vault_im) = vault_push {
        sources.add(None, vault_im);
        // A favourite marked again after an unmark names its next item only
        // once the old one is deleted.
        for kind in ["folder", "note", "asset", "favourite"] {
            let absorbed = Some(&mut delta.notes_pulled_ids);
            drain_retiring_absorbing(db, vault_im, kind, None, absorbed, &mut delta.room).await?;
        }
    }
    let vault_too_large = delta.room.take_too_large();
    scopes::add_sources(&shared.open, &mut sources);
    scopes::drain_scope_retiring(db, &shared.open, &mut delta).await;
    scopes::push_scopes(db, &cm, &shared.open, &mut delta, seal, &sources).await;

    if vault_writable {
        retention = retention.write(db, &cm).await?;
    }
    if let Some(vault_im) = vault_push {
        let pushed = push_vault(db, vault_im, &mut delta, &sources, seal).await;
        // An item too large to go up waits, and the rest went up.
        let held = match pushed {
            Ok(()) => vault_too_large.or(delta.room.take_too_large()),
            Err(err) => Some(err),
        };
        if let Some(err) = held {
            // A full vault is not a sync that failed. Everything was
            // pulled, the shared folders were pushed, and what could not go
            // up waits where it is. The user is told which limit it was.
            let Some(reason) = err.limit() else {
                return Err(err.into());
            };
            log::warn!("[sync] a limit held back some of the vault's push: {err}");
            delta.limit_reached(LimitReached::in_vault(reason));
        }
    }

    // A share whose pull failed, or that waits for a newer app, may hold a
    // trashed folder with a part of its notes, see `pull::write`. What was
    // taken away then stays away.
    let whole = (shared.complete && !paused) || db.with_conn(trash_retention::get)?.read;
    retention.confirm(db, account.server_date().as_deref(), whole)?;

    // The account's cursor moves last, and only when everything the list
    // named was applied. A folder that failed, or a space still waiting for
    // a row to be let go, has not moved its own cursor. Keeping this one
    // back makes the next sync hear of the same spaces again.
    //
    // What this sync pushed is past the cursor, so the next sync is told
    // those spaces changed and pulls its own changes back once.
    //
    // A space held back for its format keeps it back too, so every sync
    // visits that space again and says so until the hold ends. So does a
    // vault whose record was not read: an unchanged one would count as read.
    let read = !matches!(retention, retention::Visit::Unread);
    if shared.complete && !holds_remain(db)? && delta.formats.is_empty() && read {
        save_account_cursor(db, changes.stoken.as_deref())?;
    }

    delta.report.held_back = delta.limits.len();

    Ok(delta)
}

/// Push what changed locally in the vault.
#[maybe_async::maybe_async]
async fn push_vault(
    db: &Db,
    im: &ItemManager,
    delta: &mut SyncDelta,
    sources: &Sources<'_>,
    seal: Option<&room_keys::Seal>,
) -> AppResult<()> {
    // Folders first, so that no device ever pulls a note whose folder the
    // server has not been told about.
    // A kind that did not get through leaves the rest for the next sync.
    if push_folders(db, im, delta, None, sources).await?
        && push_notes(db, im, delta, None, sources, seal).await?
        && push_assets(db, im, delta, None).await?
        && push_signatures(db, im, delta).await?
    {
        push_favourites(db, im, delta).await?;
    }
    Ok(())
}

fn now_unix_ms() -> i64 {
    Utc::now().timestamp_millis()
}

#[cfg(test)]
pub(crate) use tests::leaving;
#[cfg(test)]
mod tests;
