//! Sharing a folder.
//!
//! A shared folder is one collection on the server, of type
//! `mindstream.shared`. Its folders, notes and attachments are items in that
//! collection, told apart by the type in their metadata exactly as they are
//! in the vault. The collection's own metadata carries the folder's name,
//! which is what someone invited is shown before they answer. Its own
//! content is a small manifest naming the root folder. Who owns it is the
//! server's to say, see `Collection::owner`.
//!
//! So sharing is one invitation and one membership, and there is no state
//! in which someone holds part of a shared folder. An invite link is the
//! same invitation, addressed to whoever holds the link (see `links`).
//!
//! Locally a row belongs to a shared folder when its `space_id` is
//! that collection's uid. Sharing a folder re-homes its subtree: every
//! folder, note and attachment under the root is stamped with the uid and
//! detached from the vault (see `rehome_folder_subtree`), and `sync::scopes`
//! then pushes and pulls each shared collection with that routing. Items
//! created in or moved into a shared folder later inherit the scope at that
//! moment (the `collection_scope` lookups in `collections`, `notes` and
//! `assets`).

use std::collections::HashSet;

use chrono::Utc;
use etebase::managers::{CollectionInvitationManager, CollectionManager};
use etebase::{
    Account, Collection, CollectionAccessLevel, FetchOptions, InvitationPreview, ItemMetadata,
    SignedInvitation,
};
use mindstream_storage_core::sync_items::{has_live_sql, UNCHANGED};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::db::Db;
use crate::error::{AppError, AppResult, CommandResult};

/// The type of the one collection a shared folder is.
pub const COLLECTION_TYPE_SHARED: &str = "mindstream.shared";

mod incoming;
mod invite;
mod links;
mod local_state;
mod members;
#[cfg(test)]
mod permissions;
mod pins;
mod revoke;
mod space;
mod types;

pub use incoming::*;
pub use invite::*;
pub use links::*;
pub(crate) use local_state::*;
pub use members::*;
pub use pins::*;
pub use revoke::*;
pub(crate) use space::*;
pub use types::*;

#[cfg(test)]
mod tests;
