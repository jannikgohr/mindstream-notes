//! Push half of the sync loop: send the local rows that changed to Etebase.
//!
//! Every `push_*` builds items from the rows `local_rows` hands it and
//! commits them through [`transact_or_resolve`], which retries a
//! conflicting transaction after re-merging the server's copy. A note or
//! folder that moved here from another space goes up in one request with
//! the delete of the item it left, each naming the other (see `claim`).

use super::*;

use super::quarantine::Body;

use std::collections::HashSet;

use etebase::PrefetchOption;
use mindstream_storage_core::moves::MoveKey;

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
                        return Err(AppError::InvalidArg(format!("fetch items to push: {e}")));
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

/// The rows of `kind` among `rows` that go up for the first time and that
/// another device may put up too get a uid every such device derives the
/// same (`named`). A row whose item another device put up since this sync's
/// pull is left out: the next pull brings that item. Two devices so make one
/// item of each row instead of two.
///
/// Those rows are every attachment, in every space: its id names one row of
/// a space, and every device that follows a move copies it into the new
/// space. Every favourite: two devices can mark the same note. In 0.5.x,
/// also the rows the 0.4 import brought over, whose first syncs on two
/// devices can overlap.
#[maybe_async::maybe_async]
async fn first_uploads<R>(
    db: &Db,
    im: &ItemManager,
    kind: &str,
    scope: Option<&str>,
    rows: Vec<R>,
    row: impl Fn(&R) -> (&str, Option<&str>),
) -> AppResult<(Vec<R>, HashMap<String, String>)> {
    let every = kind == "asset" || kind == "favourite";
    if scope.is_some() && !every {
        return Ok((rows, HashMap::new()));
    }
    let listed = {
        let new: Vec<&str> = rows
            .iter()
            .map(&row)
            .filter(|(_, uid)| uid.is_none())
            .map(|(id, _)| id)
            .collect();
        if every {
            new.into_iter().map(str::to_string).collect()
        } else {
            db.with_conn(|c| mindstream_storage_core::old_vault::first_uploads(c, kind, &new))?
        }
    };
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

/// The reason a push gives when an item it meant to create under a named
/// uid was created by another device first. Pushing that kind again leaves
/// those rows to the next pull, and the refused item is one fewer to race
/// for each time.
const TAKEN_FIRST: &str = "taken_first";

fn taken_first(err: &AppError) -> bool {
    matches!(err, AppError::Refused { reason, .. } if *reason == TAKEN_FIRST)
}

fn server_error(doing: &str, err: EtebaseError) -> AppError {
    match &err {
        EtebaseError::Conflict(message) if message.starts_with(TAKEN_FIRST) => AppError::Refused {
            reason: TAKEN_FIRST,
            message: format!("{doing}: {err}"),
        },
        _ => crate::error::from_server(doing, err),
    }
}

/// Create a new item, under the uid `named` holds for its row if any.
fn create_item(
    im: &ItemManager,
    named: &HashMap<String, String>,
    id: &str,
    meta: &ItemMetadata,
    bytes: &[u8],
) -> Result<Item, EtebaseError> {
    match named.get(id) {
        Some(uid) => im.create_with_uid(uid, meta, bytes),
        None => im.create(meta, bytes),
    }
}

/// The uids of the rows that are on the server already.
fn uids_on_server<'a>(uids: impl Iterator<Item = &'a Option<String>>) -> Vec<&'a str> {
    uids.filter_map(|uid| uid.as_deref()).collect()
}

/// Take the item a row is on the server as out of what was fetched.
fn take_existing(existing: &mut HashMap<String, Item>, what: &str, uid: &str) -> AppResult<Item> {
    existing.remove(uid).ok_or_else(|| {
        AppError::InvalidArg(format!("fetch {what} {uid}: the server does not have it"))
    })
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
            .filter(|row| uid(row).is_none_or(|uid| !self.waiting.contains(uid)))
            .collect()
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
    report: &mut SyncReport,
    mut assets_pulled: Option<&mut Vec<String>>,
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
        match body {
            Body::Deleted => {
                found.waiting.insert(uid.to_string());
            }
            Body::Folder(payload) => {
                // A move into a folder this device does not have yet: the
                // next pull brings both. Only for the row it is, which that
                // pull is sure to write. A parent this device has goes by the
                // pull's own rule, here as there.
                let missing = |parent: &str| {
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
                if payload.id == unseen[uid]
                    && match payload.parent_folder_id.as_deref() {
                        Some(parent) => missing(parent)?,
                        None => false,
                    }
                {
                    found.waiting.insert(uid.to_string());
                    continue;
                }
                if let Pulled::Done(payload) = claim_folder(db, payload, uid, etag, scope, true)? {
                    folders.extend(payload);
                    report.folders_pulled += 1;
                    found.applied = true;
                }
            }
            Body::Asset(payload) => {
                if let ApplyAssetOutcome::Applied(id) =
                    apply_asset_payload(db, &payload, uid, etag, scope)?
                {
                    report.assets_pulled += 1;
                    if let Some(pulled) = assets_pulled.as_deref_mut() {
                        pulled.push(id);
                    }
                    found.applied = true;
                }
            }
            Body::Signature(payload) => {
                if db.with_conn_mut(|c| apply_signature_payload(c, &payload, uid, etag))? {
                    report.signatures_pulled += 1;
                    found.applied = true;
                }
            }
            Body::Favourite(payload) => {
                if db.with_conn_mut(|c| apply_favourite_payload(c, &payload, uid, etag))? {
                    report.favourites_pulled += 1;
                    found.applied = true;
                }
            }
            Body::Missing | Body::Note(_) => {}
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
/// A space that is gone, or an item it no longer has, leaves nothing to
/// delete. The new item still says where it came from: a device that moved
/// the row from there too can tell the two moves apart by it.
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
        for (index, _, uid, seen) in entries {
            match existing.remove(&uid) {
                None => {
                    found.insert(
                        index,
                        Origin {
                            came_from: link(&uid),
                            source: None,
                        },
                    );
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
                Some(item) if item.is_deleted() || unseen(seen.as_deref(), &item) => {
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

/// Create the item a row goes up as for the first time.
fn create_revision(
    im: &ItemManager,
    named: &HashMap<String, String>,
    id: &str,
    meta: &ItemMeta,
    bytes: &[u8],
    what: &str,
) -> AppResult<Item> {
    let mut item = create_item(im, named, id, &ItemMetadata::new(), bytes)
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

/// Send `items`, with the deletes the moves among them finish. Returns the
/// indexes of the rows that went up. On a conflict the moves wait for the
/// next sync, whose pull sees what changed, and the rest goes up.
#[maybe_async::maybe_async]
async fn send(
    db: &Db,
    im: &ItemManager,
    mut items: Vec<(usize, Item)>,
    origins: &HashMap<usize, Origin>,
    conflicts: &mut usize,
) -> AppResult<Vec<(usize, Item)>> {
    let mut deletes: Vec<(String, Vec<&Item>)> = Vec::new();
    for (index, _) in &items {
        let Some((scope, item)) = origins.get(index).and_then(|o| o.source.as_ref()) else {
            continue;
        };
        let space = db.with_conn(|c| wire_space(c, scope.as_deref()))?;
        match deletes.iter_mut().find(|(of, _)| *of == space) {
            Some((_, list)) => list.push(item),
            None => deletes.push((space, vec![item])),
        }
    }
    if !deletes.is_empty() {
        let sources: Vec<(&str, Vec<&Item>)> = deletes
            .iter()
            .map(|(space, list)| (space.as_str(), list.clone()))
            .collect();
        match im
            .move_items(items.iter().map(|(_, item)| item), &sources)
            .await
        {
            Ok(()) => return Ok(items),
            Err(EtebaseError::Conflict(msg)) => {
                log::warn!("[sync] a move met a change on the server; it waits a sync: {msg}");
                *conflicts += 1;
                items.retain(|(index, _)| {
                    origins
                        .get(index)
                        .is_none_or(|origin| origin.source.is_none())
                });
            }
            Err(e) => return Err(crate::error::from_server("transaction moves", e)),
        }
    }
    let mut plain: Vec<Item> = items.iter().map(|(_, item)| item.clone()).collect();
    transact_or_resolve(im, &mut plain, conflicts)
        .await
        .map_err(|e| server_error("transaction", e))?;
    Ok(items
        .into_iter()
        .zip(plain)
        .map(|((index, _), item)| (index, item))
        .collect())
}

/// A row went up as a new item: what its move left behind is done, and
/// the item came from `came_from` for good.
fn moved_up(conn: &Connection, table: &str, id: &str, came_from: Option<&Link>) -> AppResult<()> {
    let kind = if table == "notes" { "note" } else { "folder" };
    // Only the item this move left. One the row left since, moved again
    // while this went up, is the next move's to delete.
    if let Some(came_from) = came_from {
        conn.execute(
            "DELETE FROM sync_items
              WHERE kind = ?1 AND row_id = ?2 AND uid = ?3 AND state = 'retiring'
                AND deleted_at IS NULL",
            params![kind, id, came_from.uid],
        )?;
    }
    conn.execute(
        &format!("UPDATE {table} SET from_space = ?2, from_uid = ?3 WHERE id = ?1"),
        params![
            id,
            came_from.map(|link| &link.space),
            came_from.map(|link| &link.uid)
        ],
    )?;
    Ok(())
}

#[maybe_async::maybe_async]
pub(super) async fn push_folders(
    db: &Db,
    im: &ItemManager,
    report: &mut SyncReport,
    scope: Option<&str>,
    sources: &Sources<'_>,
) -> AppResult<()> {
    let rows = load_unpushed_folders(db, scope)?;
    let (rows, named) = first_uploads(db, im, "folder", scope, rows, |row| {
        (row.id.as_str(), row.etebase_uid.as_deref())
    })
    .await?;
    let mut existing = fetch_existing(
        im,
        &uids_on_server(rows.iter().map(|row| &row.etebase_uid)),
        Existing::Revision,
    )
    .await?;
    let unseen = pull_unseen(db, im, ItemKind::Folder, scope, &existing, report, None).await?;
    if unseen.applied {
        return again!(push_folders(db, im, report, scope, sources));
    }
    let rows = unseen.keep(rows, |row| row.etebase_uid.as_deref());
    if rows.is_empty() {
        return drain_retiring(db, im, "folder", scope).await;
    }
    let target_space = db.with_conn(|c| wire_space(c, scope))?;
    let new: Vec<(usize, &str)> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.etebase_uid.is_none())
        .map(|(index, row)| (index, row.id.as_str()))
        .collect();
    let (mut origins, skip) = origins(db, sources, "collections", &new).await?;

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
        let item = if let Some(uid) = &row.etebase_uid {
            let mut existing = take_existing(&mut existing, "folder", uid)?;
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
            create_revision(im, &named, &row.id, &meta, &bytes, "folder")?
        };
        if let Some(origin) = origins.get_mut(&index) {
            deletion_for(origin, &item, &target_space, row.order, &row.id)?;
        }
        prepared.push((index, item));
    }

    let conflicts = report.conflicts_resolved;
    let sent = match send(db, im, prepared, &origins, &mut report.conflicts_resolved).await {
        Err(err) if taken_first(&err) => {
            log::info!("[sync] {err}; pushing the folders again");
            return again!(push_folders(db, im, report, scope, sources));
        }
        sent => sent?,
    };
    let pushed = sent.len();
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        for (index, item) in &sent {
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
                    tags_state: &[],
                    merged: report.conflicts_resolved != conflicts,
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
    report.folders_pushed += pushed;

    drain_retiring(db, im, "folder", scope).await
}

#[maybe_async::maybe_async]
pub(super) async fn push_notes(
    db: &Db,
    im: &ItemManager,
    report: &mut SyncReport,
    scope: Option<&str>,
    sources: &Sources<'_>,
    room_keys: &mut room_keys::Learned,
    seal: Option<&room_keys::Seal>,
) -> AppResult<()> {
    let rows = load_unpushed_notes(db, scope)?;
    let (rows, named) = first_uploads(db, im, "note", scope, rows, |row| {
        (row.id.as_str(), row.etebase_uid.as_deref())
    })
    .await?;
    if rows.is_empty() {
        return drain_retiring(db, im, "note", scope).await;
    }
    let target_space = db.with_conn(|c| wire_space(c, scope))?;
    let new: Vec<(usize, &str)> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.etebase_uid.is_none())
        .map(|(index, row)| (index, row.id.as_str()))
        .collect();
    let (mut origins, skip) = origins(db, sources, "notes", &new).await?;

    // The revision is enough when the key learned from that exact revision
    // is still here. Prefer this sync's pull, then the sealed cache. A miss
    // fetches the content as before; a stale key must never be pushed over
    // a newer one. The transaction's etag handles changes after this read.
    let mut existing = fetch_existing(
        im,
        &uids_on_server(rows.iter().map(|row| &row.etebase_uid)),
        Existing::Revision,
    )
    .await?;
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
    // The transaction only fails on a revision put up after these fetches.
    // One put up between this sync's pull and here would be written over, so
    // the push takes it in first, as it does on a failed transaction.
    let unseen: HashSet<String> = db.with_conn(|conn| {
        let mut unseen = HashSet::new();
        for row in &rows {
            let Some(item) = row.etebase_uid.as_ref().and_then(|uid| existing.get(uid)) else {
                continue;
            };
            let seen = sync_items::live(conn, "note", &row.id)?.map(|(_, etag)| etag);
            if !item.is_deleted() && seen.is_some_and(|seen| seen != item.etag()) {
                unseen.insert(item.uid().to_string());
            }
        }
        Ok(unseen)
    })?;

    let mut prepared: Vec<(usize, Item)> = Vec::with_capacity(rows.len());
    // The key each note goes up with: carried over, or made here for a note
    // that is new to the server.
    let mut keys: HashMap<usize, Vec<u8>> = HashMap::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        if skip.contains(&index) {
            continue;
        }
        let (existing_item, key_for_payload): (Option<Item>, Vec<u8>) = match &row.etebase_uid {
            Some(uid) => {
                let existing = take_existing(&mut existing, "note", uid)?;
                let extracted = cached.remove(uid).or_else(|| {
                    if !existing.is_deleted() && !existing.is_missing_content() {
                        existing
                            .content()
                            .ok()
                            .and_then(|raw| rmp_serde::from_slice::<NotePayload>(&raw).ok())
                            .map(|p| p.crypto_key)
                            .filter(|k| !k.is_empty())
                    } else {
                        None
                    }
                });
                (Some(existing), extracted.unwrap_or_else(|| randombytes(32)))
            }
            None => (None, randombytes(32)),
        };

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
            order: row.order,
            came_from: came_from.clone(),
            unknown: row.unknown.clone(),
        };
        let bytes = rmp_serde::to_vec_named(&payload)
            .map_err(|e| AppError::InvalidArg(format!("encode note: {e}")))?;
        let mut item = if let Some(mut existing) = existing_item {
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
            create_revision(im, &named, &row.id, &meta, &bytes, "note")?
        };
        if let Some(origin) = origins.get_mut(&index) {
            deletion_for(origin, &item, &target_space, row.order, &row.id)?;
        }
        if unseen.contains(item.uid()) {
            refetch_and_remerge(im, std::slice::from_mut(&mut item))
                .await
                .map_err(|e| server_error("merge a newer note revision", e))?;
            report.conflicts_resolved += 1;
        }
        prepared.push((index, item));
        keys.insert(index, key_for_payload);
    }

    let conflicts = report.conflicts_resolved;
    let sent = match send(db, im, prepared, &origins, &mut report.conflicts_resolved).await {
        Err(err) if taken_first(&err) => {
            log::info!("[sync] {err}; pushing the notes again");
            return again!(push_notes(db, im, report, scope, sources, room_keys, seal));
        }
        sent => sent?,
    };
    // Only now are these the keys the server has. A push that was refused
    // made keys nobody will ever see.
    for (index, item) in &sent {
        if let Some(key) = keys.get(index) {
            room_keys.note(&rows[*index].id, key, item.uid(), item.etag());
        }
    }

    let pushed = sent.len();
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        for (index, item) in &sent {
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
                    tags_state: &row.tags_state,
                    merged: unseen.contains(item.uid()) || report.conflicts_resolved != conflicts,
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
    report.notes_pushed += pushed;

    drain_retiring(db, im, "note", scope).await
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
    report: &mut SyncReport,
    scope: Option<&str>,
    pulled: &mut Vec<String>,
) -> AppResult<()> {
    let rows = load_unpushed_assets(db, scope)?;
    let (rows, named) = first_uploads(db, im, "asset", scope, rows, |row| {
        (row.id.as_str(), row.etebase_uid.as_deref())
    })
    .await?;
    if rows.is_empty() {
        return drain_retiring(db, im, "asset", scope).await;
    }

    // The revision alone: an attachment's old bytes are of no use to the
    // push that replaces them.
    let mut existing = fetch_existing(
        im,
        &uids_on_server(rows.iter().map(|row| &row.etebase_uid)),
        Existing::Revision,
    )
    .await?;
    let unseen = pull_unseen(
        db,
        im,
        ItemKind::Asset,
        scope,
        &existing,
        report,
        Some(&mut *pulled),
    )
    .await?;
    if unseen.applied {
        return again!(push_assets(db, im, report, scope, pulled));
    }
    let rows = unseen.keep(rows, |row| row.etebase_uid.as_deref());
    if rows.is_empty() {
        return drain_retiring(db, im, "asset", scope).await;
    }

    let mut prepared: Vec<(Item, String)> = Vec::with_capacity(rows.len());
    for row in &rows {
        let payload = AssetPayload {
            id: row.id.clone(),
            owning_note_id: row.owning_note_id.clone(),
            mime_type: row.mime_type.clone(),
            bytes: row.bytes.clone(),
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
        let item = if let Some(uid) = &row.etebase_uid {
            let mut existing = take_existing(&mut existing, "asset", uid)?;
            let meta = ItemMeta::revision(ITEM_TYPE_ASSET, &row.id, None, Some(&existing));
            put_revision(&mut existing, &meta, &bytes, "asset")?;
            existing
        } else {
            let meta = ItemMeta::revision(ITEM_TYPE_ASSET, &row.id, None, None);
            create_revision(im, &named, &row.id, &meta, &bytes, "asset")?
        };
        prepared.push((item, row.id.clone()));
    }

    let mut items: Vec<Item> = prepared.into_iter().map(|(i, _)| i).collect();
    let conflicts = report.conflicts_resolved;
    if let Err(err) = transact_or_resolve(im, &mut items, &mut report.conflicts_resolved)
        .await
        .map_err(|e| server_error("transaction assets", e))
    {
        if taken_first(&err) {
            log::info!("[sync] {err}; pushing the assets again");
            return again!(push_assets(db, im, report, scope, pulled));
        }
        return Err(err);
    }

    let pushed = items.len();
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        for (item, row) in items.iter().zip(&rows) {
            acknowledge_push(
                &tx,
                PushReceipt {
                    kind: PushedKind::Asset,
                    id: &row.id,
                    rev: row.rev,
                    previous_uid: row.etebase_uid.as_deref(),
                    scope,
                    uid: item.uid(),
                    etag: item.etag(),
                    tags_state: &[],
                    merged: report.conflicts_resolved != conflicts,
                },
            )?;
        }
        tx.commit()?;
        Ok(())
    })?;
    report.assets_pushed += pushed;

    drain_retiring(db, im, "asset", scope).await
}

/// Push changed signatures as per-signature items, then drain the queued
/// signature deletes. Mirrors `push_assets` — the geometry blob is small but
/// the lifecycle (create vs fetch+set_content, etag round-trip, conflict
/// resolution) is identical.
#[maybe_async::maybe_async]
pub(super) async fn push_signatures(
    db: &Db,
    im: &ItemManager,
    report: &mut SyncReport,
) -> AppResult<()> {
    let rows = load_unpushed_signatures(db)?;
    let (rows, named) = first_uploads(db, im, "signature", None, rows, |row| {
        (row.id.as_str(), row.etebase_uid.as_deref())
    })
    .await?;
    if rows.is_empty() {
        return drain_retiring(db, im, "signature", None).await;
    }

    let mut existing = fetch_existing(
        im,
        &uids_on_server(rows.iter().map(|row| &row.etebase_uid)),
        Existing::Revision,
    )
    .await?;
    let unseen = pull_unseen(db, im, ItemKind::Signature, None, &existing, report, None).await?;
    if unseen.applied {
        return again!(push_signatures(db, im, report));
    }
    let rows = unseen.keep(rows, |row| row.etebase_uid.as_deref());
    if rows.is_empty() {
        return drain_retiring(db, im, "signature", None).await;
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
        let item = if let Some(uid) = &row.etebase_uid {
            let mut existing = take_existing(&mut existing, "signature", uid)?;
            let meta = ItemMeta::revision(ITEM_TYPE_SIGNATURE, &row.id, None, Some(&existing));
            put_revision(&mut existing, &meta, &bytes, "signature")?;
            existing
        } else {
            let meta = ItemMeta::revision(ITEM_TYPE_SIGNATURE, &row.id, None, None);
            create_revision(im, &named, &row.id, &meta, &bytes, "signature")?
        };
        prepared.push((item, row.id.clone()));
    }

    let mut items: Vec<Item> = prepared.into_iter().map(|(i, _)| i).collect();
    let conflicts = report.conflicts_resolved;
    if let Err(err) = transact_or_resolve(im, &mut items, &mut report.conflicts_resolved)
        .await
        .map_err(|e| server_error("transaction signatures", e))
    {
        if taken_first(&err) {
            log::info!("[sync] {err}; pushing the signatures again");
            return again!(push_signatures(db, im, report));
        }
        return Err(err);
    }

    let pushed = items.len();
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        for (item, row) in items.iter().zip(&rows) {
            acknowledge_push(
                &tx,
                PushReceipt {
                    kind: PushedKind::Signature,
                    id: &row.id,
                    rev: row.rev,
                    previous_uid: row.etebase_uid.as_deref(),
                    scope: None,
                    uid: item.uid(),
                    etag: item.etag(),
                    tags_state: &[],
                    merged: report.conflicts_resolved != conflicts,
                },
            )?;
        }
        tx.commit()?;
        Ok(())
    })?;
    report.signatures_pushed += pushed;

    drain_retiring(db, im, "signature", None).await
}

/// Push new favourites as items of the vault, then drain the queued
/// deletes of unmarked ones. A favourite never changes once up: unmarking
/// deletes it, and marking again makes a new one.
#[maybe_async::maybe_async]
pub(super) async fn push_favourites(
    db: &Db,
    im: &ItemManager,
    report: &mut SyncReport,
) -> AppResult<()> {
    // Also queued since the early delete phase: a note marked again names
    // its next item only once the old one is deleted.
    drain_retiring(db, im, "favourite", None).await?;
    let rows = load_unpushed_favourites(db)?;
    let (rows, named) = first_uploads(db, im, "favourite", None, rows, |row| {
        (row.id.as_str(), row.etebase_uid.as_deref())
    })
    .await?;
    if rows.is_empty() {
        return drain_retiring(db, im, "favourite", None).await;
    }

    let mut existing = fetch_existing(
        im,
        &uids_on_server(rows.iter().map(|row| &row.etebase_uid)),
        Existing::Revision,
    )
    .await?;
    let unseen = pull_unseen(db, im, ItemKind::Favourite, None, &existing, report, None).await?;
    if unseen.applied {
        return again!(push_favourites(db, im, report));
    }
    let rows = unseen.keep(rows, |row| row.etebase_uid.as_deref());
    if rows.is_empty() {
        return drain_retiring(db, im, "favourite", None).await;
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
        let item = if let Some(uid) = &row.etebase_uid {
            let mut existing = take_existing(&mut existing, "favourite", uid)?;
            let meta = ItemMeta::revision(ITEM_TYPE_FAVOURITE, &row.id, None, Some(&existing));
            put_revision(&mut existing, &meta, &bytes, "favourite")?;
            existing
        } else {
            let meta = ItemMeta::revision(ITEM_TYPE_FAVOURITE, &row.id, None, None);
            create_revision(im, &named, &row.id, &meta, &bytes, "favourite")?
        };
        items.push(item);
    }

    let conflicts = report.conflicts_resolved;
    if let Err(err) = transact_or_resolve(im, &mut items, &mut report.conflicts_resolved)
        .await
        .map_err(|e| server_error("transaction favourites", e))
    {
        if taken_first(&err) {
            log::info!("[sync] {err}; pushing the favourites again");
            return again!(push_favourites(db, im, report));
        }
        return Err(err);
    }

    let pushed = items.len();
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        for (item, row) in items.iter().zip(&rows) {
            acknowledge_push(
                &tx,
                PushReceipt {
                    kind: PushedKind::Favourite,
                    id: &row.id,
                    rev: row.rev,
                    previous_uid: row.etebase_uid.as_deref(),
                    scope: None,
                    uid: item.uid(),
                    etag: item.etag(),
                    tags_state: &[],
                    merged: report.conflicts_resolved != conflicts,
                },
            )?;
        }
        tx.commit()?;
        Ok(())
    })?;
    report.favourites_pushed += pushed;

    drain_retiring(db, im, "favourite", None).await
}

/// Try a transaction; on `Error::Conflict`, refetch the colliding items,
/// CRDT-merge any note bodies, and retry. Bounded retry count so a
/// pathological case doesn't loop forever.
#[maybe_async::maybe_async]
pub(super) async fn transact_or_resolve(
    im: &ItemManager,
    items: &mut [Item],
    conflicts: &mut usize,
) -> Result<(), EtebaseError> {
    const MAX_ATTEMPTS: usize = 5;
    for attempt in 0..MAX_ATTEMPTS {
        let result = im.transaction(items.iter(), None);
        match result.await {
            Ok(()) => return Ok(()),
            Err(EtebaseError::Conflict(msg)) => {
                log::warn!(
                    "[sync] transaction conflict (attempt {}): {msg}",
                    attempt + 1
                );
                *conflicts += 1;
                refetch_and_remerge(im, items).await?;
            }
            Err(e) => return Err(e),
        }
    }
    Err(EtebaseError::Conflict(
        "exceeded retry budget for transaction".into(),
    ))
}

#[maybe_async::maybe_async]
pub(super) async fn refetch_and_remerge(
    im: &ItemManager,
    items: &mut [Item],
) -> Result<(), EtebaseError> {
    // Fetch the latest server copy of each item we tried to push; if
    // it's a note, merge its yrs state into ours so neither side wins
    // outright. For folders, last-write-wins on the metadata is fine —
    // folders are placeholders, not user-editable content. The metadata is
    // copied raw: `ItemMetadata` would drop this app's fields (`ItemMeta`).
    for item in items.iter_mut() {
        if item.is_new() {
            // An item this push meant to create under a named uid that
            // another device created first. Merging into it here would skip
            // what a pull does when two devices first meet on a row; the
            // next pull does it.
            match im.fetch(item.uid(), None).await {
                Ok(_) => {
                    return Err(EtebaseError::Conflict(format!(
                        "{TAKEN_FIRST}: item {} was put up by another device first",
                        item.uid()
                    )))
                }
                Err(EtebaseError::NotFound(_)) => continue,
                Err(e) => return Err(e),
            }
        }
        let server = im.fetch(item.uid(), None).await?;
        if server.is_deleted() || server.is_missing_content() {
            // Server has nothing newer than what we're pushing, but our
            // etag was stale. Inherit the new etag and retry.
            let bytes = item.content()?;
            let meta = meta_over(item, &server)?;
            *item = server;
            item.set_meta_raw(&meta)?;
            item.set_content(&bytes)?;
            continue;
        }

        // A revision that does not read has nothing to merge, and goes
        // under this one like a deleted one does.
        let Ok(server_bytes) = server.content() else {
            let bytes = item.content()?;
            let meta = meta_over(item, &server)?;
            *item = server;
            item.set_meta_raw(&meta)?;
            item.set_content(&bytes)?;
            continue;
        };
        // Try note first; fall back to folder.
        if let Ok(server_payload) = rmp_serde::from_slice::<NotePayload>(&server_bytes) {
            let local_bytes = item.content()?;
            if let Ok(mut local_payload) = rmp_serde::from_slice::<NotePayload>(&local_bytes) {
                // A Markdown note saved only as its body has no state, and
                // must not get an empty one.
                if !local_payload.yrs_state.is_empty() || !server_payload.yrs_state.is_empty() {
                    local_payload.yrs_state =
                        yrs_doc::merge_remote(&local_payload.yrs_state, &server_payload.yrs_state);
                }
                local_payload.tags_state =
                    tags_crdt::merge(&local_payload.tags_state, &server_payload.tags_state);
                local_payload.plugin_data_state = mindstream_storage_core::plugin_data::merge(
                    &local_payload.plugin_data_state,
                    &server_payload.plugin_data_state,
                );
                local_payload.unknown = server_payload.unknown;
                let merged = rmp_serde::to_vec_named(&local_payload)
                    .map_err(|e| EtebaseError::Generic(format!("re-encode merged note: {e}")))?;
                let local_meta = meta_over(item, &server)?;
                *item = server;
                item.set_meta_raw(&local_meta)?;
                item.set_content(&merged)?;
                continue;
            }
        }
        // Anything else: take the local payload, ride the server etag.
        let local_bytes = item.content()?;
        let local_bytes = match ItemKind::from_item_type(ItemMeta::of(item).item_type.as_deref()) {
            Some(ItemKind::Folder) => unknown_over::<FolderPayload>(&local_bytes, &server_bytes),
            Some(ItemKind::Asset) => unknown_over::<AssetPayload>(&local_bytes, &server_bytes),
            Some(ItemKind::Signature) => {
                unknown_over::<SignaturePayload>(&local_bytes, &server_bytes)
            }
            Some(ItemKind::Favourite) => {
                unknown_over::<FavouritePayload>(&local_bytes, &server_bytes)
            }
            _ => None,
        }
        .unwrap_or(local_bytes);
        let local_meta = meta_over(item, &server)?;
        *item = server;
        item.set_meta_raw(&local_meta)?;
        item.set_content(&local_bytes)?;
    }
    Ok(())
}

/// The local metadata of `item`, with the fields this version does not know
/// taken from the server's revision: of two revisions that both carry them,
/// the other side's stand.
fn meta_over(item: &Item, server: &Item) -> Result<Vec<u8>, EtebaseError> {
    let raw = item.meta_raw()?;
    let Ok(mut meta) = rmp_serde::from_slice::<ItemMeta>(&raw) else {
        return Ok(raw);
    };
    let server = server.meta_raw().ok();
    if let Some(server) = server.and_then(|raw| rmp_serde::from_slice::<ItemMeta>(&raw).ok()) {
        meta.unknown = server.unknown;
    }
    rmp_serde::to_vec_named(&meta)
        .map_err(|e| EtebaseError::Generic(format!("re-encode item meta: {e}")))
}

/// [`meta_over`] for a payload. `None` when either side does not decode.
fn unknown_over<T>(local: &[u8], server: &[u8]) -> Option<Vec<u8>>
where
    T: Serialize + serde::de::DeserializeOwned + payloads::CarriesUnknown,
{
    let mut payload: T = rmp_serde::from_slice(local).ok()?;
    let server: T = rmp_serde::from_slice(server).ok()?;
    *payload.unknown() = server.into_unknown();
    rmp_serde::to_vec_named(&payload).ok()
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
) -> AppResult<()> {
    drain_retiring_absorbing(db, im, kind, scope, None).await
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
#[maybe_async::maybe_async]
pub(super) async fn drain_retiring_absorbing(
    db: &Db,
    im: &ItemManager,
    kind: &str,
    scope: Option<&str>,
    absorbed: Option<&mut Vec<String>>,
) -> AppResult<()> {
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
                             AND r.space_id != t.space_id)))",
            has_live_sql("note", "r.id"),
            has_live_sql("folder", "r.id")
        ))?;
        let rows = stmt.query_map(params![kind, spaces::id(scope)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })?;
    if queued.is_empty() {
        return Ok(());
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
                        if absorb_unseen_note(db, &payload, &uid)? {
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

    let mut uids: Vec<&str> = Vec::with_capacity(queued.len());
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
        uids.push(uid);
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
            None => log::warn!("[sync] delete of {uid}: the server does not have the item"),
        }
    }

    if !items.is_empty() {
        im.transaction(items.iter(), None)
            .await
            .map_err(|e| AppError::InvalidArg(format!("transaction delete {kind}s: {e}")))?;
        let collection = db.with_conn(|c| wire_space(c, scope))?;
        for item in &items {
            pull::own_push(&collection, item.uid(), item.etag());
        }
    }

    db.with_conn(|c| {
        let mut stmt = c.prepare("DELETE FROM sync_items WHERE space_id = ?1 AND uid = ?2")?;
        for uid in &uids {
            stmt.execute(params![spaces::id(scope), uid])?;
        }
        Ok(())
    })?;
    Ok(())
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
    tags_state: &'a [u8],
    /// The revision that went up merged in one from the server that the
    /// row has not taken in. The next pull fetches it to bring that in.
    merged: bool,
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
    let row_space: Option<String> =
        if matches!(receipt.kind, PushedKind::Signature | PushedKind::Favourite) {
            conn.query_row(
                &format!("SELECT 'vault' FROM {table} WHERE id = ?1"),
                params![receipt.id],
                |r| r.get(0),
            )
            .optional()?
        } else if matches!(receipt.kind, PushedKind::Asset) {
            conn.query_row(
                "SELECT space_id FROM assets WHERE space_id = ?1 AND id = ?2",
                params![space, receipt.id],
                |r| r.get(0),
            )
            .optional()?
        } else {
            conn.query_row(
                &format!("SELECT space_id FROM {table} WHERE id = ?1"),
                params![receipt.id],
                |r| r.get(0),
            )
            .optional()?
        };
    let live_uid: Option<String> = if matches!(receipt.kind, PushedKind::Asset) {
        conn.query_row(
            "SELECT uid FROM sync_items
              WHERE kind = 'asset' AND row_id = ?1 AND space_id = ?2 AND state = 'live'",
            params![receipt.id, space],
            |r| r.get(0),
        )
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
    if !receipt.merged {
        pull::own_push(&wire_space(conn, receipt.scope)?, receipt.uid, receipt.etag);
    }
    // A row that has an item again is nobody's to claim. The tags state the
    // push made goes in only if nothing changed since.
    let (home, tags) = match receipt.kind {
        PushedKind::Signature | PushedKind::Favourite => ("", ""),
        PushedKind::Note => (
            ", claim = 'home'",
            ", tags_state = CASE WHEN rev = ?2 THEN ?3 ELSE tags_state END",
        ),
        PushedKind::Asset => {
            conn.execute(
                "UPDATE assets SET pushed_rev = MAX(pushed_rev, ?2) WHERE id = ?1 AND space_id = ?3",
                params![receipt.id, receipt.rev, space],
            )?;
            return Ok(());
        }
        _ => (", claim = 'home'", ""),
    };
    let sql =
        format!("UPDATE {table} SET pushed_rev = MAX(pushed_rev, ?2) {home} {tags} WHERE id = ?1");
    if tags.is_empty() {
        conn.execute(&sql, params![receipt.id, receipt.rev])?;
    } else {
        conn.execute(&sql, params![receipt.id, receipt.rev, receipt.tags_state])?;
    }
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
            tags_state: &row.tags_state,
            merged: false,
        }
    }

    fn unpushed(db: &Db) -> Vec<UnpushedNote> {
        load_unpushed_notes(db, None).unwrap()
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
        let mut read = unpushed(&db).pop().unwrap();
        read.tags_state = vec![1, 2];
        db.with_conn(|c| {
            c.execute(
                "UPDATE notes SET tags_state = X'CAFE' WHERE id = ?1",
                params![id],
            )?;
            acknowledge_push(c, receipt(&read, "uid", "etag"))
        })
        .unwrap();
        let next = unpushed(&db).pop().unwrap();
        assert_eq!(next.tags_state, vec![0xCA, 0xFE]);

        let mut again = next;
        again.tags_state = vec![3, 4];
        db.with_conn(|c| acknowledge_push(c, receipt(&again, "uid", "etag-2")))
            .unwrap();
        let state: Vec<u8> = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT tags_state FROM notes WHERE id = ?1",
                    params![id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(state, vec![3, 4]);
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
                        tags_state: &[],
                        merged: false,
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
