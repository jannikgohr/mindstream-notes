//! Pull half of the sync loop: fetch a space's remote items and apply them.
//!
//! A space is one collection that holds every kind of item: folders, notes,
//! assets and, in the vault, signatures. The server hands items back in the
//! order they last changed, which is not an order they can be applied in. A
//! note needs its folder first and an asset needs its note, and a folder
//! renamed last week arrives after the notes it has held for a year.
//!
//! So nothing is applied in the order it arrives. What changed is listed
//! without content first, which is cheap, and the content is then fetched
//! kind by kind in batches. Memory stays at one batch, each item is
//! downloaded once, and by the time a note is applied every folder of the
//! space already has been.
//!
//! The cursor does not move past a push, so the next pull lists what the
//! device pushed again: after a first upload, all of it. A revision this
//! device pushed itself is not fetched again, see [`own_push`].
//!
//! The server holds what one answer carries to a size. Past it, items come
//! back as the uids of their chunks. Those are asked for again, and an item
//! too large for any answer is fetched chunk by chunk.
//!
//! Deciding what a pulled item means for the local row is [`super::apply`]'s
//! job. Deciding whether it may touch that row at all is [`super::claim`]'s.
//! An item that may not is kept until every space has been pulled and tried
//! once more, see [`settle_held`].

use super::*;

use std::collections::VecDeque;

use etebase::PrefetchOption;
use mindstream_storage_core::asset_links::AssetLinks;

use super::quarantine::{self, Body};
use crate::error::from_server;
use mindstream_storage_core::sync_items::kind_of;
use mindstream_storage_core::trash_retention;

/// How many items a listing without content asks for at a time. The server
/// caps what it will send.
const HEADER_PAGE: usize = 500;

/// The row that went up as the live item `uid` is its revision as it
/// stands, with nothing merged in that it has not taken. Until a pull has
/// listed that revision, it is not fetched. A pulled revision always is:
/// the pull writes it again on purpose, to repair a row it wrote before what
/// the row depends on had arrived.
pub(super) fn own_push(conn: &Connection, scope: Option<&str>, uid: &str) -> AppResult<()> {
    conn.prepare_cached(
        "UPDATE sync_items SET pushed_etag = etag
          WHERE space_id = ?1 AND uid = ?2 AND state = 'live'",
    )?
    .execute(params![spaces::id(scope), uid])?;
    Ok(())
}

/// One space as a pull sees it: the vault, or one shared folder.
pub(super) struct SpacePull<'a> {
    /// `None` for the vault, the share scope's id for a shared folder.
    pub(super) scope: Option<&'a str>,
    /// False for a share this account can only read. Its local rows give way
    /// to the remote ones, whatever state they are in.
    pub(super) preserve_local_edits: bool,
    /// The share's top folder, the one row of it whose folder may be in
    /// another space. `None` for the vault.
    pub(super) root: Option<ShareTop<'a>>,
    /// Opens the room keys kept here. Without it, every note is fetched.
    pub(super) seal: Option<&'a room_keys::Seal>,
    /// Told of what has arrived, see [`SyncDelta::show`]. `None` for a space
    /// that is shown once it is all here.
    pub(super) pulled: Option<&'a dyn Fn(bool)>,
}

/// What an item is, read from the type in its metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Folder,
    Note,
    Asset,
    Signature,
    Favourite,
}

impl ItemKind {
    /// The order items can be applied in: a note's folder before the note,
    /// an asset's note before the asset. Signatures and favourites depend
    /// on nothing.
    pub(super) const IN_ORDER: [ItemKind; 5] = [
        ItemKind::Folder,
        ItemKind::Note,
        ItemKind::Asset,
        ItemKind::Signature,
        ItemKind::Favourite,
    ];

    pub fn from_item_type(item_type: Option<&str>) -> Option<Self> {
        #[cfg(test)]
        if item_type.is_some_and(tests::unknown_to_this_build) {
            return None;
        }
        match item_type? {
            ITEM_TYPE_FOLDER => Some(ItemKind::Folder),
            ITEM_TYPE_NOTE => Some(ItemKind::Note),
            ITEM_TYPE_ASSET => Some(ItemKind::Asset),
            ITEM_TYPE_SIGNATURE => Some(ItemKind::Signature),
            ITEM_TYPE_FAVOURITE => Some(ItemKind::Favourite),
            _ => None,
        }
    }

    /// The name the rest of the sync knows this kind by when a local row is
    /// looked up by its remote uid.
    pub fn kind(self) -> &'static str {
        match self {
            ItemKind::Folder => KIND_FOLDERS,
            ItemKind::Note => KIND_NOTES,
            ItemKind::Asset => KIND_ASSETS,
            ItemKind::Signature => KIND_SIGNATURES,
            ItemKind::Favourite => KIND_FAVOURITES,
        }
    }

    /// How many items to ask for at first in one request when fetching
    /// content. The kinds that can be large go a few at a time. A pull asks
    /// for more once it has seen how large they are, see [`FetchRoom`].
    pub(super) fn batch(self) -> usize {
        match self {
            ItemKind::Folder => 200,
            ItemKind::Note => 50,
            ItemKind::Asset => 5,
            ItemKind::Signature => 20,
            ItemKind::Favourite => 200,
        }
    }
}

/// How many items, and how much content, a pull writes in one commit at most.
/// The commit itself cannot be cut short for an edit that waits, and the more
/// it holds the longer it takes.
const COMMIT_ITEMS: usize = 20;
const COMMIT_BYTES: usize = 4 * 1024 * 1024;

/// How many items of a kind the next request of a pull asks for.
///
/// A request has 30 seconds for its whole answer, so what is large goes a
/// few at a time and what is small many. Nothing but the content itself says
/// how large it is, so this follows what came last.
pub(super) struct FetchRoom {
    pub(super) most: usize,
    least: usize,
    ceiling: usize,
    /// What came since `most` was last worked out, and what it held.
    came: usize,
    bytes: usize,
}

impl FetchRoom {
    /// What an answer should bring at most.
    const BYTES: usize = 4 * 1024 * 1024;
    const MOST: usize = 500;

    pub(super) fn new(kind: ItemKind) -> Self {
        let least = kind.batch();
        FetchRoom {
            most: least,
            least,
            // The browser's worker answers nothing else while it writes what
            // one request brought.
            ceiling: if cfg!(target_arch = "wasm32") {
                least
            } else {
                Self::MOST
            },
            came: 0,
            bytes: 0,
        }
    }

    /// Items came with their content.
    pub(super) fn came(&mut self, items: usize) {
        self.came += items;
    }

    /// Content of `bytes` was written.
    pub(super) fn wrote(&mut self, bytes: usize) {
        self.bytes += bytes;
    }

    /// All that came is written: work out `most` from it.
    pub(super) fn settle(&mut self) {
        let (came, bytes) = (
            std::mem::take(&mut self.came),
            std::mem::take(&mut self.bytes),
        );
        if came > 0 {
            let fit = came * Self::BYTES / bytes.max(1);
            self.most = fit.min(came * 4).max(self.least).min(self.ceiling);
        }
    }

    /// How many to ask for after a request for `asked` items failed, when
    /// asking for fewer may get through. No later request asks for more.
    pub(super) fn after(&mut self, error: &EtebaseError, asked: usize) -> Option<usize> {
        let fewer = match error {
            EtebaseError::Refused { code, .. } if code == etebase::refusal::TOO_MUCH_AT_ONCE => {
                asked / 2
            }
            EtebaseError::Connection(_) if asked > self.least => self.least,
            _ => 0,
        };
        (fewer > 0).then(|| {
            self.ceiling = fewer;
            self.most = fewer;
            fewer
        })
    }
}

/// A space whose pull brought items it could not apply yet, because the
/// rows they name were at home in another space, or rows whose folder is
/// not in the space yet ([`Unfiled`]). Its cursor is not saved until
/// [`settle_held`] has dealt with them.
pub(super) struct Held {
    scope: Option<String>,
    preserve_local_edits: bool,
    root: Option<(String, bool)>,
    /// The cursor the pull reached.
    stoken: Option<String>,
    items: Vec<(ItemKind, Item)>,
}

impl Held {
    /// Whether items wait, and not only rows for their folder.
    pub(super) fn refuses_items(&self) -> bool {
        !self.items.is_empty()
    }
}

/// How many syncs in a row a space's cursor may wait for an item that
/// cannot be applied. A row that is moving between spaces is settled by the
/// next sync at the latest: the delete that says where it went has come by
/// then. An item that is still refused after this many is not one of those.
/// Somebody put it there to take over a row that is not theirs, and it is
/// dropped. A sync that could not pull every space (`pulled_all`) does not
/// raise the count above one: the delete may be in the one it missed.
pub(super) const MAX_HOLDS: u32 = 3;

/// Whether a space that still holds refused items waits another sync, given
/// how many it has waited already. `Some(n)` is the count to remember.
pub(super) fn hold_again(held_before: u32) -> Option<u32> {
    (held_before + 1 < MAX_HOLDS).then_some(held_before + 1)
}

/// How many syncs the cursor of the space `scope` has waited.
fn load_holds(db: &Db, scope: Option<&str>) -> AppResult<u32> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT holds FROM spaces WHERE id = ?1",
            params![spaces::id(scope)],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
    })
}

fn save_holds(db: &Db, scope: Option<&str>, holds: u32) -> AppResult<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET holds = ?2 WHERE id = ?1",
            params![spaces::id(scope), holds],
        )?;
        Ok(())
    })
}

/// Try the items that were refused once more, now that every space has been
/// pulled, and move each space's cursor on when nothing of it is left over.
/// Before a cursor moves, the rows that waited for one of those items as
/// their folder go into it ([`refile`]): a sync cut off between the two
/// would leave them at the top for good.
///
/// What is still refused holds the cursor where it was, so the next sync
/// pulls the same items again and tries again. That covers a device that
/// pulled the space a row moved into before the move, and the space it
/// moved out of after. It is bounded by [`MAX_HOLDS`].
#[maybe_async::maybe_async]
pub(super) async fn settle_held(
    db: &Db,
    held: Vec<Held>,
    pulled_all: bool,
    delta: &mut SyncDelta,
) -> AppResult<()> {
    let mut settled = Vec::new();
    for space in held {
        let pull = SpacePull {
            scope: space.scope.as_deref(),
            preserve_local_edits: space.preserve_local_edits,
            root: space
                .root
                .as_ref()
                .map(|(id, owned)| ShareTop { id, owned: *owned }),
            seal: None,
            pulled: None,
        };
        let mut applier = Applier::new(db, &pull, delta);
        for kind in ItemKind::IN_ORDER {
            let of_kind = space.items.iter().filter(|(of, _)| *of == kind);
            let items: Vec<Item> = of_kind.map(|(_, item)| item.clone()).collect();
            applier.apply(kind, &items).await?;
            applier.after(kind)?;
        }
        if let (Some(scope), Some(root)) = (pull.scope, pull.root) {
            db.with_conn(|c| super::scopes::mark_top(c, scope, root.id))?;
        }
        let refused = std::mem::take(&mut applier.refused);
        // The next sync pulls this space from the start, see `pull_space`.
        // A hold keeps the account's cursor back so that it visits it.
        if applier.reads_again {
            save_holds(db, pull.scope, 1)?;
            continue;
        }

        if !refused.is_empty() {
            let uids: Vec<&str> = refused.iter().map(|(_, item)| item.uid()).collect();
            let held_before = load_holds(db, pull.scope)?;
            let again = if pulled_all {
                hold_again(held_before)
            } else {
                Some(held_before.max(1))
            };
            match again {
                Some(count) => {
                    log::warn!(
                        "[sync] {}: {} item(s) name rows that live in another space ({}); trying again next sync",
                        spaces::id(pull.scope),
                        uids.len(),
                        uids.join(", ")
                    );
                    save_holds(db, pull.scope, count)?;
                    continue;
                }
                None => log::error!(
                    "[sync] {}: dropping {} item(s) that name rows of another space ({})",
                    spaces::id(pull.scope),
                    uids.len(),
                    uids.join(", ")
                ),
            }
        }
        settled.push((space.scope, space.stoken));
    }
    refile(db, &delta.unfiled)?;
    for (scope, stoken) in settled {
        save_cursor(db, scope.as_deref(), stoken.as_deref())?;
        save_holds(db, scope.as_deref(), 0)?;
    }
    Ok(())
}

/// Count the pulled deletes, once every space has been pulled: each folder
/// and note that was here and is not any more. A row that moved is here again
/// and counts as the item it moved to, one this device deleted itself was
/// gone before, and one an edit kept did not go.
pub(super) fn count_deleted(db: &Db, delta: &mut SyncDelta) -> AppResult<()> {
    let deleted = std::mem::take(&mut delta.deleted);
    let report = &mut delta.report;
    db.with_conn(|c| {
        for (table, id) in deleted {
            let count = if table == "collections" {
                &mut report.folders_pulled
            } else {
                &mut report.notes_pulled
            };
            let here: bool = c.query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ?1)"),
                params![id],
                |r| r.get(0),
            )?;
            *count += usize::from(!here);
        }
        Ok(())
    })
}

/// Pull everything that changed in a space since the last pull. Returns the
/// space when some of what came could not be applied or filed yet, for
/// [`settle_held`]. Its cursor is not saved in that case.
#[maybe_async::maybe_async]
pub(super) async fn pull_space(
    db: &Db,
    im: &ItemManager,
    space: &SpacePull<'_>,
    delta: &mut SyncDelta,
) -> AppResult<Option<Held>> {
    // Outer retry handles `bad_stoken`: if the server rejects our cached
    // cursor (because the user logged into a different account, or the
    // collection was rebuilt server-side), clear it and replay the whole
    // pull from scratch. One retry is enough: if it still fails after we've
    // reset to None, the server is unhappy about something else and we
    // bubble it up.
    let mut already_retried = false;
    loop {
        match pull_space_once(db, im, space, delta).await {
            Ok(Pass::Done(held)) => return Ok(held),
            // An item that did not read before does now. What came while
            // it did not and depends on it, attachments of a note or
            // folders and notes in a folder, was passed over then and has
            // not changed since. The same goes for what a delete queued here
            // covered, once that is dropped (`restored`). A pull from the
            // start brings it.
            Ok(Pass::FromStart) => {
                log::info!(
                    "[sync] {}: items passed over before count now, pulling the space from the start",
                    spaces::id(space.scope)
                );
            }
            Err(err) if !already_retried && is_bad_stoken_error(&err) => {
                log::warn!(
                    "[sync] bad_stoken on {} pull, resetting the cursor and retrying ({err})",
                    spaces::id(space.scope)
                );
                save_cursor(db, space.scope, None)?;
                already_retried = true;
            }
            Err(err) => return Err(err),
        }
    }
}

/// How one pass over a space ended.
enum Pass {
    Done(Option<Held>),
    /// Pull the space again from the start, see [`pull_space`].
    FromStart,
}

#[maybe_async::maybe_async]
async fn pull_space_once(
    db: &Db,
    im: &ItemManager,
    space: &SpacePull<'_>,
    delta: &mut SyncDelta,
) -> AppResult<Pass> {
    read_again(db, space.scope)?;
    let stoken = load_cursor(db, space.scope)?;
    #[cfg(test)]
    super::tests::pulling(spaces::id(space.scope))?;
    let unfiled_before = delta.unfiled.len();
    let mut applier = Applier::new(db, space, delta);

    // Nothing pulled yet: what an earlier pull set aside is found again if
    // it is still there.
    if stoken.is_none() {
        db.with_conn(|c| {
            quarantine::clear_space(c, space.scope)?;
            later_kinds::forget(c, space.scope)
        })?;
    }
    let new_stoken = applier.pull_in_batches(im, stoken.as_deref()).await?;

    if (applier.reads_again && stoken.is_some()) || was_read(db, space.scope)? {
        return Ok(Pass::FromStart);
    }
    let refused = std::mem::take(&mut applier.refused);
    if !refused.is_empty() || applier.delta.unfiled.len() > unfiled_before {
        return Ok(Pass::Done(Some(Held {
            scope: space.scope.map(str::to_string),
            preserve_local_edits: space.preserve_local_edits,
            root: space.root.map(|top| (top.id.to_string(), top.owned)),
            stoken: new_stoken,
            items: refused,
        })));
    }
    if new_stoken != stoken {
        save_cursor(db, space.scope, new_stoken.as_deref())?;
    }
    // Nothing waits here any more, whatever an earlier sync counted. A
    // count left behind would hold the account's cursor back for good.
    save_holds(db, space.scope, 0)?;
    Ok(Pass::Done(None))
}

/// How an item came back in an answer that was asked for content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Arrived {
    /// With its content.
    Whole,
    /// First in the answer and still without content, so no answer has room
    /// for it. Its chunks are fetched one at a time.
    TooLarge,
    /// Without content, behind others that used the room up. Asked for
    /// again it is nearer the front.
    Later,
}

impl Arrived {
    /// `place` counts from the front of the answer. The server gives content
    /// to as many items as fit, from the first, so every round of asking
    /// settles the first item at least and the asking ends.
    pub(super) fn at(place: usize, held_back: bool) -> Self {
        match (held_back, place) {
            (false, _) => Arrived::Whole,
            (true, 0) => Arrived::TooLarge,
            (true, _) => Arrived::Later,
        }
    }
}

/// What to ask for instead when the server refused to send `wanted` in one
/// answer: the same in two turns, the one to ask for next last. The server
/// answers one item whatever it weighs, so this always gets there. `None`
/// for any other error, or when one item was refused and there is no less
/// to ask for.
pub(super) fn in_two_turns(error: &EtebaseError, wanted: &[String]) -> Option<[Vec<String>; 2]> {
    let too_much = matches!(
        error,
        EtebaseError::Refused { code, .. } if code == etebase::refusal::TOO_MUCH_AT_ONCE
    );
    (too_much && wanted.len() > 1).then(|| {
        let (first, rest) = wanted.split_at(wanted.len() / 2);
        [rest.to_vec(), first.to_vec()]
    })
}

/// Whether the server sent an item as the uids of its chunks, having no
/// room for the content. A deleted item has none to send.
pub(super) fn held_back(item: &Item) -> bool {
    !item.is_deleted() && item.is_missing_content()
}

/// The item with its content, fetched chunk by chunk.
#[maybe_async::maybe_async]
pub(super) async fn whole(im: &ItemManager, item: &Item) -> AppResult<Item> {
    let mut whole = item.clone();
    im.download_content(&mut whole)
        .await
        .map_err(|e| from_server(format_args!("download item {}", item.uid()), e))?;
    Ok(whole)
}

/// An item as a listing without content names it.
enum Listed {
    /// Its content is fetched, unless this device has the revision.
    Changed(String, String),
    /// A delete needs no content.
    Deleted(Item),
}

/// Applies pulled items to the local store and keeps count.
struct Applier<'a> {
    db: &'a Db,
    space: &'a SpacePull<'a>,
    delta: &'a mut SyncDelta,
    /// Folders applied so far, for re-linking the ones whose parent had not
    /// arrived when they did.
    folders: Vec<FolderPayload>,
    /// Items that name a row whose home is another space.
    refused: Vec<(ItemKind, Item)>,
    /// An item set aside before reads now.
    reads_again: bool,
    links: AssetLinks,
}

/// A pulled item read, with what its write needs that is worked out off the
/// lock.
struct Ready<'i> {
    item: &'i Item,
    kind: ItemKind,
    read: Result<(ItemMeta, Body), quarantine::Unreadable>,
    /// Of a note, see [`history_before`].
    history: Option<crate::history::BeforePull>,
    /// Of an attachment.
    content_hash: String,
}

impl Ready<'_> {
    fn look_up_history(&mut self, db: &Db) {
        if let Ok((_, Body::Note(note))) = &self.read {
            self.history = history_before(db, note);
        }
    }

    /// How much content it writes.
    fn bytes(&self) -> usize {
        match &self.read {
            Ok((_, Body::Note(note))) => note.body.len() + note.yrs_state.len(),
            Ok((_, Body::Asset(asset))) => asset.bytes.len(),
            Ok((_, Body::Signature(signature))) => signature.data.len(),
            _ => 0,
        }
    }
}

/// What the items of one commit changed, taken over once it is through.
#[derive(Default)]
struct Outcome {
    report: SyncReport,
    folders: Vec<FolderPayload>,
    refused: Vec<(ItemKind, Item)>,
    unfiled: Vec<Unfiled>,
    /// Note, key, item and revision.
    room_keys: Vec<(String, Vec<u8>, String, String)>,
    notes: Vec<String>,
    assets: Vec<String>,
    /// A folder or note was deleted.
    deleted: bool,
    reads_again: bool,
}

impl<'a> Applier<'a> {
    fn new(db: &'a Db, space: &'a SpacePull<'a>, delta: &'a mut SyncDelta) -> Self {
        Applier {
            db,
            space,
            delta,
            folders: Vec::new(),
            refused: Vec::new(),
            reads_again: false,
            links: AssetLinks::default(),
        }
    }

    /// Apply the items of one kind in the order listed, fetching the content
    /// of what changed on the way.
    ///
    /// A delete waits for what came before it: a subfolder moved out of a
    /// folder before the folder's delete is out by then, and a note's delete
    /// comes before its attachment's, which asks whether a note still shows
    /// it. What came after it can be fetched before, and waits here.
    #[maybe_async::maybe_async]
    async fn pull_kind(
        &mut self,
        im: &ItemManager,
        kind: ItemKind,
        listed: Vec<Listed>,
    ) -> AppResult<()> {
        let mut listed = VecDeque::from(listed);
        let mut fetched = HashMap::<String, Option<Item>>::new();
        let mut skipped = Vec::new();
        let mut room = FetchRoom::new(kind);
        loop {
            let mut ready = Vec::new();
            while let Some(entry) = listed.pop_front() {
                let (uid, etag) = match entry {
                    Listed::Deleted(item) => {
                        ready.push(item);
                        continue;
                    }
                    Listed::Changed(uid, etag) => (uid, etag),
                };
                if let Some(answer) = fetched.remove(&uid) {
                    ready.extend(answer);
                    continue;
                }
                // Asked only now: what was applied before may have taken a
                // row off the revision it had, a folder's delete its notes.
                if ready.iter().any(Item::is_deleted) {
                    room.wrote(self.apply(kind, &std::mem::take(&mut ready)).await?);
                }
                if self.holds(kind, &uid, &etag)? {
                    skipped.push((uid, etag));
                    continue;
                }
                listed.push_front(Listed::Changed(uid, etag));
                break;
            }
            room.wrote(self.apply(kind, &ready).await?);
            drop(ready);
            if listed.is_empty() {
                // A later delete may have taken the row of one skipped: a
                // subfolder put into a folder another device deleted unseen.
                for (uid, etag) in std::mem::take(&mut skipped) {
                    if self.live_row(&uid, &etag)?.is_none() {
                        listed.push_back(Listed::Changed(uid, etag));
                    }
                }
                if listed.is_empty() {
                    return Ok(());
                }
            }
            // The first has not come. When later ones have, it changed since
            // the listing and is behind them in every answer: it is asked for
            // alone, so that no more than one answer is ever kept.
            let most = if fetched.values().any(Option::is_some) {
                1
            } else {
                room.settle();
                room.most
            };
            let mut wanted = Vec::new();
            for entry in &listed {
                if wanted.len() == most {
                    break;
                }
                if let Listed::Changed(uid, etag) = entry {
                    let more = !fetched.contains_key(uid) && !self.holds(kind, uid, etag)?;
                    if wanted.is_empty() || more {
                        wanted.push(uid.clone());
                    }
                }
            }
            self.fetch(im, kind, wanted, &mut room, &mut fetched)
                .await?;
        }
    }

    /// Fetch items of one kind with their content into `fetched`: an item,
    /// or `None` for one that is not to be applied.
    ///
    /// The server answers with content for as many as fit its size limit,
    /// from the first, and the rest as the uids of their chunks. Those are
    /// left out, to be asked for again, which puts one of them first. An item
    /// that comes back first and still without content is too large for any
    /// answer.
    #[maybe_async::maybe_async]
    async fn fetch(
        &mut self,
        im: &ItemManager,
        kind: ItemKind,
        mut wanted: Vec<String>,
        room: &mut FetchRoom,
        fetched: &mut HashMap<String, Option<Item>>,
    ) -> AppResult<()> {
        let answer = loop {
            #[cfg(test)]
            tests::fetching();
            let error = match im
                .fetch_multi(wanted.iter().map(String::as_str), None)
                .await
            {
                Ok(answer) => break answer,
                Err(error) => error,
            };
            let Some(fewer) = room.after(&error, wanted.len()) else {
                let what = spaces::id(self.space.scope);
                return Err(from_server(format_args!("fetch {what} items"), error));
            };
            wanted.truncate(fewer);
        };
        self.set_aside_unreadable(answer.unreadable())?;
        let mut later = HashSet::new();
        for (place, item) in answer.data().iter().enumerate() {
            // Changed again since the listing, into something else or into
            // nothing: the next pull brings it.
            if quarantine::kind_of(item).ok().map(|(of, _)| of) != Some(kind) {
                continue;
            }
            let arrived = Arrived::at(place, held_back(item));
            #[cfg(test)]
            tests::content_pulled(usize::from(arrived != Arrived::Later));
            let item = match arrived {
                Arrived::Whole => item.clone(),
                Arrived::TooLarge => whole(im, item).await?,
                Arrived::Later => {
                    later.insert(item.uid());
                    continue;
                }
            };
            room.came(1);
            fetched.insert(item.uid().to_string(), Some(item));
        }
        for uid in wanted {
            if !later.contains(uid.as_str()) {
                fetched.entry(uid).or_insert(None);
            }
        }
        Ok(())
    }

    /// List what changed without its content, then fetch and apply the
    /// content kind by kind. Returns the cursor the listing ended on.
    #[maybe_async::maybe_async]
    async fn pull_in_batches(
        &mut self,
        im: &ItemManager,
        since: Option<&str>,
    ) -> AppResult<Option<String>> {
        let what = spaces::id(self.space.scope);
        let mut cursor = since.map(str::to_string);
        let mut listed: [Vec<Listed>; ItemKind::IN_ORDER.len()] = Default::default();
        loop {
            let opts = FetchOptions::new()
                .stoken(cursor.as_deref())
                .prefetch(&PrefetchOption::Medium)
                .limit(HEADER_PAGE);
            let page = im
                .list(Some(&opts))
                .await
                .map_err(|e| from_server(format_args!("list {what}"), e))?;
            self.set_aside_unreadable(page.unreadable())?;
            for item in page.data() {
                let Some(kind) = self.kind(item)? else {
                    continue;
                };
                listed[kind as usize].push(if item.is_deleted() {
                    Listed::Deleted(item.clone())
                } else {
                    Listed::Changed(item.uid().to_string(), item.etag().to_string())
                });
            }
            cursor = page.stoken().map(str::to_string).or(cursor);
            if page.done() {
                break;
            }
        }

        self.note_deletes(&listed)?;
        for kind in ItemKind::IN_ORDER {
            let listed = std::mem::take(&mut listed[kind as usize]);
            self.pull_kind(im, kind, listed).await?;
            self.after(kind)?;
        }
        // What is left was written over or deleted since: it does not come.
        self.db.with_conn(|c| {
            c.execute(
                "UPDATE sync_items SET pushed_etag = NULL
                  WHERE space_id = ?1 AND pushed_etag IS NOT NULL",
                params![what],
            )?;
            Ok(())
        })?;
        Ok(cursor)
    }

    /// Remember the folders and notes that `listed` deletes and that are here
    /// now, for [`count_deleted`]. That includes a row this device moved out
    /// of the item, and one that waits for it. Before anything is applied: a
    /// folder's delete can take the notes in it.
    fn note_deletes(&mut self, listed: &[Vec<Listed>]) -> AppResult<()> {
        let space = spaces::id(self.space.scope);
        let deleted = &mut self.delta.deleted;
        let mut astray = false;
        self.db.with_conn(|c| {
            let wire = super::claim::wire_space(c, self.space.scope)?;
            for (kind, table) in [(ItemKind::Folder, "collections"), (ItemKind::Note, "notes")] {
                // Read once: no index finds the rows that wait.
                let waiting: HashMap<String, String> = c
                    .prepare(&format!(
                        "SELECT awaits_uid, id FROM {table}
                          WHERE claim != 'home' AND awaits_space = ?1 AND awaits_uid IS NOT NULL"
                    ))?
                    .query_map([&wire], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                let mut of_item = c.prepare(&format!(
                    "SELECT id FROM {table}
                      WHERE id IN (SELECT row_id FROM sync_items
                                    WHERE space_id = ?1 AND uid = ?2 AND kind = ?3
                                      AND deleted_at IS NULL)"
                ))?;
                for entry in &listed[kind as usize] {
                    if let Listed::Deleted(item) = entry {
                        let id: Option<String> = of_item
                            .query_row(params![space, item.uid(), kind_of(table)], |r| r.get(0))
                            .optional()?;
                        let Some(id) = id.or_else(|| waiting.get(item.uid()).cloned()) else {
                            continue;
                        };
                        astray |= leaves_rows_astray(c, kind, item, &id)?;
                        deleted.insert((table, id));
                    }
                }
            }
            Ok(())
        })?;
        if astray {
            self.delta.hold_tree(self.space.pulled);
        }
        Ok(())
    }

    /// Whether `etag` of `uid` is a revision this device pushed and the
    /// row still has, so that applying it would change nothing.
    ///
    /// Not in a read-only share: its repair rewinds the cursor so that the
    /// pull writes rows back at the revision they already have. Nor for a
    /// note whose key for this revision is not kept here, as after a
    /// sign-out: the pull brings it.
    fn holds(&self, kind: ItemKind, uid: &str, etag: &str) -> AppResult<bool> {
        if !self.space.preserve_local_edits {
            return Ok(false);
        }
        let pushed: Option<String> = self.db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT row_id FROM sync_items
                  WHERE space_id = ?1 AND uid = ?2 AND etag = ?3 AND pushed_etag = ?3
                    AND state = 'live'",
                params![spaces::id(self.space.scope), uid, etag],
                |r| r.get(0),
            )
            .optional()?)
        })?;
        Ok(match (pushed, kind) {
            (None, _) => false,
            (Some(note), ItemKind::Note) => match self.space.seal {
                Some(seal) => self
                    .db
                    .with_conn(|c| room_keys::load_revision(c, seal, &note, uid, etag))?
                    .is_some(),
                None => false,
            },
            (Some(_), _) => true,
        })
    }

    /// The row `etag` of `uid` is live for in this space, if any.
    fn live_row(&self, uid: &str, etag: &str) -> AppResult<Option<String>> {
        let space = spaces::id(self.space.scope);
        self.db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT row_id FROM sync_items
                  WHERE space_id = ?1 AND uid = ?2 AND etag = ?3 AND state = 'live'",
                params![space, uid, etag],
                |r| r.get(0),
            )
            .optional()?)
        })
    }

    /// What has to happen once every item of a kind has been applied.
    fn after(&mut self, kind: ItemKind) -> AppResult<()> {
        if kind == ItemKind::Folder {
            // Reattach any child whose parent had not arrived yet. Folders
            // come in no order among themselves either.
            repair_folder_parents(self.db, &self.folders)?;
            self.folders.clear();
        }
        self.show()
    }

    /// Say that more has arrived. Not while folders come, which are in their
    /// places only once all are here.
    fn show(&mut self) -> AppResult<()> {
        match self.space.pulled {
            Some(pulled) => self.delta.show(self.db, pulled),
            None => Ok(()),
        }
    }

    /// The kind of an item, from its metadata. One whose metadata does not
    /// read is set aside here, and one of a kind this version does not know
    /// is passed over (`later_kinds`).
    fn kind(&mut self, item: &Item) -> AppResult<Option<ItemKind>> {
        if let Some(item_type) = later_kinds::later_type(item) {
            let scope = self.space.scope;
            self.db
                .with_conn(|c| later_kinds::pass_over(c, scope, &item_type))?;
            return Ok(None);
        }
        match quarantine::kind_of(item) {
            Ok((kind, _)) => Ok(Some(kind)),
            Err(why) => {
                let (space, report) = (self.space, &mut self.delta.report);
                self.db
                    .with_conn(|c| set_aside(c, space, item, None, why, report))?;
                Ok(None)
            }
        }
    }

    /// Items whose own key does not open. Nothing of them can be read.
    fn set_aside_unreadable(&mut self, items: &[etebase::UnreadableItem]) -> AppResult<()> {
        for item in items {
            log::warn!(
                "[sync] {}: the key of item {} does not open ({}); set aside",
                spaces::id(self.space.scope),
                item.uid(),
                item.error()
            );
            self.delta.report.set_aside += 1;
            self.db.with_conn(|c| {
                quarantine::set_aside(
                    c,
                    self.space.scope,
                    item.uid(),
                    item.etag(),
                    quarantine::Unreadable::Key,
                    None,
                    item.is_deleted(),
                )
            })?;
        }
        Ok(())
    }

    /// Apply these items in order, many in one commit: a first sync brings
    /// thousands, and each commit waits on the disk.
    ///
    /// When one item fails, or the commit does, nothing of that commit stays,
    /// and its items are applied one by one: a commit that fails for one item
    /// costs no other. Returns how much content was written.
    #[maybe_async::maybe_async]
    async fn apply(&mut self, kind: ItemKind, items: &[Item]) -> AppResult<usize> {
        let mut written = 0;
        let mut items = items.iter();
        loop {
            // Read with the lock let go.
            let mut ready = VecDeque::new();
            let mut bytes = 0;
            while ready.len() < COMMIT_ITEMS && bytes < COMMIT_BYTES {
                let Some(item) = items.next() else {
                    break;
                };
                let read = self.read(kind, item);
                bytes += read.bytes();
                ready.push_back(read);
            }
            if ready.is_empty() {
                return Ok(written);
            }
            written += bytes;
            while !ready.is_empty() {
                let left: Vec<&Item> = ready.iter().map(|ready| ready.item).collect();
                let Err(e) = self.commit(&mut ready) else {
                    // Whoever waited may have written one of the others.
                    for later in &mut ready {
                        later.look_up_history(self.db);
                    }
                    if kind != ItemKind::Folder {
                        self.show()?;
                    }
                    continue;
                };
                if left.len() == 1 {
                    return Err(e);
                }
                log::warn!(
                    "[sync] {}: {} items not applied together, trying each: {e}",
                    spaces::id(self.space.scope),
                    left.len()
                );
                for item in left {
                    let read = self.read(kind, item);
                    self.commit(&mut VecDeque::from([read]))?;
                }
                break;
            }
            let_others_in().await;
        }
    }

    fn read<'i>(&self, kind: ItemKind, item: &'i Item) -> Ready<'i> {
        let (kind, read) = match quarantine::read(item) {
            Ok((kind, meta, body)) => (kind, Ok((meta, body))),
            Err((read_kind, why)) => (read_kind.unwrap_or(kind), Err(why)),
        };
        let content_hash = match &read {
            Ok((_, Body::Asset(asset))) => crate::assets::content_hash(&asset.bytes),
            _ => String::new(),
        };
        let mut ready = Ready {
            item,
            kind,
            read,
            history: None,
            content_hash,
        };
        ready.look_up_history(self.db);
        ready
    }

    /// Write these items in one commit, or as many of them as come before
    /// somebody waits for the lock: an edit made here waits for one item and
    /// the commit. One alone is written without a transaction around it, so
    /// that a note can be tried again without its history
    /// (`claim_note_then`).
    fn commit(&mut self, items: &mut VecDeque<Ready>) -> AppResult<()> {
        let mut out = Outcome {
            report: self.delta.report.clone(),
            ..Outcome::default()
        };
        let (db, space, links) = (self.db, self.space, &mut self.links);
        let note_waits = self.refused.iter().any(|(of, _)| *of == ItemKind::Note);
        let mut deletes = AssetDeletes::default();
        for ready in items.iter().filter(|ready| ready.kind == ItemKind::Asset) {
            if let Ok((_, Body::Deleted)) = ready.read {
                deletes.uids.push(ready.item.uid().to_string());
            }
        }
        let done = db.with_conn(|c| {
            if items.len() == 1 {
                #[cfg(test)]
                tests::wrote(1);
                return match items.pop_front() {
                    Some(item) => write(c, space, item, note_waits, links, &mut deletes, &mut out),
                    None => Ok(()),
                };
            }
            let tx = c.unchecked_transaction()?;
            #[cfg(test)]
            let all = items.len();
            while let Some(item) = items.pop_front() {
                write(&tx, space, item, note_waits, links, &mut deletes, &mut out)?;
                // A full disk can end the whole transaction under a write
                // whose failure was passed over. The next would stand alone.
                if tx.is_autocommit() {
                    return Err(AppError::InvalidArg("the transaction ended early".into()));
                }
                if db.wanted() {
                    break;
                }
            }
            #[cfg(test)]
            tests::wrote(all - items.len());
            Ok(tx.commit()?)
        });
        if done.is_err() {
            // What it read may have been rolled back.
            self.links = AssetLinks::default();
            return done;
        }
        self.delta.report = out.report;
        self.delta.to_show |= out.deleted || !(out.notes.is_empty() && out.folders.is_empty());
        self.delta.unfiled.extend(out.unfiled);
        self.delta.notes_pulled_ids.extend(out.notes);
        self.delta.assets_pulled_ids.extend(out.assets);
        for (id, key, uid, etag) in out.room_keys {
            self.delta.room_keys.note(&id, &key, &uid, &etag);
        }
        self.folders.extend(out.folders);
        self.refused.extend(out.refused);
        self.reads_again |= out.reads_again;
        Ok(())
    }
}

/// Let the browser's worker answer what it was asked meanwhile. It answers
/// nothing while a commit runs, and the page gives it up after 30 seconds.
#[cfg(target_arch = "wasm32")]
async fn let_others_in() {
    // Behind the requests that wait, which are messages too. A timer would
    // cost 4 ms each time.
    let Ok(channel) = web_sys::MessageChannel::new() else {
        return;
    };
    let port = channel.port1();
    let turn = js_sys::Promise::new(&mut |resolve, _| port.set_onmessage(Some(&resolve)));
    if channel
        .port2()
        .post_message(&wasm_bindgen::JsValue::NULL)
        .is_ok()
    {
        let _ = wasm_bindgen_futures::JsFuture::from(turn).await;
    }
    port.close();
}

/// In the app they come in by themselves, see [`Db::wanted`].
#[cfg(not(target_arch = "wasm32"))]
fn let_others_in() {}

/// Whether the delete `item` takes the row `id` off the place it has before
/// the pull knows its next: one moved to another space is gone until that
/// space is pulled, and what is in a deleted folder is at the top until its
/// own delete comes.
fn leaves_rows_astray(conn: &Connection, kind: ItemKind, item: &Item, id: &str) -> AppResult<bool> {
    if quarantine::kind_of(item).is_ok_and(|(_, meta)| meta.moved_to.is_some()) {
        return Ok(true);
    }
    Ok(kind == ItemKind::Folder
        && conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM notes WHERE parent_collection_id = ?1)
                 OR EXISTS(SELECT 1 FROM collections WHERE parent_collection_id = ?1)",
            params![id],
            |r| r.get(0),
        )?)
}

/// Write one pulled item. `note_waits` says that a note of the space was
/// refused before.
fn write(
    c: &Connection,
    space: &SpacePull<'_>,
    ready: Ready<'_>,
    note_waits: bool,
    links: &mut AssetLinks,
    deletes: &mut AssetDeletes,
    out: &mut Outcome,
) -> AppResult<()> {
    let Ready {
        item,
        kind,
        read,
        history,
        content_hash,
    } = ready;
    let scope = space.scope;
    // Signatures and favourites are the account's own. A shared folder
    // has none.
    if matches!(kind, ItemKind::Signature | ItemKind::Favourite) && scope.is_some() {
        return Ok(());
    }
    let (meta, body) = match read {
        Ok(read) => read,
        Err(why) => return set_aside(c, space, item, Some(kind), why, &mut out.report),
    };
    let preserve = space.preserve_local_edits;
    let uid = item.uid();
    let etag = item.etag();
    let report = &mut out.report;
    // An attachment of a note that waits has to wait with it. Passed
    // over now, nothing would bring it again once the note is applied.
    let note_waits = note_waits || out.refused.iter().any(|(of, _)| *of == ItemKind::Note);
    let refused = &mut out.refused;
    let mut refuse = || refused.push((kind, item.clone()));
    match body {
        // Counted once every space is pulled, see `count_deleted`.
        Body::Deleted => {
            let fate = Fate::of(&meta);
            out.deleted |= matches!(kind, ItemKind::Folder | ItemKind::Note);
            match kind {
                ItemKind::Folder => apply_remote_delete(c, "collections", uid, scope, &fate)?,
                ItemKind::Note => apply_remote_delete(c, "notes", uid, scope, &fate)?,
                ItemKind::Asset => delete_asset(c, uid, scope, deletes)?,
                ItemKind::Signature => delete_signature(c, uid)?,
                ItemKind::Favourite => delete_favourite(c, uid)?,
            }
        }
        Body::Missing => match kind {
            ItemKind::Folder => report.folders_pulled += 1,
            ItemKind::Note => report.notes_pulled += 1,
            ItemKind::Asset | ItemKind::Signature | ItemKind::Favourite => {}
        },
        Body::Folder(payload) => {
            // Its notes come later, and the clean-up of the trash would
            // delete it for good with those that are here.
            if payload.trashed_at.is_some() {
                trash_retention::forget_reading(c)?;
            }
            match claim_folder_in(c, payload, uid, etag, scope, space.root, preserve)? {
                Pulled::Done(payload) => {
                    if let Some(payload) = &payload {
                        let unfiled =
                            Unfiled::of(c, "collections", &payload.id, &payload.parent_folder_id)?;
                        out.unfiled.extend(unfiled);
                    }
                    out.folders.extend(payload);
                    report.folders_pulled += 1;
                }
                Pulled::Refused => refuse(),
            }
        }
        Body::Note(payload) => {
            match claim_note_then(c, &payload, uid, etag, scope, preserve, history)? {
                Pulled::Done(written) => {
                    let unfiled = Unfiled::of(c, "notes", &payload.id, &payload.parent_folder_id)?;
                    out.unfiled.extend(unfiled);
                    if let Some(Written { id, changed }) = written {
                        out.room_keys.push((
                            id.clone(),
                            payload.crypto_key,
                            uid.to_string(),
                            etag.to_string(),
                        ));
                        if changed {
                            out.notes.push(id);
                        }
                    }
                    report.notes_pulled += 1;
                }
                Pulled::Refused => refuse(),
            }
        }
        Body::Asset(payload) => {
            match write_asset(c, &payload, &content_hash, uid, etag, scope, links)? {
                ApplyAssetOutcome::Applied(id) => {
                    report.assets_pulled += 1;
                    out.assets.push(id);
                }
                ApplyAssetOutcome::Orphaned if note_waits => refuse(),
                // Its note is not in this space, or could not be read. The
                // note was applied before it if it was coming at all, so
                // waiting would not help.
                ApplyAssetOutcome::Orphaned => {
                    log::warn!("[sync] asset item {uid} has no note here; skipped")
                }
                ApplyAssetOutcome::Skipped => {}
            }
        }
        Body::Signature(payload) => {
            if apply_signature_payload(c, &payload, uid, etag)? {
                report.signatures_pulled += 1;
            }
        }
        Body::Favourite(payload) => {
            if apply_favourite_payload(c, &payload, uid, etag)? {
                report.favourites_pulled += 1;
            }
        }
    }
    // It reads now. The cursor goes back before the entry goes, so a pull
    // that fails after this still starts over.
    let was_aside: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM quarantine WHERE space_id = ?1 AND uid = ?2)",
        params![spaces::id(scope), uid],
        |r| r.get(0),
    )?;
    if was_aside {
        c.execute(
            "UPDATE spaces SET stoken = NULL WHERE id = ?1",
            params![spaces::id(scope)],
        )?;
        out.reads_again = true;
        quarantine::clear(c, scope, uid)?;
    }
    Ok(())
}

fn set_aside(
    c: &Connection,
    space: &SpacePull<'_>,
    item: &impl quarantine::Remote,
    kind: Option<ItemKind>,
    why: quarantine::Unreadable,
    report: &mut SyncReport,
) -> AppResult<()> {
    log::warn!(
        "[sync] {}: item {} (revision {}) does not read ({}); set aside",
        spaces::id(space.scope),
        item.uid(),
        item.etag(),
        why.code()
    );
    report.set_aside += 1;
    quarantine::set_aside(
        c,
        space.scope,
        item.uid(),
        item.etag(),
        why,
        kind,
        item.is_deleted(),
    )
}
