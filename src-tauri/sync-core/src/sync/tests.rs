//! Unit tests for the sync loop, grouped to mirror the modules they cover.

use super::collab_room::*;
use super::*;
use crate::db::open_memory_for_tests;

mod apply_assets;
mod apply_folders;
mod apply_notes;
mod changes;
mod claim;
mod collab_room;
mod collections;
mod favourites;
mod fixtures;
mod foreign_parent;
mod plugin_data;
mod push;
mod quarantine;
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
