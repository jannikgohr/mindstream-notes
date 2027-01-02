//! Unit tests for the sync loop, grouped to mirror the modules they cover.

use super::collab_room::*;
use super::*;
use crate::db::open_memory_for_tests;

mod apply_assets;
mod apply_folders;
mod apply_notes;
mod body_limit;
mod changes;
mod claim;
mod collab_room;
mod collections;
mod failed_share;
mod favourites;
mod fixtures;
mod foreign_parent;
mod half_arrived;
mod held_parent;
mod nothing_left_unsent;
mod plugin_data;
mod pull_batches;
mod push;
mod push_parts;
mod quarantine;
mod restored_folder;
mod retention;
mod share_ended;
mod share_subfolder;
mod space_format;
mod stable_assets;
mod stale_body;
mod stop_sharing;

thread_local! {
    /// Item types this thread's syncs act as if they did not know, as an
    /// earlier version of the app would.
    static UNKNOWN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) fn unknown_to_this_build(item_type: &str) -> bool {
    UNKNOWN.with(|unknown| unknown.borrow().iter().any(|t| t == item_type))
}

/// Act as a build of the app that does not know `item_types`.
pub(super) fn build_without(item_types: &[&str]) {
    UNKNOWN
        .with(|unknown| *unknown.borrow_mut() = item_types.iter().map(|t| t.to_string()).collect());
}

thread_local! {
    /// The shared folder whose pull fails on this thread, see [`fail_pulls_of`].
    static FAILING: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Let every pull of the shared folder `scope` fail, until `None`.
pub(super) fn fail_pulls_of(scope: Option<&str>) {
    FAILING.with(|failing| *failing.borrow_mut() = scope.map(str::to_string));
}

pub(super) fn pulling(scope: &str) -> AppResult<()> {
    if FAILING.with(|failing| failing.borrow().as_deref() == Some(scope)) {
        return Err(AppError::InvalidArg("this pull fails in a test".into()));
    }
    Ok(())
}

thread_local! {
    /// How many items this thread's pulls received with their content.
    static CONTENT_PULLED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn content_pulled(items: usize) {
    CONTENT_PULLED.with(|n| n.set(n.get() + items));
}

/// How many items came with their content since the last call.
pub(super) fn take_content_pulled() -> usize {
    CONTENT_PULLED.with(|n| n.replace(0))
}

thread_local! {
    /// How many requests for content this thread's pulls made.
    static FETCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many items each commit of this thread's pulls wrote.
    static COMMITS: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

thread_local! {
    /// Runs once, right before the next request for content.
    static BEFORE_FETCH: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

/// Run `hook` right before the next request for content: another device's
/// revision landing between a pull's listing and its fetch.
pub(super) fn before_next_fetch(hook: impl FnOnce() + 'static) {
    BEFORE_FETCH.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
}

pub(super) fn fetching() {
    FETCHES.with(|n| n.set(n.get() + 1));
    if let Some(hook) = BEFORE_FETCH.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}

/// How many requests for content were made since the last call.
pub(super) fn take_fetches() -> usize {
    FETCHES.with(|n| n.replace(0))
}

pub(super) fn wrote(items: usize) {
    COMMITS.with(|commits| commits.borrow_mut().push(items));
}

/// How many items each commit since the last call wrote.
pub(super) fn take_commits() -> Vec<usize> {
    COMMITS.with(|commits| std::mem::take(&mut *commits.borrow_mut()))
}

thread_local! {
    /// How many steps this thread's syncs ran to upgrade a space's format.
    static UPGRADES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn upgrading() {
    UPGRADES.with(|n| n.set(n.get() + 1));
}

/// How many upgrade steps ran since the last call.
pub(super) fn take_upgrades() -> usize {
    UPGRADES.with(|n| n.replace(0))
}

thread_local! {
    /// Runs once, right before the next transaction a push sends.
    static BEFORE_COMMIT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

/// Run `hook` right before the next transaction a push sends: another
/// device's revision landing between the push's fetch and its commit.
pub(super) fn before_next_commit(hook: impl FnOnce() + 'static) {
    BEFORE_COMMIT.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
}

pub(super) fn committing() {
    if let Some(hook) = BEFORE_COMMIT.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}

thread_local! {
    /// Runs once, right before the next request that finishes a move.
    static BEFORE_MOVE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

type Leaving = Box<dyn FnOnce() -> Result<(), EtebaseError>>;

thread_local! {
    /// Runs once, right before the next request that leaves a shared folder.
    static BEFORE_LEAVE: std::cell::RefCell<Option<Leaving>> = const { std::cell::RefCell::new(None) };
}

/// Run `hook` right before the next request that leaves a shared folder. Its
/// error takes the place of the request.
pub(super) fn before_next_leave(hook: impl FnOnce() -> Result<(), EtebaseError> + 'static) {
    BEFORE_LEAVE.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
}

pub(crate) fn leaving() -> Result<(), EtebaseError> {
    match BEFORE_LEAVE.with(|slot| slot.borrow_mut().take()) {
        Some(hook) => hook(),
        None => Ok(()),
    }
}

/// [`before_next_commit`] for the request that sends a move.
pub(super) fn before_next_move(hook: impl FnOnce() + 'static) {
    BEFORE_MOVE.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
}

pub(super) fn moving() {
    if let Some(hook) = BEFORE_MOVE.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}

/// How a body past the limit set with [`limit_bodies`] is refused.
#[derive(Clone, Copy, Debug)]
pub(super) enum Refusal {
    /// A proxy in front of the server: a bare 413.
    Proxy,
    /// The server's own body limit.
    Server,
    /// A plan's limit on the size of one item.
    Plan,
    /// Not refused at all: the connection is gone.
    Cut,
}

thread_local! {
    /// The largest body this thread's pushes may send, see [`limit_bodies`].
    static BODY_LIMIT: std::cell::Cell<Option<(usize, Refusal)>> = const { std::cell::Cell::new(None) };
    /// What this thread's pushes sent since the last [`take_bodies`]: how
    /// many items each request named, and whether it was refused for size.
    static BODIES: std::cell::RefCell<Vec<(usize, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Refuse every push request whose items weigh more than `bytes`, as
/// `refusal` would, until `None`.
pub(super) fn limit_bodies(limit: Option<(usize, Refusal)>) {
    BODY_LIMIT.with(|l| l.set(limit));
    BODIES.with(|b| b.borrow_mut().clear());
}

/// A push is about to send `items` that weigh `bytes`: the refusal it gets
/// instead, if any.
pub(super) fn sending(items: usize, bytes: impl FnOnce() -> usize) -> Option<EtebaseError> {
    let (limit, refusal) = BODY_LIMIT.with(|l| l.get())?;
    let refused = bytes() > limit;
    BODIES.with(|b| b.borrow_mut().push((items, refused)));
    refused.then(|| match refusal {
        Refusal::Proxy => EtebaseError::TooLarge("HTTP error 413! Detail: 'null'".into()),
        Refusal::Server => EtebaseError::Refused {
            status: 413,
            code: "bad_request".into(),
            detail: "length limit exceeded".into(),
        },
        Refusal::Plan => EtebaseError::Refused {
            status: 402,
            code: etebase::refusal::ITEM_TOO_LARGE.into(),
            detail: "This is larger than the plan allows.".into(),
        },
        Refusal::Cut => EtebaseError::Connection("cut off".into()),
    })
}

/// What the pushes sent since the last call, see [`sending`].
pub(super) fn take_bodies() -> Vec<(usize, bool)> {
    BODIES.with(|b| std::mem::take(&mut *b.borrow_mut()))
}
