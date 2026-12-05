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
mod feed;
mod fixtures;
mod foreign_parent;
mod old_vault;
mod protocol_check;
mod push;
mod quarantine;
mod space_format;
mod stable_assets;
mod stale_body;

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
