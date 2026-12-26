//! Applying pulled remote items to local SQLite.
//!
//! One submodule per kind, each deciding how a remote payload meets the
//! local row: CRDT merge for notes and their tags, last-write-wins
//! metadata for folders, plain overwrite for assets, signatures and
//! favourites. The `*_payload` variants take a decoded payload rather than
//! an etebase `Item` so the merge rules can be unit-tested without a live
//! account.

use super::*;

mod assets;
mod favourites;
mod folders;
mod notes;
mod signatures;

pub(in crate::sync) use assets::*;
pub(in crate::sync) use favourites::*;
pub(in crate::sync) use folders::*;
pub(in crate::sync) use notes::*;
pub(in crate::sync) use signatures::*;

/// Run `write` in a transaction of its own, or as part of the one `conn` is
/// in. A pull writes many items in one commit, and gives all of it up when
/// one of them fails (`pull::Applier::apply`).
pub(in crate::sync) fn in_transaction<T>(
    conn: &Connection,
    write: impl FnOnce(&Connection) -> AppResult<T>,
) -> AppResult<T> {
    if !conn.is_autocommit() {
        return write(conn);
    }
    let tx = conn.unchecked_transaction()?;
    let done = write(&tx)?;
    tx.commit()?;
    Ok(done)
}
