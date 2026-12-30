//! Push half of the sync loop: send the local rows that changed to Etebase.
//!
//! Every `push_*` builds items from the rows `local_rows` hands it and
//! commits them in one transaction. The push never merges: a revision it
//! did not build on is applied by the pull's rules first ([`pull_unseen`]),
//! and the push starts over from the rows as they then are. A note or
//! folder that moved here from another space goes up in one request with
//! the delete of the item it left, each naming the other (see `claim`).

use super::*;

use super::quarantine::Body;

use std::collections::HashSet;

use etebase::PrefetchOption;
use mindstream_storage_core::moves::MoveKey;
use mindstream_storage_core::restored;

// ---------- Push ----------

/// How many items one request names when their content is not asked for.
/// Each comes back as its revision alone, a few hundred bytes.
const EXISTING_BATCH: usize = 500;

/// What a push needs of the items it is about to change.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Existing {
    /// The revision alone. Enough to put new content on an item or to
    /// delete it, and nothing of the old content is downloaded.
    Revision,
    /// The content too. A note's holds the key of its live sessions, which
    /// the next revision has to carry over.
    Content,
}

/// The items the server has under these uids, keyed by uid.
///
/// A push that changes an item builds on the item as the server has it.
/// Getting that used to be a request per item, each one downloading the
/// content the push was about to replace. This names a batch at a time.
///
/// An item the server does not have is left out. The caller decides what
/// that means.
#[maybe_async::maybe_async]
async fn fetch_existing(
    im: &ItemManager,
    uids: &[&str],
    need: Existing,
) -> AppResult<HashMap<String, Item>> {
    let mut found = HashMap::with_capacity(uids.len());
    let without_content = PrefetchOption::Medium;
    let batch = match need {
        Existing::Revision => EXISTING_BATCH,
        Existing::Content => ItemKind::Note.batch(),
    };
    for named in uids.chunks(batch) {
        // With content, the server gives it to as many items as fit one
        // answer, from the first. The rest are asked for again, as a pull
        // does it, see `Arrived`.
        let mut waiting = vec![named.iter().map(|uid| uid.to_string()).collect::<Vec<_>>()];
        while let Some(wanted) = waiting.pop() {
            let options = match need {
                Existing::Revision => Some(FetchOptions::new().prefetch(&without_content)),
                Existing::Content => None,
            };
            let fetched = match im
                .fetch_multi(wanted.iter().map(String::as_str), options.as_ref())
                .await
            {
                Ok(fetched) => fetched,
                Err(e) => match in_two_turns(&e, &wanted) {
                    Some(turns) => {
                        waiting.extend(turns);
                        continue;
                    }
                    None => {
                        return Err(crate::error::from_server("fetch items to push", e));
                    }
                },
            };
            let mut again = Vec::new();
            for (place, item) in fetched.data().iter().enumerate() {
                let item = match need {
                    Existing::Revision => item.clone(),
                    Existing::Content => match Arrived::at(place, held_back(item)) {
                        Arrived::Whole => item.clone(),
                        Arrived::TooLarge => whole(im, item).await?,
                        Arrived::Later => {
                            again.push(item.uid().to_string());
                            continue;
                        }
                    },
                };
                found.insert(item.uid().to_string(), item);
            }
            if !again.is_empty() {
                waiting.push(again);
            }
        }
    }
    Ok(found)
}

/// The rows of `kind` among `rows` that go up for the first time get a uid
/// every device derives the same (`named`). A row whose item another device
/// put up since this sync's pull is left out: the next pull brings that
/// item. Two devices so make one item of each row instead of two.
///
/// For attachments, whose id names one row of a space, and every device
/// that follows a move copies it into the new space. For favourites: two
/// devices can mark the same note.
#[maybe_async::maybe_async]
async fn first_uploads<R>(
    im: &ItemManager,
    kind: &str,
    rows: Vec<R>,
    row: impl Fn(&R) -> (&str, Option<&str>),
) -> AppResult<(Vec<R>, HashMap<String, String>)> {
    let listed: Vec<String> = rows
        .iter()
        .map(&row)
        .filter(|(_, uid)| uid.is_none())
        .map(|(id, _)| id.to_string())
        .collect();
    if listed.is_empty() {
        return Ok((rows, HashMap::new()));
    }
    // A named item another device put up and deleted is never used again:
    // the row goes up under the next name, which every device picks alike.
    let name = |id: &str, generation: u32| {
        let name = match generation {
            0 => format!("{kind}:{id}"),
            // A kind never starts with a digit, so no row's first name
            // meets another row's later one.
            n => format!("{n}:{kind}:{id}"),
        };
        im.named_uid(&name)
            .map_err(|e| AppError::InvalidArg(format!("name {kind} item: {e}")))
    };
    let mut named = HashMap::with_capacity(listed.len());
    let mut taken = HashSet::new();
    let mut open: Vec<(String, u32)> = listed.into_iter().map(|id| (id, 0)).collect();
    while !open.is_empty() {
        let mut uids = Vec::with_capacity(open.len());
        for (id, generation) in &open {
            uids.push(name(id, *generation)?);
        }
        let there = {
            let uids: Vec<&str> = uids.iter().map(String::as_str).collect();
            fetch_existing(im, &uids, Existing::Revision).await?
        };
        let mut next = Vec::new();
        for ((id, generation), uid) in open.into_iter().zip(uids) {
            match there.get(&uid) {
                None => {
                    named.insert(id, uid);
                }
                Some(item) if item.is_deleted() => next.push((id, generation + 1)),
                Some(_) => {
                    log::info!(
                        "[sync] {kind} {id}: another device put it up first; the next pull brings it"
                    );
                    taken.insert(id);
                }
            }
        }
        open = next;
    }
    let rows = rows
        .into_iter()
        .filter(|r| !taken.contains(row(r).0))
        .collect();
    Ok((rows, named))
}

/// How many times a push of one kind goes through its rows. Each pass after
/// the first follows one that found another device's revision of a row and
/// took it in. Past the last, the rows left wait for the next sync, so a
/// device that keeps rewriting an item cannot keep this one pushing.
const PASSES: usize = 4;

/// How one pass of a push ended.
#[derive(PartialEq, Eq)]
enum Pass {
    Done,
    /// It took in another device's revision, or the transaction met one:
    /// the push starts over from the rows as they now are.
    Again,
}

/// Each `push_*` says whether it got through its rows. One that did not
/// leaves the rest of its space's push for the next sync too: a note must
/// not go up before its folder, nor an attachment before its note.
fn passes_spent(kind: &str, scope: Option<&str>) {
    log::info!(
        "[sync] {kind} of space {}: changed on the server on every pass; the rest waits for the next sync",
        spaces::id(scope)
    );
}

/// How a batch may go up when the server has a revision of some of its
/// items that this push did not build on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Batch {
    /// Not at all. A batch of folders can swap two folders' places, and
    /// half of it would leave other devices a cycle. A batch cut for size
    /// holds back the part that met the revision, a move's included, or the
    /// item too large on its own, and every part after it.
    Whole,
    /// Without the items the server names. Every other item goes up at once.
    Split,
}

/// The most items one request names, the deletes of its moves included. A
/// server takes 10,000 and refuses more with a plain 400.
pub(super) const PART_ITEMS: usize = 1_000;

/// About what the items of one request weigh at most. A batch goes up in
/// parts of this size, each acknowledged before the next is sent, so an
/// upload that is cut off loses one part. An item that weighs more goes up
/// alone.
pub(super) const PART_BYTES: usize = 8 * 1024 * 1024;

/// Cut a batch into parts of at most [`PART_ITEMS`] and `cap` bytes, in
/// order. `loads` is what each entry adds: how many items, and their weight.
pub(super) fn parts(
    loads: impl Iterator<Item = (usize, usize)>,
    cap: usize,
) -> std::collections::VecDeque<Vec<usize>> {
    let mut parts: std::collections::VecDeque<Vec<usize>> = Default::default();
    let (mut items, mut bytes) = (0, 0);
    for (i, (more, weight)) in loads.enumerate() {
        match parts.back_mut() {
            Some(part) if items + more <= PART_ITEMS && bytes + weight <= cap => {
                part.push(i);
                items += more;
                bytes += weight;
            }
            _ => {
                parts.push_back(vec![i]);
                (items, bytes) = (more, weight);
            }
        }
    }
    parts
}

/// How much of the attachments' content a push reads at a time: as much as
/// goes up in one part, once it is encrypted and padded.
const ASSETS_READ: usize = PART_BYTES / 8 * 7;

/// What this sync run learned of the largest request the server, and
/// whatever is in front of it, takes. Never kept past the run: a proxy's
/// limit can change, and nothing tells the app.
#[derive(Debug, Default)]
pub(super) struct Room {
    /// The lightest request refused as too large.
    refused: Option<usize>,
    /// The heaviest request that went up after one was refused, lighter
    /// than `refused`.
    fits: usize,
    /// An item too large to go up on its own, as the server or proxy said
    /// it. Its space's push reports it once the rest went up.
    too_large: Option<AppError>,
}

impl Room {
    /// The most the items of one request weigh: [`PART_BYTES`], and once a
    /// request was refused for size, the heaviest that went up since, or
    /// half the refused one until one did.
    fn cap(&self) -> usize {
        match self.refused {
            None => PART_BYTES,
            Some(_) if self.fits > 0 => self.fits.min(PART_BYTES),
            Some(refused) => (refused / 2).min(PART_BYTES),
        }
    }

    fn went_up(&mut self, weight: usize) {
        if self.refused.is_some_and(|refused| weight < refused) {
            self.fits = self.fits.max(weight);
        }
    }

    fn refused(&mut self, weight: usize) {
        let refused = self.refused.map_or(weight, |seen| seen.min(weight));
        self.refused = Some(refused);
        if self.fits >= refused {
            self.fits = 0;
        }
    }

    fn hold_too_large(&mut self, err: AppError) {
        self.too_large.get_or_insert(err);
    }

    /// The item too large to go up held back since the last call, for the
    /// space's notice.
    pub(super) fn take_too_large(&mut self) -> Option<AppError> {
        self.too_large.take()
    }
}

/// Whether the server or a proxy in front of it refused a request for its
/// size, so that less of it may go up.
fn too_large(err: &AppError) -> bool {
    err.limit().is_some_and(|reason| {
        reason == crate::server::REASON_TOO_LARGE_FOR_SERVER
            || reason == etebase::refusal::ITEM_TOO_LARGE
    })
}

/// How a batch ended. What went up of it is acknowledged already.
#[derive(Default)]
struct Committed {
    /// Some items met a revision this push did not build on: the push takes
    /// it in first and goes again.
    held: bool,
    /// Some moves met a change on the server and wait for the next sync,
    /// whose pull sees what changed.
    moves_wait: bool,
    /// An item too large to go up on its own, held back.
    too_large: Option<AppError>,
    /// A request failed otherwise, or what went up could not be acknowledged.
    failed: Option<AppError>,
}

/// How a pass ends: a failed request fails the push, an item too large waits
/// with its space's notice, and items that met a revision go again.
fn finish(committed: Committed, room: &mut Room) -> AppResult<Pass> {
    if let Some(err) = committed.failed {
        return Err(err);
    }
    if let Some(err) = committed.too_large {
        room.hold_too_large(err);
    }
    Ok(if committed.held {
        Pass::Again
    } else {
        Pass::Done
    })
}

/// Send `items`, each with the delete its move finishes (`moves`, by
/// index, with the collection it is in), in parts of [`PART_ITEMS`] and
/// [`PART_BYTES`] at most. `went_up` hears of each part, by index, before
/// the next is sent, and acknowledges its rows.
///
/// The server stores each request all or nothing. One it refuses as too
/// large, its own limit's, a proxy's or a plan's on one item, is halved,
/// first half first, until the parts go up: a single item refused is too
/// large on its own and only it is held back, or in a `Whole` batch it and
/// every part after it. After such a refusal the
/// sync's later batches go in parts no heavier than what went up (`Room`).
///
/// A request that meets a revision this push did not build on is answered
/// with the items it names. A `Split` batch goes again without them right
/// away; an answer that names none of the items sent (an older or foreign
/// server) holds the part back. A move that meets a change waits for the
/// next sync, and the rest of its part goes again.
#[maybe_async::maybe_async]
async fn commit(
    im: &ItemManager,
    items: &[Item],
    moves: &[Option<(&str, &Item)>],
    doing: &str,
    batch: Batch,
    room: &mut Room,
    mut went_up: impl FnMut(&[usize]) -> AppResult<()>,
) -> Committed {
    let source = |i: usize| moves.get(i).copied().flatten();
    let weigh = |part: &[usize]| -> usize {
        part.iter()
            .map(|&i| {
                let delete = source(i).map_or(0, |(_, item)| item.upload_size());
                items[i].upload_size() + delete
            })
            .sum()
    };
    let mut out = Committed::default();
    let mut queue = parts(
        (0..items.len()).map(|i| (1 + usize::from(source(i).is_some()), weigh(&[i]))),
        room.cap(),
    );
    let mut held: HashSet<usize> = HashSet::new();
    // Once a move met a change, every move of the batch waits: a folder must
    // not move in after its parent stayed behind.
    let mut moves_wait = false;
    'parts: while let Some(mut part) = queue.pop_front() {
        for _ in 0..PASSES {
            part.retain(|&i| !held.contains(&i) && !(moves_wait && source(i).is_some()));
            if part.is_empty() {
                continue 'parts;
            }
            let sent: Vec<&Item> = part.iter().map(|&i| &items[i]).collect();
            let mut sources: Vec<(&str, Vec<&Item>)> = Vec::new();
            for (space, item) in part.iter().filter_map(|&i| source(i)) {
                match sources.iter_mut().find(|(of, _)| *of == space) {
                    Some((_, list)) => list.push(item),
                    None => sources.push((space, vec![item])),
                }
            }
            match request(im, &sent, &sources).await {
                Ok(()) => {
                    if room.refused.is_some() {
                        room.went_up(weigh(&part));
                    }
                    if let Err(err) = went_up(&part) {
                        out.failed = Some(err);
                        break 'parts;
                    }
                    continue 'parts;
                }
                Err(EtebaseError::Conflict(conflict)) if !sources.is_empty() => {
                    log::warn!(
                        "[sync] a move met a change on the server; it waits a sync: {conflict}"
                    );
                    moves_wait = true;
                    // The folders after it may be in one that waits now.
                    if batch == Batch::Whole {
                        break 'parts;
                    }
                }
                Err(EtebaseError::Conflict(conflict)) => {
                    log::warn!("[sync] {doing} met a newer revision: {conflict}");
                    out.held = true;
                    if batch == Batch::Whole {
                        break 'parts;
                    }
                    let named: Vec<usize> = part
                        .iter()
                        .copied()
                        .filter(|&i| conflict.items.iter().any(|uid| uid == items[i].uid()))
                        .collect();
                    if named.is_empty() {
                        held.extend(part);
                        continue 'parts;
                    }
                    held.extend(named);
                }
                Err(e) => {
                    let err = crate::error::from_server(doing, e);
                    if !too_large(&err) {
                        out.failed = Some(err);
                        break 'parts;
                    }
                    // A plan's limit is on one item, not on a request.
                    if err.limit() == Some(crate::server::REASON_TOO_LARGE_FOR_SERVER) {
                        room.refused(weigh(&part));
                    }
                    if part.len() > 1 {
                        let rest = part.split_off(part.len() / 2);
                        queue.push_front(rest);
                        queue.push_front(part);
                    } else {
                        log::warn!("[sync] an item is too large to go up; it waits: {err}");
                        out.too_large.get_or_insert(err);
                        // The parts after it may move folders under it.
                        if batch == Batch::Whole {
                            break 'parts;
                        }
                    }
                    continue 'parts;
                }
            }
        }
        // Past the last pass, what is left of the part waits a sync.
        if !part.is_empty() {
            out.held = true;
        }
    }
    out.moves_wait = moves_wait;
    out
}

/// Send `items` in one request, with the deletes `sources` pairs with the
/// collections they are in when it is a move.
#[maybe_async::maybe_async]
async fn request(
    im: &ItemManager,
    items: &[&Item],
    sources: &[(&str, Vec<&Item>)],
) -> Result<(), EtebaseError> {
    #[cfg(test)]
    {
        if sources.is_empty() {
            tests::committing();
        } else {
            tests::moving();
        }
        let deletes = sources.iter().flat_map(|(_, list)| list.iter().copied());
        let all: Vec<&Item> = items.iter().copied().chain(deletes).collect();
        if let Some(refused) = tests::sending(all.len(), || {
            all.iter().map(|item| item.upload_size()).sum()
        }) {
            return Err(refused);
        }
    }
    if sources.is_empty() {
        im.transaction(items.iter().copied(), None).await
    } else {
        im.move_items(items.iter().copied(), sources).await
    }
}

/// The uids of the rows that are on the server already.
fn uids_on_server<'a>(uids: impl Iterator<Item = &'a Option<String>>) -> Vec<&'a str> {
    uids.filter_map(|uid| uid.as_deref()).collect()
}

/// The item a row is on the server as, out of what was fetched. `None` for a
/// row that is new, and for one whose item the server lacks because it was
/// restored from an older backup. That one goes up as a new item under the uid
/// it had, by which every other device that has the row knows it.
fn known(existing: &mut HashMap<String, Item>, uid: Option<&String>) -> Option<Item> {
    let uid = uid?;
    let item = existing.remove(uid);
    if item.is_none() {
        log::warn!("[sync] the server does not have item {uid} any more; it goes up again");
    }
    item
}

/// Rows of `table` whose items the server lacks are about to go up again. The
/// folders they are in and the attachments they show may be missing there too,
/// and nobody changed those. Without its folder a new device files a row at
/// the top, and it leaves out an attachment whose note it does not have. So
/// what is missing is marked to send, the attachments as the note's own.
/// Returns whether that was a folder, which has to go up before the rows.
#[maybe_async::maybe_async]
async fn send_along(
    db: &Db,
    im: &ItemManager,
    table: &str,
    scope: Option<&str>,
    rows: &[&str],
) -> AppResult<bool> {
    let space = spaces::id(scope);
    // The row, its item, and the note that shows it.
    let known = |sql: &str| -> AppResult<Vec<(String, String, String)>> {
        db.with_conn(|c| {
            let mut stmt = c.prepare(sql)?;
            let mut found = Vec::new();
            for row in rows {
                let known = stmt.query_map(params![row, space], |r| {
                    Ok((r.get(0)?, r.get(1)?, row.to_string()))
                })?;
                found.extend(known.collect::<rusqlite::Result<Vec<_>>>()?);
            }
            Ok(found)
        })
    };
    let folders = known(&format!(
        "WITH RECURSIVE above(id) AS (
             SELECT parent_collection_id FROM {table} WHERE id = ?1
             UNION
             SELECT c.parent_collection_id FROM collections c JOIN above ON c.id = above.id
         )
         SELECT c.id, t.uid
           FROM above JOIN collections c ON c.id = above.id AND c.space_id = ?2
           JOIN sync_items t ON t.kind = 'folder' AND t.row_id = c.id AND t.state = 'live'
          WHERE c.rev = c.pushed_rev"
    ))?;
    let assets = if table == "notes" {
        known(
            "SELECT a.id, t.uid
               FROM asset_refs r JOIN assets a ON a.id = r.asset_id AND a.space_id = ?2
               JOIN sync_items t ON t.kind = 'asset' AND t.row_id = a.id
                                AND t.space_id = a.space_id AND t.state = 'live'
              WHERE r.note_id = ?1 AND a.rev = a.pushed_rev",
        )?
    } else {
        Vec::new()
    };
    let uids: Vec<&str> = folders
        .iter()
        .chain(&assets)
        .map(|(_, uid, _)| uid.as_str())
        .collect();
    if uids.is_empty() {
        return Ok(false);
    }
    let there = fetch_existing(im, &uids, Existing::Revision).await?;
    let lacks = |(_, uid, _): &&(String, String, String)| !there.contains_key(uid);
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        for (id, ..) in folders.iter().filter(lacks) {
            tx.execute(
                "UPDATE collections SET rev = rev + 1 WHERE id = ?1 AND rev = pushed_rev",
                params![id],
            )?;
        }
        for (id, _, note) in assets.iter().filter(lacks) {
            tx.execute(
                "UPDATE assets SET rev = rev + 1, owning_note_id = ?3
                  WHERE space_id = ?1 AND id = ?2 AND rev = pushed_rev",
                params![space, id, note],
            )?;
        }
        Ok(tx.commit()?)
    })?;
    Ok(folders.iter().any(|folder| lacks(&folder)))
}

/// The rows whose item is not among those the server has.
fn without_item<'a>(
    rows: impl Iterator<Item = (&'a str, Option<&'a str>)>,
    existing: &HashMap<String, Item>,
) -> Vec<&'a str> {
    rows.filter(|(_, uid)| uid.is_some_and(|uid| !existing.contains_key(uid)))
        .map(|(id, _)| id)
        .collect()
}

/// What a push found of revisions another device put up after this sync's
/// pull, see [`pull_unseen`].
struct Unseen {
    /// Some were applied, and the push starts again from the rows left.
    applied: bool,
    /// Items whose rows wait for the next pull, which can apply what the
    /// push cannot: a delete, or a folder's move into a folder this device
    /// does not have yet.
    waiting: HashSet<String>,
}

impl Unseen {
    fn keep<R>(&self, rows: Vec<R>, uid: impl Fn(&R) -> Option<&str>) -> Vec<R> {
        rows.into_iter()
            .filter(|row| !self.waits(uid(row)))
            .collect()
    }

    fn waits(&self, uid: Option<&str>) -> bool {
        uid.is_some_and(|uid| self.waiting.contains(uid))
    }
}

/// Apply the revisions among `existing` that this device never merged, as
/// the pull would have: another device put them up after this sync's pull,
/// and a push built on them would write over them.
///
/// A revision the pull would not apply either (it does not read, or names a
/// row this space may not write) is left for the push to go over.
#[maybe_async::maybe_async]
async fn pull_unseen(
    db: &Db,
    im: &ItemManager,
    kind: ItemKind,
    scope: Option<&str>,
    existing: &HashMap<String, Item>,
    delta: &mut SyncDelta,
) -> AppResult<Unseen> {
    let space = spaces::id(scope);
    let mut found = Unseen {
        applied: false,
        waiting: HashSet::new(),
    };
    // The row each item is, by uid.
    let unseen: HashMap<&str, String> = db.with_conn(|c| {
        let mut unseen = HashMap::new();
        for item in existing.values() {
            let seen: Option<(String, String)> = c
                .query_row(
                    "SELECT etag, row_id FROM sync_items
                      WHERE space_id = ?1 AND uid = ?2 AND state = 'live'",
                    params![space, item.uid()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((_, row)) = seen.filter(|(seen, _)| seen != item.etag()) {
                unseen.insert(item.uid(), row);
            }
        }
        Ok(unseen)
    })?;
    // The next pull deletes the row or sets the item aside. A delete that
    // does not read is set aside, and the push goes over it as before.
    let deleted = |item: &Item| quarantine::kind_of(item).is_ok_and(|(of, _)| of == kind);
    let mut wanted = Vec::new();
    for uid in unseen.keys() {
        let item = &existing[*uid];
        if !item.is_deleted() {
            wanted.push(*uid);
        } else if deleted(item) {
            found.waiting.insert(uid.to_string());
        }
    }
    if wanted.is_empty() {
        return Ok(found);
    }
    // A move into a folder this device does not have yet: the next pull
    // brings both. Only for the row the item is, which that pull is sure to
    // write. A parent this device has goes by the pull's own rule, here as
    // there.
    let into_missing = |uid: &str, id: &str, parent: Option<&str>| -> AppResult<bool> {
        let Some(parent) = parent.filter(|_| unseen[uid] == id) else {
            return Ok(false);
        };
        db.with_conn(|c| {
            let here = c
                .query_row(
                    "SELECT 1 FROM collections WHERE id = ?1",
                    params![parent],
                    |_| Ok(()),
                )
                .optional()?;
            Ok(here.is_none())
        })
    };
    let report = &mut delta.report;
    let mut folders = Vec::new();
    for item in fetch_existing(im, &wanted, Existing::Content)
        .await?
        .values()
    {
        let Ok((of, _, body)) = quarantine::read(item) else {
            continue;
        };
        if of != kind {
            continue;
        }
        let (uid, etag) = (item.uid(), item.etag());
        let applied = match body {
            Body::Deleted => {
                found.waiting.insert(uid.to_string());
                false
            }
            Body::Folder(payload)
                if into_missing(uid, &payload.id, payload.parent_folder_id.as_deref())? =>
            {
                found.waiting.insert(uid.to_string());
                false
            }
            Body::Folder(payload) => match claim_folder(db, payload, uid, etag, scope, true)? {
                Pulled::Done(payload) => {
                    folders.extend(payload);
                    report.folders_pulled += 1;
                    true
                }
                Pulled::Refused => false,
            },
            Body::Note(payload)
                if into_missing(uid, &payload.id, payload.parent_folder_id.as_deref())? =>
            {
                found.waiting.insert(uid.to_string());
                false
            }
            Body::Note(payload) => match claim_pulled_note(db, &payload, uid, etag, scope, true)? {
                Pulled::Done(written) => {
                    if let Some(Written { id, changed }) = written {
                        delta.room_keys.note(&id, &payload.crypto_key, uid, etag);
                        if changed {
                            delta.notes_pulled_ids.push(id);
                        }
                    }
                    report.notes_pulled += 1;
                    true
                }
                Pulled::Refused => false,
            },
            Body::Asset(payload) => match apply_asset_payload(db, &payload, uid, etag, scope)? {
                ApplyAssetOutcome::Applied(id) => {
                    report.assets_pulled += 1;
                    delta.assets_pulled_ids.push(id);
                    true
                }
                _ => false,
            },
            Body::Signature(payload) => {
                let applied =
                    db.with_conn_mut(|c| apply_signature_payload(c, &payload, uid, etag))?;
                report.signatures_pulled += usize::from(applied);
                applied
            }
            Body::Favourite(payload) => {
                let applied =
                    db.with_conn_mut(|c| apply_favourite_payload(c, &payload, uid, etag))?;
                report.favourites_pulled += usize::from(applied);
                applied
            }
            Body::Missing => false,
        };
        if applied {
            report.conflicts_resolved += 1;
            found.applied = true;
        }
    }
    repair_folder_parents(db, &folders)?;
    Ok(found)
}

// ---------- moves ----------

/// The spaces this sync may write to, for the moves that start in them.
#[derive(Default)]
pub(super) struct Sources<'a> {
    spaces: Vec<(Option<String>, &'a ItemManager)>,
    /// Every space this sync had to visit was pulled.
    pub(super) pulled_all: bool,
    /// When this sync began, in ms.
    pub(super) started_at: i64,
}

impl<'a> Sources<'a> {
    pub(super) fn add(&mut self, scope: Option<&str>, im: &'a ItemManager) {
        self.spaces.push((scope.map(str::to_string), im));
    }

    fn get(&self, scope: Option<&str>) -> Option<&'a ItemManager> {
        self.spaces
            .iter()
            .find(|(of, _)| of.as_deref() == scope)
            .map(|(_, im)| *im)
    }
}

/// Where a row that goes up as a new item was before.
struct Origin {
    came_from: Link,
    /// The item to delete in the same request, and the space it is in.
    /// `None` when there is nothing left to delete there.
    source: Option<(Option<String>, Item)>,
}

/// What the rows about to go up as new items in `scope` were before, by
/// index: the move each finishes (see `claim`). A move goes up in one
/// request with the delete of the item it left, which has to be the
/// revision this device last saw. A row whose item changed or went since
/// is left for the next sync's pull to sort out (`skip`), and so is one
/// whose old space cannot be written to now.
///
/// A space that is gone leaves nothing to delete. The new item still says
/// where it came from: a device that moved the row from there too can tell
/// the two moves apart by it.
#[maybe_async::maybe_async]
async fn origins(
    db: &Db,
    sources: &Sources<'_>,
    table: &str,
    rows: &[(usize, &str)],
) -> AppResult<(HashMap<usize, Origin>, HashSet<usize>)> {
    let kind = if table == "notes" { "note" } else { "folder" };
    let mut found = HashMap::new();
    let mut skip = HashSet::new();
    // Read before anything is fetched: (row, source scope, uid, seen).
    type Pending = (usize, Option<String>, String, Option<String>);
    let mut pending: Vec<Pending> = Vec::new();
    db.with_conn(|c| {
        for (index, id) in rows {
            let queued: Option<(Option<String>, String, Option<String>)> = c
                .query_row(
                    &format!(
                        "SELECT t.space_id, t.uid, t.etag
                           FROM sync_items t JOIN {table} r ON r.id = t.row_id
                          WHERE t.kind = ?1 AND t.row_id = ?2 AND t.state = 'retiring'
                            AND t.deleted_at IS NULL AND t.space_id != r.space_id"
                    ),
                    params![kind, id],
                    |r| Ok((spaces::scope(r.get(0)?), r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            match queued {
                Some((scope, uid, seen)) => pending.push((*index, scope, uid, seen)),
                None => {
                    let from: Option<(Option<String>, Option<String>)> = c
                        .query_row(
                            &format!("SELECT from_space, from_uid FROM {table} WHERE id = ?1"),
                            params![id],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    if let Some(Some(came_from)) = from.map(|(space, uid)| claim_link(space, uid)) {
                        found.insert(
                            *index,
                            Origin {
                                came_from,
                                source: None,
                            },
                        );
                    }
                }
            }
        }
        Ok(())
    })?;

    let mut by_scope: HashMap<Option<String>, Vec<Pending>> = HashMap::new();
    for entry in pending {
        by_scope.entry(entry.1.clone()).or_default().push(entry);
    }
    for (scope, entries) in by_scope {
        let space = db.with_conn(|c| wire_space(c, scope.as_deref()))?;
        let link = |uid: &str| Link {
            space: space.clone(),
            uid: uid.to_string(),
        };
        let Some(im) = sources.get(scope.as_deref()) else {
            let gone = db.with_conn(|c| source_gone(c, scope.as_deref()))?;
            for (index, _, uid, _) in entries {
                if gone {
                    let origin = Origin {
                        came_from: link(&uid),
                        source: None,
                    };
                    found.insert(index, origin);
                } else {
                    skip.insert(index);
                }
            }
            continue;
        };
        let uids: Vec<&str> = entries.iter().map(|(_, _, uid, _)| uid.as_str()).collect();
        let mut existing = fetch_existing(im, &uids, Existing::Revision).await?;
        let gone: Vec<&str> = uids
            .into_iter()
            .filter(|uid| !existing.contains_key(*uid))
            .collect();
        existing.extend(stand_ins(im, &gone).await?);
        for (index, _, uid, seen) in entries {
            match existing.remove(&uid) {
                None => {
                    skip.insert(index);
                }
                // Not yet confirmed by the item itself, see `claim`.
                Some(_) if seen.is_none() => {
                    skip.insert(index);
                }
                // Deleted by a revision that does not read, and no item of
                // the spaces this sync pulled came from it to meet this move
                // (`claim::pending_source`). Nothing is left to delete: the
                // move goes up as a new item that came from it. Only once a
                // sync that began after the delete was seen has pulled every
                // space: the list of spaces this one pulled may predate the
                // item the delete went with.
                Some(item)
                    if item.is_deleted()
                        && sources.pulled_all
                        && db.with_conn(|c| {
                            quarantine::unreadable_delete_seen_before(
                                c,
                                scope.as_deref(),
                                &uid,
                                sources.started_at,
                            )
                        })? =>
                {
                    found.insert(
                        index,
                        Origin {
                            came_from: link(&uid),
                            source: None,
                        },
                    );
                }
                Some(item)
                    if item.is_deleted()
                        || (unseen(seen.as_deref(), &item) && !is_stand_in(&item)) =>
                {
                    log::info!(
                        "[sync] {kind} item {uid} changed before its move went up; next sync"
                    );
                    skip.insert(index);
                }
                Some(item) => {
                    found.insert(
                        index,
                        Origin {
                            came_from: link(&uid),
                            source: Some((scope.clone(), item)),
                        },
                    );
                }
            }
        }
    }
    Ok((found, skip))
}

/// Items for `gone`, which a server restored from an older backup lacks and
/// rows are about to move from. The delete that goes up with a move tells the
/// other devices that still have the row there where it went, and the server
/// takes one only for an item it has. So one goes up first, of a type that
/// devices pass over (`later_kinds`), and stays for the next sync when the
/// move does not get through. When another device put the item up meanwhile,
/// the move waits for the next sync.
#[maybe_async::maybe_async]
async fn stand_ins(im: &ItemManager, gone: &[&str]) -> AppResult<HashMap<String, Item>> {
    let meta = ItemMeta {
        item_type: Some(ITEM_TYPE_STAND_IN.to_string()),
        ..ItemMeta::default()
    };
    let mut up = HashMap::new();
    for part in gone.chunks(EXISTING_BATCH) {
        let items = part
            .iter()
            .map(|uid| create_revision(im, Some(&uid.to_string()), &meta, &[], "stand-in"))
            .collect::<AppResult<Vec<Item>>>()?;
        match request(im, &items.iter().collect::<Vec<_>>(), &[]).await {
            Ok(()) => up.extend(items.into_iter().map(|item| (item.uid().to_string(), item))),
            Err(EtebaseError::Conflict(e)) => {
                log::info!("[sync] items to move went up meanwhile; next sync: {e}");
            }
            Err(e) => return Err(crate::error::from_server("put items up to move", e)),
        }
    }
    Ok(up)
}

fn is_stand_in(item: &Item) -> bool {
    ItemMeta::of(item).item_type.as_deref() == Some(ITEM_TYPE_STAND_IN)
}

fn claim_link(space: Option<String>, uid: Option<String>) -> Option<Link> {
    Some(Link {
        space: space?,
        uid: uid?,
    })
}

/// Whether the shared folder `scope` is gone from this device: no row is in
/// it any more. The vault never is.
fn source_gone(conn: &Connection, scope: Option<&str>) -> AppResult<bool> {
    let Some(scope) = scope else {
        return Ok(false);
    };
    Ok(!conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM collections WHERE space_id = ?1)
             OR EXISTS(SELECT 1 FROM notes WHERE space_id = ?1)",
        params![scope],
        |r| r.get(0),
    )?)
}

/// Put a new revision's metadata on `item`, which becomes `bytes`.
fn put_revision(item: &mut Item, meta: &ItemMeta, bytes: &[u8], what: &str) -> AppResult<()> {
    meta.set_on(item)?;
    item.set_content(bytes)
        .map_err(|e| AppError::InvalidArg(format!("set_content {what}: {e}")))
}

/// Create the item a row goes up as for the first time, under the uid
/// `named` when [`first_uploads`] gave it one.
fn create_revision(
    im: &ItemManager,
    named: Option<&String>,
    meta: &ItemMeta,
    bytes: &[u8],
    what: &str,
) -> AppResult<Item> {
    let blank = ItemMetadata::new();
    let mut item = match named {
        Some(uid) => im.create_with_uid(uid, &blank, bytes),
        None => im.create(&blank, bytes),
    }
    .map_err(|e| AppError::InvalidArg(format!("create {what} item: {e}")))?;
    meta.set_on(&mut item)?;
    Ok(item)
}

/// The new item `created` for a row whose move starts at `origin`: the
/// item it leaves, deleted, and saying where the row went.
fn deletion_for(
    origin: &mut Origin,
    created: &Item,
    target_space: &str,
    order: MoveKey,
    row: &str,
) -> AppResult<()> {
    let Some((_, item)) = origin.source.as_mut() else {
        return Ok(());
    };
    let item_type = ItemMeta::of(created).item_type.unwrap_or_default();
    let mut meta = ItemMeta::for_delete(item, &item_type);
    meta.mtime = Some(now_unix_ms());
    meta.moved_to = Some(Link {
        space: target_space.to_string(),
        uid: created.uid().to_string(),
    });
    meta.order = Some(order);
    meta.row = Some(row.to_string());
    meta.set_on(item)?;
    item.delete()
        .map_err(|e| AppError::InvalidArg(format!("mark moved {}: {e}", item.uid())))
}

/// Send `items`, with the deletes the moves among them finish, as
/// [`commit`] does. `went_up` gets each part with the index of the row each
/// item is.
#[maybe_async::maybe_async]
async fn send(
    db: &Db,
    im: &ItemManager,
    items: Vec<(usize, Item)>,
    origins: &HashMap<usize, Origin>,
    batch: Batch,
    room: &mut Room,
    mut went_up: impl FnMut(&[(usize, &Item)]) -> AppResult<()>,
) -> AppResult<Committed> {
    let (indices, items): (Vec<usize>, Vec<Item>) = items.into_iter().unzip();
    let mut sources: Vec<Option<(String, &Item)>> = Vec::with_capacity(items.len());
    for index in &indices {
        sources.push(match origins.get(index).and_then(|o| o.source.as_ref()) {
            Some((scope, item)) => Some((db.with_conn(|c| wire_space(c, scope.as_deref()))?, item)),
            None => None,
        });
    }
    let moves: Vec<Option<(&str, &Item)>> = sources
        .iter()
        .map(|source| source.as_ref().map(|(space, item)| (space.as_str(), *item)))
        .collect();
    let committed = commit(im, &items, &moves, "transaction", batch, room, |part| {
        let part: Vec<(usize, &Item)> = part.iter().map(|&i| (indices[i], &items[i])).collect();
        went_up(&part)
    })
    .await;
    Ok(committed)
}

/// A row went up as a new item: what its move left behind is done, and
/// the item came from `came_from` for good.
fn moved_up(conn: &Connection, table: &str, id: &str, came_from: Option<&Link>) -> AppResult<()> {
    let kind = if table == "notes" { "note" } else { "folder" };
    // Only the item this move left. One the row left since, moved again
    // while this went up, is the next move's to delete.
    if let Some(came_from) = came_from {
        conn.prepare_cached(
            "DELETE FROM sync_items
              WHERE kind = ?1 AND row_id = ?2 AND uid = ?3 AND state = 'retiring'
                AND deleted_at IS NULL",
        )?
        .execute(params![kind, id, came_from.uid])?;
    }
    conn.prepare_cached(&format!(
        "UPDATE {table} SET from_space = ?2, from_uid = ?3
          WHERE id = ?1 AND (from_space IS NOT ?2 OR from_uid IS NOT ?3)"
    ))?
    .execute(params![
        id,
        came_from.map(|link| &link.space),
        came_from.map(|link| &link.uid)
    ])?;
    Ok(())
}

#[maybe_async::maybe_async]
pub(super) async fn push_folders(
    db: &Db,
    im: &ItemManager,
    delta: &mut SyncDelta,
    scope: Option<&str>,
    sources: &Sources<'_>,
) -> AppResult<bool> {
    for _ in 0..PASSES {
        if folders_pass(db, im, delta, scope, sources).await? == Pass::Done {
            drain_retiring(db, im, "folder", scope, &mut delta.room).await?;
            return Ok(true);
        }
    }
    passes_spent("folders", scope);
    drain_retiring(db, im, "folder", scope, &mut delta.room).await?;
    Ok(false)
}

#[maybe_async::maybe_async]
async fn folders_pass(
    db: &Db,
    im: &ItemManager,
    delta: &mut SyncDelta,
    scope: Option<&str>,
    sources: &Sources<'_>,
) -> AppResult<Pass> {
    let rows = load_unpushed_folders(db, scope)?;
    let mut existing = fetch_existing(
        im,
        &uids_on_server(rows.iter().map(|row| &row.etebase_uid)),
        Existing::Revision,
    )
    .await?;
    let unseen = pull_unseen(db, im, ItemKind::Folder, scope, &existing, delta).await?;
    if unseen.applied {
        return Ok(Pass::Again);
    }
    let rows = unseen.keep(rows, |row| row.etebase_uid.as_deref());
    if rows.is_empty() {
        return Ok(Pass::Done);
    }
    let lost = rows
        .iter()
        .map(|row| (row.id.as_str(), row.etebase_uid.as_deref()));
    let lost = without_item(lost, &existing);
    if !lost.is_empty() && send_along(db, im, "collections", scope, &lost).await? {
        return Ok(Pass::Again);
    }
    let target_space = db.with_conn(|c| wire_space(c, scope))?;
    let new: Vec<(usize, &str)> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.etebase_uid.is_none())
        .map(|(index, row)| (index, row.id.as_str()))
        .collect();
    let (mut origins, mut skip) = origins(db, sources, "collections", &new).await?;
    // The folders in one that waits wait with it. A folder comes after the
    // ones above it (`load_unpushed_folders`).
    let mut waiting: HashSet<&str> = skip.iter().map(|&i| rows[i].id.as_str()).collect();
    for (index, row) in rows.iter().enumerate() {
        let parent = row.parent_collection_id.as_deref();
        if parent.is_some_and(|parent| waiting.contains(parent)) {
            waiting.insert(&row.id);
            skip.insert(index);
        }
    }

    let mut prepared: Vec<(usize, Item)> = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        if skip.contains(&index) {
            continue;
        }
        let came_from = origins
            .get(&index)
            .map(|o| o.came_from.clone())
            .or_else(|| row.came_from.clone());
        let payload = FolderPayload {
            id: row.id.clone(),
            parent_folder_id: row.parent_collection_id.clone(),
            name: row.name.clone(),
            position: row.position,
            created: row.created,
            modified: row.modified,
            trashed_at: row.trashed_at,
            order: row.order,
            came_from: came_from.clone(),
            unknown: row.unknown.clone(),
        };
        let bytes = rmp_serde::to_vec_named(&payload)
            .map_err(|e| AppError::InvalidArg(format!("encode folder: {e}")))?;
        let item = if let Some(mut existing) = known(&mut existing, row.etebase_uid.as_ref()) {
            let meta = ItemMeta::revision(ITEM_TYPE_FOLDER, &row.name, came_from, Some(&existing));
            put_revision(&mut existing, &meta, &bytes, "folder")?;
            existing
        } else {
            let left = origins.get(&index).and_then(|o| o.source.as_ref());
            let meta = ItemMeta::revision(
                ITEM_TYPE_FOLDER,
                &row.name,
                came_from,
                left.map(|(_, item)| item),
            );
            create_revision(im, row.etebase_uid.as_ref(), &meta, &bytes, "folder")?
        };
        if let Some(origin) = origins.get_mut(&index) {
            deletion_for(origin, &item, &target_space, row.order, &row.id)?;
        }
        prepared.push((index, item));
    }

    let pushed = &mut delta.report.folders_pushed;
    let room = &mut delta.room;
    let went_up = |part: &[(usize, &Item)]| {
        db.with_conn_mut(|c| {
            let tx = c.transaction()?;
            for (index, item) in part {
                let row = &rows[*index];
                acknowledge_push(
                    &tx,
                    PushReceipt {
                        kind: PushedKind::Folder,
                        id: &row.id,
                        rev: row.rev,
                        previous_uid: row.etebase_uid.as_deref(),
                        scope,
                        uid: item.uid(),
                        etag: item.etag(),
                        new_tags_state: None,
                    },
                )?;
                if row.etebase_uid.is_none() {
                    let came_from = origins.get(index).map(|o| &o.came_from);
                    moved_up(&tx, "collections", &row.id, came_from)?;
                }
            }
            tx.commit()?;
            Ok(())
        })?;
        *pushed += part.len();
        Ok(())
    };
    let committed = send(db, im, prepared, &origins, Batch::Whole, room, went_up).await?;
    delta.report.conflicts_resolved += usize::from(committed.moves_wait);
    // A folder that cannot go up stops its space's push: no note may go up
    // before its folder.
    if let Some(err) = committed.failed.or(committed.too_large) {
        return Err(err);
    }
    Ok(if committed.held {
        Pass::Again
    } else {
        Pass::Done
    })
}

#[maybe_async::maybe_async]
pub(super) async fn push_notes(
    db: &Db,
    im: &ItemManager,
    delta: &mut SyncDelta,
    scope: Option<&str>,
    sources: &Sources<'_>,
    seal: Option<&room_keys::Seal>,
) -> AppResult<bool> {
    for _ in 0..PASSES {
        if notes_pass(db, im, delta, scope, sources, seal).await? == Pass::Done {
            drain_retiring(db, im, "note", scope, &mut delta.room).await?;
            return Ok(true);
        }
    }
    passes_spent("notes", scope);
    drain_retiring(db, im, "note", scope, &mut delta.room).await?;
    Ok(false)
}

#[maybe_async::maybe_async]
async fn notes_pass(
    db: &Db,
    im: &ItemManager,
    delta: &mut SyncDelta,
    scope: Option<&str>,
    sources: &Sources<'_>,
    seal: Option<&room_keys::Seal>,
) -> AppResult<Pass> {
    let rows = load_unpushed_notes(db, scope)?;
    if rows.is_empty() {
        return Ok(Pass::Done);
    }
    let mut existing = fetch_existing(
        im,
        &uids_on_server(rows.iter().map(|row| &row.etebase_uid)),
        Existing::Revision,
    )
    .await?;
    // The revision is enough when the key learned from that exact revision
    // is still here. Prefer this sync's pull, then the sealed cache. A miss
    // fetches the content as before; a stale key must never be pushed over
    // a newer one. The transaction's etag handles changes after this read.
    let room_keys = &delta.room_keys;
    let mut cached = db.with_conn(|conn| {
        let mut cached = HashMap::new();
        for row in &rows {
            let Some(item) = row.etebase_uid.as_ref().and_then(|uid| existing.get(uid)) else {
                continue;
            };
            if item.is_deleted() {
                continue;
            }
            let key = match room_keys.for_revision(&row.id, item.uid(), item.etag()) {
                Some(key) => Some(key.to_vec()),
                None => match seal {
                    Some(seal) => {
                        room_keys::load_revision(conn, seal, &row.id, item.uid(), item.etag())?
                    }
                    None => None,
                },
            };
            if let Some(key) = key {
                cached.insert(item.uid().to_string(), key);
            }
        }
        Ok(cached)
    })?;
    let missing: Vec<&str> = existing
        .values()
        .filter(|item| !item.is_deleted() && !cached.contains_key(item.uid()))
        .map(Item::uid)
        .collect();
    let fetched = fetch_existing(im, &missing, Existing::Content).await?;
    existing.extend(fetched);
    // After every fetch: a revision put up between two of them is taken in
    // too, before anything is built on it.
    let unseen = pull_unseen(db, im, ItemKind::Note, scope, &existing, delta).await?;
    if unseen.applied {
        return Ok(Pass::Again);
    }
    delta.waiting_notes.extend(
        rows.iter()
            .filter(|row| unseen.waits(row.etebase_uid.as_deref()))
            .map(|row| row.id.clone()),
    );
    let rows = unseen.keep(rows, |row| row.etebase_uid.as_deref());
    if rows.is_empty() {
        return Ok(Pass::Done);
    }
    let lost = rows
        .iter()
        .map(|row| (row.id.as_str(), row.etebase_uid.as_deref()));
    let lost = without_item(lost, &existing);
    if !lost.is_empty() && send_along(db, im, "notes", scope, &lost).await? {
        push_folders(db, im, delta, scope, sources).await?;
        return Ok(Pass::Again);
    }
    let target_space = db.with_conn(|c| wire_space(c, scope))?;
    let new: Vec<(usize, &str)> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.etebase_uid.is_none())
        .map(|(index, row)| (index, row.id.as_str()))
        .collect();
    let (mut origins, mut skip) = origins(db, sources, "notes", &new).await?;
    // A conflict copy that is no move goes up under a name: every device that
    // made the same copy names the same item (`claim::keep_copy`).
    let copies: Vec<(usize, &str)> = new
        .iter()
        .copied()
        .filter(|(index, id)| {
            !origins.contains_key(index)
                && !skip.contains(index)
                && rows[*index].came_from.is_none()
                && mindstream_storage_core::notes::is_copy_id(id)
        })
        .collect();
    let (_, named) = first_uploads(im, "note", copies.clone(), |(_, id)| (*id, None)).await?;
    // The rest another device put up first: the next pull brings them.
    skip.extend(
        copies
            .iter()
            .filter(|(_, id)| !named.contains_key(*id))
            .map(|(index, _)| *index),
    );
    let mut prepared: Vec<(usize, Item)> = Vec::with_capacity(rows.len());
    // The key each note goes up with: carried over, or made here for a note
    // that is new to the server.
    let mut keys: HashMap<usize, Vec<u8>> = HashMap::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        if skip.contains(&index) {
            continue;
        }
        let existing_item = known(&mut existing, row.etebase_uid.as_ref());
        let key_for_payload = existing_item
            .as_ref()
            .and_then(|existing| {
                cached.remove(existing.uid()).or_else(|| {
                    if existing.is_deleted() || existing.is_missing_content() {
                        return None;
                    }
                    existing
                        .content()
                        .ok()
                        .and_then(|raw| rmp_serde::from_slice::<NotePayload>(&raw).ok())
                        .map(|p| p.crypto_key)
                        .filter(|k| !k.is_empty())
                })
            })
            .unwrap_or_else(|| randombytes(32));

        let came_from = origins
            .get(&index)
            .map(|o| o.came_from.clone())
            .or_else(|| row.came_from.clone());
        let payload = NotePayload {
            id: row.id.clone(),
            parent_folder_id: row.parent_collection_id.clone(),
            title: row.title.clone(),
            position: row.position,
            created: row.created,
            modified: row.modified,
            tags_state: row.tags_state.clone(),
            plugin_data_state: row.plugin_data_state.clone(),
            trashed_at: row.trashed_at,
            yrs_state: row.yrs_state.clone(),
            body: row.body.clone(),
            crypto_key: key_for_payload.clone(),
            note_kind: row.note_kind.clone(),
            payload_schema: row.payload_schema,
            order: row.order,
            came_from: came_from.clone(),
            unknown: row.unknown.clone(),
        };
        let bytes = rmp_serde::to_vec_named(&payload)
            .map_err(|e| AppError::InvalidArg(format!("encode note: {e}")))?;
        let item = if let Some(mut existing) = existing_item {
            let meta = ItemMeta::revision(ITEM_TYPE_NOTE, &row.title, came_from, Some(&existing));
            put_revision(&mut existing, &meta, &bytes, "note")?;
            existing
        } else {
            let left = origins.get(&index).and_then(|o| o.source.as_ref());
            let meta = ItemMeta::revision(
                ITEM_TYPE_NOTE,
                &row.title,
                came_from,
                left.map(|(_, item)| item),
            );
            create_revision(
                im,
                row.etebase_uid.as_ref().or_else(|| named.get(&row.id)),
                &meta,
                &bytes,
                "note",
            )?
        };
        if let Some(origin) = origins.get_mut(&index) {
            deletion_for(origin, &item, &target_space, row.order, &row.id)?;
        }
        prepared.push((index, item));
        keys.insert(index, key_for_payload);
    }

    let pushed = &mut delta.report.notes_pushed;
    let learned = &mut delta.room_keys;
    let went_up = |part: &[(usize, &Item)]| {
        // Only now are these the keys the server has. A push that was
        // refused made keys nobody will ever see. They are kept along with
        // the acknowledgement: without its key, a note is pulled back
        // (`pull::holds`), and so would be all of an upload that was cut off.
        let mut kept = room_keys::Learned::default();
        for (index, item) in part {
            if let Some(key) = keys.get(index) {
                kept.note(&rows[*index].id, key, item.uid(), item.etag());
            }
        }
        db.with_conn_mut(|c| {
            let tx = c.transaction()?;
            if let Some(seal) = seal {
                kept.store(&tx, seal)?;
            }
            for (index, item) in part {
                let row = &rows[*index];
                acknowledge_push(
                    &tx,
                    PushReceipt {
                        kind: PushedKind::Note,
                        id: &row.id,
                        rev: row.rev,
                        previous_uid: row.etebase_uid.as_deref(),
                        scope,
                        uid: item.uid(),
                        etag: item.etag(),
                        new_tags_state: row.new_tags_state(),
                    },
                )?;
                if row.etebase_uid.is_none() {
                    let came_from = origins.get(index).map(|o| &o.came_from);
                    moved_up(&tx, "notes", &row.id, came_from)?;
                }
            }
            tx.commit()?;
            Ok(())
        })?;
        learned.pushed(kept, seal.is_some());
        *pushed += part.len();
        Ok(())
    };
    let committed = send(
        db,
        im,
        prepared,
        &origins,
        Batch::Split,
        &mut delta.room,
        went_up,
    )
    .await?;
    delta.report.conflicts_resolved += usize::from(committed.moves_wait);
    finish(committed, &mut delta.room)
}

/// Upload the asset rows that changed to the assets Etebase collection.
///
/// Mirrors push_notes but simpler: no key/encryption metadata to roll
/// over (Etebase's per-collection key handles E2EE itself). After
/// the batch transaction each row is acknowledged with its item.
///
/// Drains the assets' queued deletes at the end: an asset is retired when
/// nothing shows it any more.
#[maybe_async::maybe_async]
pub(super) async fn push_assets(
    db: &Db,
    im: &ItemManager,
    delta: &mut SyncDelta,
    scope: Option<&str>,
) -> AppResult<bool> {
    for _ in 0..PASSES {
        if assets_pass(db, im, delta, scope).await? == Pass::Done {
            drain_retiring(db, im, "asset", scope, &mut delta.room).await?;
            return Ok(true);
        }
    }
    passes_spent("attachments", scope);
    drain_retiring(db, im, "asset", scope, &mut delta.room).await?;
    Ok(false)
}

#[maybe_async::maybe_async]
async fn assets_pass(
    db: &Db,
    im: &ItemManager,
    delta: &mut SyncDelta,
    scope: Option<&str>,
) -> AppResult<Pass> {
    let mut rows = load_unpushed_assets(db, scope)?;
    // Another device would pass over an attachment whose note it does not
    // have, and not ask for it again once the note is back.
    rows.retain(|row| !delta.waiting_notes.contains(&row.owning_note_id));
    let (rows, named) = first_uploads(im, "asset", rows, |row| {
        (row.id.as_str(), row.etebase_uid.as_deref())
    })
    .await?;
    if rows.is_empty() {
        return Ok(Pass::Done);
    }

    // The revision alone: an attachment's old bytes are of no use to the
    // push that replaces them.
    let mut existing = fetch_existing(
        im,
        &uids_on_server(rows.iter().map(|row| &row.etebase_uid)),
        Existing::Revision,
    )
    .await?;
    let unseen = pull_unseen(db, im, ItemKind::Asset, scope, &existing, delta).await?;
    if unseen.applied {
        return Ok(Pass::Again);
    }
    let rows = unseen.keep(rows, |row| row.etebase_uid.as_deref());
    if rows.is_empty() {
        return Ok(Pass::Done);
    }

    // The bytes are read a part at a time. All of what a first upload sends
    // would not fit in a phone's memory.
    let loads = rows.iter().map(|row| (1, row.weight));
    let mut pass = Pass::Done;
    for part in parts(loads, ASSETS_READ) {
        let mut items: Vec<(&UnpushedAsset, Item)> = Vec::with_capacity(part.len());
        for row in part.iter().map(|&i| &rows[i]) {
            // Changed or gone since the rows were read: the next sync's.
            let Some(content) = load_asset_bytes(db, scope, &row.id, row.rev)? else {
                continue;
            };
            let payload = AssetPayload {
                id: row.id.clone(),
                owning_note_id: row.owning_note_id.clone(),
                mime_type: row.mime_type.clone(),
                bytes: content,
                size: row.size,
                created: row.created,
                modified: row.modified,
                unknown: row.unknown.clone(),
            };
            let bytes = rmp_serde::to_vec_named(&payload)
                .map_err(|e| AppError::InvalidArg(format!("encode asset: {e}")))?;
            // Asset items don't have a human-facing name; use the id (matches
            // the URL drawing records can carry) so the server-side metadata is
            // at least debuggable.
            let item = if let Some(mut existing) = known(&mut existing, row.etebase_uid.as_ref()) {
                let meta = ItemMeta::revision(ITEM_TYPE_ASSET, &row.id, None, Some(&existing));
                put_revision(&mut existing, &meta, &bytes, "asset")?;
                existing
            } else {
                let meta = ItemMeta::revision(ITEM_TYPE_ASSET, &row.id, None, None);
                create_revision(
                    im,
                    row.etebase_uid.as_ref().or_else(|| named.get(&row.id)),
                    &meta,
                    &bytes,
                    "asset",
                )?
            };
            items.push((row, item));
        }
        let (rows, items): (Vec<&UnpushedAsset>, Vec<Item>) = items.into_iter().unzip();
        // An attachment another device put up first under the same name is held
        // too. The next pass leaves it to the pull (`first_uploads`).
        let pushed = &mut delta.report.assets_pushed;
        let committed = commit(
            im,
            &items,
            &[],
            "transaction assets",
            Batch::Split,
            &mut delta.room,
            |part| {
                let receipts = part.iter().map(|&i| PushReceipt {
                    kind: PushedKind::Asset,
                    id: &rows[i].id,
                    rev: rows[i].rev,
                    previous_uid: rows[i].etebase_uid.as_deref(),
                    scope,
                    uid: items[i].uid(),
                    etag: items[i].etag(),
                    new_tags_state: None,
                });
                acknowledge_all(db, receipts)?;
                *pushed += part.len();
                Ok(())
            },
        )
        .await;
        if finish(committed, &mut delta.room)? == Pass::Again {
            pass = Pass::Again;
        }
    }
    Ok(pass)
}

/// Push changed signatures as per-signature items, then drain the queued
/// signature deletes. Mirrors `push_assets`.
#[maybe_async::maybe_async]
pub(super) async fn push_signatures(
    db: &Db,
    im: &ItemManager,
    delta: &mut SyncDelta,
) -> AppResult<bool> {
    for _ in 0..PASSES {
        if signatures_pass(db, im, delta).await? == Pass::Done {
            drain_retiring(db, im, "signature", None, &mut delta.room).await?;
            return Ok(true);
        }
    }
    passes_spent("signatures", None);
    drain_retiring(db, im, "signature", None, &mut delta.room).await?;
    Ok(false)
}

#[maybe_async::maybe_async]
async fn signatures_pass(db: &Db, im: &ItemManager, delta: &mut SyncDelta) -> AppResult<Pass> {
    let rows = load_unpushed_signatures(db)?;
    if rows.is_empty() {
        return Ok(Pass::Done);
    }

    let mut existing = fetch_existing(
        im,
        &uids_on_server(rows.iter().map(|row| &row.etebase_uid)),
        Existing::Revision,
    )
    .await?;
    let unseen = pull_unseen(db, im, ItemKind::Signature, None, &existing, delta).await?;
    if unseen.applied {
        return Ok(Pass::Again);
    }
    let rows = unseen.keep(rows, |row| row.etebase_uid.as_deref());
    if rows.is_empty() {
        return Ok(Pass::Done);
    }

    let mut prepared: Vec<(Item, String)> = Vec::with_capacity(rows.len());
    for row in &rows {
        let payload = SignaturePayload {
            id: row.id.clone(),
            data: row.data.clone(),
            created: row.created,
            modified: row.modified,
            unknown: row.unknown.clone(),
        };
        let bytes = rmp_serde::to_vec_named(&payload)
            .map_err(|e| AppError::InvalidArg(format!("encode signature: {e}")))?;
        let item = if let Some(mut existing) = known(&mut existing, row.etebase_uid.as_ref()) {
            let meta = ItemMeta::revision(ITEM_TYPE_SIGNATURE, &row.id, None, Some(&existing));
            put_revision(&mut existing, &meta, &bytes, "signature")?;
            existing
        } else {
            let meta = ItemMeta::revision(ITEM_TYPE_SIGNATURE, &row.id, None, None);
            create_revision(im, row.etebase_uid.as_ref(), &meta, &bytes, "signature")?
        };
        prepared.push((item, row.id.clone()));
    }

    let items: Vec<Item> = prepared.into_iter().map(|(i, _)| i).collect();
    let pushed = &mut delta.report.signatures_pushed;
    let committed = commit(
        im,
        &items,
        &[],
        "transaction signatures",
        Batch::Split,
        &mut delta.room,
        |part| {
            let receipts = part.iter().map(|&i| PushReceipt {
                kind: PushedKind::Signature,
                id: &rows[i].id,
                rev: rows[i].rev,
                previous_uid: rows[i].etebase_uid.as_deref(),
                scope: None,
                uid: items[i].uid(),
                etag: items[i].etag(),
                new_tags_state: None,
            });
            acknowledge_all(db, receipts)?;
            *pushed += part.len();
            Ok(())
        },
    )
    .await;
    finish(committed, &mut delta.room)
}

/// Push new favourites as items of the vault, then drain the queued
/// deletes of unmarked ones. A favourite never changes once up: unmarking
/// deletes it, and marking again makes a new one.
#[maybe_async::maybe_async]
pub(super) async fn push_favourites(
    db: &Db,
    im: &ItemManager,
    delta: &mut SyncDelta,
) -> AppResult<bool> {
    // Also queued since the early delete phase: a note marked again names
    // its next item only once the old one is deleted.
    drain_retiring(db, im, "favourite", None, &mut delta.room).await?;
    for _ in 0..PASSES {
        if favourites_pass(db, im, delta).await? == Pass::Done {
            drain_retiring(db, im, "favourite", None, &mut delta.room).await?;
            return Ok(true);
        }
    }
    passes_spent("favourites", None);
    drain_retiring(db, im, "favourite", None, &mut delta.room).await?;
    Ok(false)
}

#[maybe_async::maybe_async]
async fn favourites_pass(db: &Db, im: &ItemManager, delta: &mut SyncDelta) -> AppResult<Pass> {
    let rows = load_unpushed_favourites(db)?;
    let (rows, named) = first_uploads(im, "favourite", rows, |row| {
        (row.id.as_str(), row.etebase_uid.as_deref())
    })
    .await?;
    if rows.is_empty() {
        return Ok(Pass::Done);
    }
    let mut existing = fetch_existing(
        im,
        &uids_on_server(rows.iter().map(|row| &row.etebase_uid)),
        Existing::Revision,
    )
    .await?;
    let unseen = pull_unseen(db, im, ItemKind::Favourite, None, &existing, delta).await?;
    if unseen.applied {
        return Ok(Pass::Again);
    }
    let rows = unseen.keep(rows, |row| row.etebase_uid.as_deref());
    if rows.is_empty() {
        return Ok(Pass::Done);
    }
    let mut items: Vec<Item> = Vec::with_capacity(rows.len());
    for row in &rows {
        let payload = FavouritePayload {
            id: row.id.clone(),
            created: row.created,
            unknown: row.unknown.clone(),
        };
        let bytes = rmp_serde::to_vec_named(&payload)
            .map_err(|e| AppError::InvalidArg(format!("encode favourite: {e}")))?;
        let item = if let Some(mut existing) = known(&mut existing, row.etebase_uid.as_ref()) {
            let meta = ItemMeta::revision(ITEM_TYPE_FAVOURITE, &row.id, None, Some(&existing));
            put_revision(&mut existing, &meta, &bytes, "favourite")?;
            existing
        } else {
            let meta = ItemMeta::revision(ITEM_TYPE_FAVOURITE, &row.id, None, None);
            create_revision(
                im,
                row.etebase_uid.as_ref().or_else(|| named.get(&row.id)),
                &meta,
                &bytes,
                "favourite",
            )?
        };
        items.push(item);
    }

    let pushed = &mut delta.report.favourites_pushed;
    let committed = commit(
        im,
        &items,
        &[],
        "transaction favourites",
        Batch::Split,
        &mut delta.room,
        |part| {
            let receipts = part.iter().map(|&i| PushReceipt {
                kind: PushedKind::Favourite,
                id: &rows[i].id,
                rev: rows[i].rev,
                previous_uid: rows[i].etebase_uid.as_deref(),
                scope: None,
                uid: items[i].uid(),
                etag: items[i].etag(),
                new_tags_state: None,
            });
            acknowledge_all(db, receipts)?;
            *pushed += part.len();
            Ok(())
        },
    )
    .await;
    finish(committed, &mut delta.room)
}

/// Drain queued deletes for `kind` against the collection `im` is bound to.
/// `scope` selects which items belong here: `None` = the vault's
/// collection, `Some(id)` = that shared folder's collection.
#[maybe_async::maybe_async]
pub(super) async fn drain_retiring(
    db: &Db,
    im: &ItemManager,
    kind: &str,
    scope: Option<&str>,
    room: &mut Room,
) -> AppResult<()> {
    drain_retiring_absorbing(db, im, kind, scope, None, room).await
}

/// A queued delete whose item the server has in a revision this device
/// never merged. `seen` is the revision it had when it queued the delete;
/// one queued before revisions were recorded has none and is trusted.
fn unseen(seen: Option<&str>, item: &Item) -> bool {
    !item.is_deleted() && seen.is_some_and(|seen| seen != item.etag())
}

/// [`drain_retiring`], and where a note this device moved out of the space
/// has a revision it never merged, that content is taken into the moved row
/// first. `absorbed` gets those notes' ids so open editors hear of them.
/// Without it such a delete waits for a sync that can tell them.
///
/// A delete that meets a revision put up after its fetch goes again in the
/// next pass, which sees that revision. Past the last, it waits for the
/// next sync, as a push does.
#[maybe_async::maybe_async]
pub(super) async fn drain_retiring_absorbing(
    db: &Db,
    im: &ItemManager,
    kind: &str,
    scope: Option<&str>,
    mut absorbed: Option<&mut Vec<String>>,
    room: &mut Room,
) -> AppResult<()> {
    for _ in 0..PASSES {
        if drain_pass(db, im, kind, scope, absorbed.as_deref_mut(), room).await? == Pass::Done {
            return Ok(());
        }
    }
    passes_spent(&format!("deletes of {kind}s"), scope);
    Ok(())
}

#[maybe_async::maybe_async]
async fn drain_pass(
    db: &Db,
    im: &ItemManager,
    kind: &str,
    scope: Option<&str>,
    absorbed: Option<&mut Vec<String>>,
    room: &mut Room,
) -> AppResult<Pass> {
    type Queued = (String, Option<String>, Option<String>, Option<i64>);
    let queued: Vec<Queued> = db.with_conn(|c| {
        // The first half of a move goes up with the second, see `send`.
        let mut stmt = c.prepare(&format!(
            "SELECT uid, etag, row_id, deleted_at FROM sync_items t
             WHERE kind = ?1 AND space_id = ?2 AND state = 'retiring'
               AND NOT (deleted_at IS NULL AND (
                   EXISTS(SELECT 1 FROM notes r
                           WHERE t.kind = 'note' AND r.id = t.row_id AND NOT {}
                             AND r.space_id != t.space_id)
                OR EXISTS(SELECT 1 FROM collections r
                           WHERE t.kind = 'folder' AND r.id = t.row_id AND NOT {}
                             AND r.space_id != t.space_id)))
               -- A note that shows the attachment may be about to come back.
               AND NOT (t.kind = 'asset' AND EXISTS(
                   SELECT 1 FROM spaces s WHERE s.id = t.space_id AND s.read_again > 0))",
            has_live_sql("note", "r.id"),
            has_live_sql("folder", "r.id")
        ))?;
        let rows = stmt.query_map(params![kind, spaces::id(scope)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })?;
    if queued.is_empty() {
        return Ok(Pass::Done);
    }

    // Deleting an item takes its revision and none of its content.
    let named: Vec<&str> = queued.iter().map(|(uid, ..)| uid.as_str()).collect();
    let mut existing = fetch_existing(im, &named, Existing::Revision).await?;

    let changed: Vec<&str> = queued
        .iter()
        .filter(|(uid, seen, ..)| {
            kind == "note"
                && existing
                    .get(uid)
                    .is_some_and(|item| unseen(seen.as_deref(), item))
        })
        .map(|(uid, ..)| uid.as_str())
        .collect();
    let mut waiting: Vec<&str> = Vec::new();
    if !changed.is_empty() {
        match absorbed {
            Some(absorbed) => {
                for (uid, item) in fetch_existing(im, &changed, Existing::Content).await? {
                    let payload = item
                        .content()
                        .ok()
                        .and_then(|raw| NotePayload::pulled(&raw).ok());
                    // What does not decode has nothing to take. Neither has
                    // an item that names another note than the one it was:
                    // only the row that left it may take its content.
                    let moved = queued
                        .iter()
                        .find(|(queued_uid, ..)| *queued_uid == uid)
                        .and_then(|(_, _, row_id, _)| row_id.as_deref());
                    if let Some(payload) = payload.filter(|p| Some(p.id.as_str()) == moved) {
                        if db.with_conn(|c| absorb_unseen_note(c, &payload, &uid))? {
                            log::info!(
                                "[sync] note item {uid}: took a revision this device had not seen into the moved note"
                            );
                            absorbed.push(payload.id);
                        }
                    }
                    existing.insert(uid, item);
                }
            }
            None => waiting = changed,
        }
    }

    // Queued deletes of items the server does not have.
    let mut missing: Vec<&str> = Vec::new();
    let mut items: Vec<Item> = Vec::with_capacity(queued.len());
    for (uid, seen, row_id, deleted_at) in &queued {
        if waiting.contains(&uid.as_str()) {
            continue;
        }
        // Gone already, moved by a device that did not know of this delete
        // for good. The next pull sees where to, and which of the two wins.
        if deleted_at.is_some() && existing.get(uid).is_some_and(Item::is_deleted) {
            continue;
        }
        // A note or folder delete that names no revision rests on the word of
        // the item it deletes, which has not come yet (`claim`).
        if seen.is_none() && (kind == "note" || kind == "folder") {
            continue;
        }
        match existing.remove(uid) {
            Some(mut item) => {
                if !item.is_deleted() {
                    let mut meta = ItemMeta::for_delete(&item, item_type_of(kind));
                    // A delete for good says when, as a move would.
                    if let Some(moved_at) = deleted_at {
                        meta.mtime = Some(now_unix_ms());
                        meta.order = Some(MoveKey {
                            moved_at: *moved_at,
                            ..MoveKey::default()
                        });
                        meta.row = row_id.clone();
                    }
                    meta.set_on(&mut item)?;
                    item.delete()
                        .map_err(|e| AppError::InvalidArg(format!("mark deleted {uid}: {e}")))?;
                }
                items.push(item);
            }
            // Nothing there to delete. The queue entry goes all the same.
            None => {
                log::warn!("[sync] delete of {uid}: the server does not have the item");
                missing.push(uid);
            }
        }
    }

    let done = |uids: &[&str]| {
        db.with_conn_mut(|c| {
            let tx = c.transaction()?;
            {
                let mut stmt =
                    tx.prepare("DELETE FROM sync_items WHERE space_id = ?1 AND uid = ?2")?;
                for uid in uids {
                    stmt.execute(params![spaces::id(scope), uid])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    };
    done(&missing)?;
    let doing = format!("transaction delete {kind}s");
    let committed = commit(im, &items, &[], &doing, Batch::Split, room, |part| {
        done(&part.iter().map(|&i| items[i].uid()).collect::<Vec<_>>())
    })
    .await;
    finish(committed, room)
}

/// The item type the rows of `kind` go up as.
fn item_type_of(kind: &str) -> &'static str {
    match kind {
        "note" => ITEM_TYPE_NOTE,
        "folder" => ITEM_TYPE_FOLDER,
        "asset" => ITEM_TYPE_ASSET,
        "favourite" => ITEM_TYPE_FAVOURITE,
        _ => ITEM_TYPE_SIGNATURE,
    }
}

#[derive(Clone, Copy)]
enum PushedKind {
    Folder,
    Note,
    Asset,
    Signature,
    Favourite,
}

struct PushReceipt<'a> {
    kind: PushedKind,
    id: &'a str,
    /// The `rev` the push read. An edit since has a later one and still
    /// needs pushing.
    rev: i64,
    previous_uid: Option<&'a str>,
    scope: Option<&'a str>,
    uid: &'a str,
    etag: &'a str,
    /// The tags state that went up and the row does not have yet.
    new_tags_state: Option<&'a [u8]>,
}

/// Acknowledge what went up as one part, in one commit.
fn acknowledge_all<'a>(db: &Db, receipts: impl Iterator<Item = PushReceipt<'a>>) -> AppResult<()> {
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        for receipt in receipts {
            acknowledge_push(&tx, receipt)?;
        }
        tx.commit()?;
        Ok(())
    })
}

fn acknowledge_push(conn: &Connection, receipt: PushReceipt<'_>) -> AppResult<()> {
    let (table, kind) = match receipt.kind {
        PushedKind::Folder => ("collections", "folder"),
        PushedKind::Note => ("notes", "note"),
        PushedKind::Asset => ("assets", "asset"),
        PushedKind::Signature => ("signatures", "signature"),
        PushedKind::Favourite => ("favourites", "favourite"),
    };
    let space = spaces::id(receipt.scope);
    // What the server had under the item, read or not, is gone.
    quarantine::clear(conn, receipt.scope, receipt.uid)?;
    // Signatures and favourites never leave the vault, and an attachment is
    // a row of each space it is in.
    let row_space: Option<String> = match receipt.kind {
        PushedKind::Signature | PushedKind::Favourite => conn
            .prepare_cached(&format!("SELECT 'vault' FROM {table} WHERE id = ?1"))?
            .query_row(params![receipt.id], |r| r.get(0))
            .optional()?,
        PushedKind::Asset => conn
            .prepare_cached("SELECT space_id FROM assets WHERE space_id = ?1 AND id = ?2")?
            .query_row(params![space, receipt.id], |r| r.get(0))
            .optional()?,
        PushedKind::Folder | PushedKind::Note => conn
            .prepare_cached(&format!("SELECT space_id FROM {table} WHERE id = ?1"))?
            .query_row(params![receipt.id], |r| r.get(0))
            .optional()?,
    };
    let live_uid: Option<String> = if matches!(receipt.kind, PushedKind::Asset) {
        conn.prepare_cached(
            "SELECT uid FROM sync_items
              WHERE kind = 'asset' AND row_id = ?1 AND space_id = ?2 AND state = 'live'",
        )?
        .query_row(params![receipt.id, space], |r| r.get(0))
        .optional()?
    } else {
        sync_items::live_uid(conn, kind, receipt.id)?
    };
    let still_its =
        row_space.as_deref() == Some(space) && live_uid.as_deref() == receipt.previous_uid;
    // A row that went or moved on while this went up keeps nothing of it,
    // and the item is deleted again.
    if !still_its {
        conn.execute(
            "INSERT INTO sync_items (space_id, uid, kind, state, row_id, etag)
             VALUES (?1, ?2, ?3, 'retiring', ?4, ?5)
             ON CONFLICT (space_id, uid) DO NOTHING",
            params![space, receipt.uid, kind, receipt.id, receipt.etag],
        )?;
        return Ok(());
    }
    sync_items::set_live(conn, kind, receipt.id, space, receipt.uid, receipt.etag)?;
    // Built from the row alone, so it holds nothing the row lacks.
    pull::own_push(conn, receipt.scope, receipt.uid)?;
    // SQLite writes a row whole, its text included, when a column grows, and
    // an index when a column of it is set, to the same value too. So a first
    // upload writes a note's other columns only where they change.
    match receipt.kind {
        PushedKind::Signature | PushedKind::Favourite => {}
        PushedKind::Asset => {
            conn.prepare_cached(
                "UPDATE assets SET pushed_rev = MAX(pushed_rev, ?2) WHERE id = ?1 AND space_id = ?3",
            )?
            .execute(params![receipt.id, receipt.rev, space])?;
            return Ok(());
        }
        PushedKind::Folder | PushedKind::Note => {
            // A row that has an item again is nobody's to claim.
            conn.prepare_cached(&format!(
                "UPDATE {table} SET claim = 'home' WHERE id = ?1 AND claim != 'home'"
            ))?
            .execute(params![receipt.id])?;
            if matches!(receipt.kind, PushedKind::Folder) {
                restored::sent(conn, receipt.id, receipt.rev)?;
            }
        }
    }
    match receipt.new_tags_state {
        // It goes in only if nothing changed since.
        Some(tags_state) => conn
            .prepare_cached(
                "UPDATE notes
                    SET pushed_rev = MAX(pushed_rev, ?2),
                        tags_state = CASE WHEN rev = ?2 THEN ?3 ELSE tags_state END
                  WHERE id = ?1",
            )?
            .execute(params![receipt.id, receipt.rev, tags_state])?,
        None => conn
            .prepare_cached(&format!(
                "UPDATE {table} SET pushed_rev = MAX(pushed_rev, ?2) WHERE id = ?1"
            ))?
            .execute(params![receipt.id, receipt.rev])?,
    };
    Ok(())
}

#[cfg(test)]
mod receipt_tests {
    use super::*;

    fn note(c: &Connection) -> String {
        crate::notes::create(
            c,
            crate::notes::CreateNote {
                title: None,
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

    fn receipt<'a>(row: &'a UnpushedNote, uid: &'a str, etag: &'a str) -> PushReceipt<'a> {
        PushReceipt {
            kind: PushedKind::Note,
            id: &row.id,
            rev: row.rev,
            previous_uid: row.etebase_uid.as_deref(),
            scope: None,
            uid,
            etag,
            new_tags_state: row.new_tags_state(),
        }
    }

    fn unpushed(db: &Db) -> Vec<UnpushedNote> {
        load_unpushed_notes(db, None).unwrap()
    }

    /// A plugin document never goes up without its text history: a row that
    /// has none, whatever wrote it, goes up with the seed every device builds
    /// from its body, and keeps what it has. A note of a version this app does
    /// not write goes up as it is.
    #[test]
    fn a_push_seeds_a_plugin_document_that_has_no_state() {
        let db = crate::db::open_memory_for_tests();
        db.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO notes (id, title, body, created, modified, note_kind, pushed_rev,
                                    payload_schema)
                 VALUES ('doc', 'D', 'base', 1, 1, 'plugin.acme.board.doc', 0, NULL),
                        ('newer', 'N', 'base', 1, 1, 'plugin.acme.board.doc', 0, 9),
                        ('md', 'M', 'base', 1, 1, 'markdown', 0, NULL);",
            )?;
            Ok(())
        })
        .unwrap();
        let rows = unpushed(&db);
        let state = |id: &str| {
            rows.iter()
                .find(|row| row.id == id)
                .map(|row| row.yrs_state.clone())
                .unwrap()
        };
        assert_eq!(state("doc"), yrs_doc::seed("doc", "base"));
        assert!(state("newer").is_empty());
        assert!(state("md").is_empty());
        let stored: Option<Vec<u8>> = db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT yrs_state FROM notes WHERE id = 'doc'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(stored, None, "seeding is no edit of the row");

        db.with_conn(|c| {
            let row = rows.iter().find(|row| row.id == "doc").unwrap();
            acknowledge_push(
                c,
                PushReceipt {
                    kind: PushedKind::Note,
                    id: &row.id,
                    rev: row.rev,
                    previous_uid: None,
                    scope: None,
                    uid: "uid",
                    etag: "etag",
                    new_tags_state: row.new_tags_state(),
                },
            )
        })
        .unwrap();
        let mut left: Vec<String> = unpushed(&db).into_iter().map(|row| row.id).collect();
        left.sort();
        assert_eq!(left, ["md", "newer"].map(String::from));
    }

    /// SQLite writes a row whole, with its text, when a column of it grows.
    /// The receipts of a first upload did that to every note, so a vault
    /// went to the disk again, twice, for the sake of `pushed_rev`.
    #[test]
    fn a_receipt_does_not_write_the_text_of_a_note_again() {
        let path = std::env::temp_dir().join(format!("receipts-{}.db", uuid::Uuid::new_v4()));
        let mut conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        mindstream_storage_core::migrations::run(&mut conn).unwrap();
        let (notes, text) = (50, 40_000);
        for n in 0..notes {
            // As the app makes them, and as an import does: with a state
            // when they have tags, and without one when not.
            crate::notes::create(
                &conn,
                crate::notes::CreateNote {
                    title: Some(format!("Note {n}")),
                    body: Some("x".repeat(text)),
                    parent_collection_id: None,
                    note_kind: None,
                    tags: (0..n % 2).map(|_| "tag".to_string()).collect(),
                    plugin_data: None,
                    folio: false,
                },
            )
            .unwrap();
        }
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        let db = Db::new(conn);
        let rows = unpushed(&db);
        assert_eq!(rows.len(), notes);
        acknowledge_all(&db, rows.iter().map(|row| receipt(row, &row.id, "etag"))).unwrap();
        assert!(unpushed(&db).is_empty());

        let written = std::fs::metadata(path.with_extension("db-wal"))
            .unwrap()
            .len();
        drop(db);
        for end in ["db", "db-wal", "db-shm"] {
            std::fs::remove_file(path.with_extension(end)).ok();
        }
        assert!(
            written < (notes * text / 2) as u64,
            "{written} bytes for {notes} receipts"
        );
    }

    #[test]
    fn a_push_over_an_item_that_did_not_read_ends_its_quarantine() {
        let db = crate::db::open_memory_for_tests();
        db.with_conn(|c| Ok(note(c))).unwrap();
        let read = unpushed(&db).pop().unwrap();
        db.with_conn(|c| {
            quarantine::set_aside(
                c,
                None,
                "uid",
                "bad",
                quarantine::Unreadable::Payload,
                Some(ItemKind::Note),
                false,
            )?;
            acknowledge_push(c, receipt(&read, "uid", "good"))?;
            Ok(())
        })
        .unwrap();
        let left: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM quarantine", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn an_edit_in_the_same_millisecond_as_a_push_goes_up_with_the_next() {
        let db = crate::db::open_memory_for_tests();
        let id = db.with_conn(|c| Ok(note(c))).unwrap();
        let read = unpushed(&db).pop().unwrap();
        // While the push is on its way: an edit that a clock does not tell
        // apart from what was read.
        db.with_conn(|c| {
            c.execute(
                "UPDATE notes SET title = 'Later', modified = ?2 WHERE id = ?1",
                params![id, read.modified],
            )?;
            acknowledge_push(c, receipt(&read, "uid", "etag-1"))?;
            Ok(())
        })
        .unwrap();

        let next = unpushed(&db);
        assert_eq!(next.len(), 1, "the edit still goes up");
        assert_eq!(next[0].title, "Later");
        assert_eq!(next[0].etebase_uid.as_deref(), Some("uid"));

        db.with_conn(|c| acknowledge_push(c, receipt(&next[0], "uid", "etag-2")))
            .unwrap();
        assert!(unpushed(&db).is_empty(), "acknowledging is not a change");
    }

    #[test]
    fn tags_made_for_a_push_are_kept_only_if_nothing_changed_since() {
        let db = crate::db::open_memory_for_tests();
        let id = db.with_conn(|c| Ok(note(c))).unwrap();
        let state = || -> Option<Vec<u8>> {
            db.with_conn(|c| {
                Ok(c.query_row(
                    "SELECT tags_state FROM notes WHERE id = ?1",
                    params![id],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
        };
        let push = |row: &UnpushedNote, etag: &str| {
            db.with_conn(|c| acknowledge_push(c, receipt(row, "uid", etag)))
                .unwrap();
        };
        push(&unpushed(&db)[0], "etag-1");
        assert_eq!(state(), None, "a note without tags needs none");

        // Tagged without a state, as an import before 0.5.2 left it.
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO note_tags (note_id, tag) VALUES (?1, 'tag')",
                [&id],
            )?;
            c.execute("UPDATE notes SET rev = rev + 1 WHERE id = ?1", [&id])?;
            Ok(())
        })
        .unwrap();
        let read = unpushed(&db).pop().unwrap();
        push(&read, "etag-2");
        assert_eq!(state(), Some(tags_crdt::init(&["tag".into()])));

        db.with_conn(|c| {
            c.execute(
                "UPDATE notes SET tags_state = X'CAFE' WHERE id = ?1",
                params![id],
            )?;
            Ok(())
        })
        .unwrap();
        push(&read, "etag-3");
        assert_eq!(state(), Some(vec![0xCA, 0xFE]));
        push(&unpushed(&db)[0], "etag-4");
        assert_eq!(state(), Some(vec![0xCA, 0xFE]));
        assert!(unpushed(&db).is_empty());
    }

    #[test]
    fn completed_push_for_a_rehomed_or_deleted_note_queues_scoped_cleanup() {
        let db = crate::db::open_memory_for_tests();
        db.with_conn(|c| {
            for space in ["old-scope", "new-scope"] {
                mindstream_storage_core::spaces::add_shared(c, space)?;
            }
            Ok(())
        })
        .unwrap();
        db.with_conn(|c| {
            let id = note(c);
            c.execute(
                "UPDATE notes SET space_id = 'new-scope' WHERE id = ?1",
                params![id],
            )?;
            for (id, uid) in [(id.as_str(), "rehome-uid"), ("deleted", "deleted-uid")] {
                acknowledge_push(
                    c,
                    PushReceipt {
                        kind: PushedKind::Note,
                        id,
                        rev: 1,
                        previous_uid: None,
                        scope: Some("old-scope"),
                        uid,
                        etag: "etag",
                        new_tags_state: None,
                    },
                )?;
            }
            assert!(sync_items::live_uid(c, "note", &id)?.is_none());
            assert_eq!(
                c.query_row(
                    "SELECT count(*) FROM sync_items
                      WHERE space_id = 'old-scope' AND state = 'retiring' AND etag = 'etag'",
                    [],
                    |r| r.get::<_, i64>(0)
                )?,
                2
            );
            Ok(())
        })
        .unwrap();
    }
}
