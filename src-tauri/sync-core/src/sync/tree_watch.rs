//! Whether a sync changed what the file tree shows.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, PoisonError};

use mindstream_storage_core::{collections, notes};

use crate::db::Db;

/// A hash of the folders and note summaries the tree is drawn from. `None`
/// when they could not be read.
fn fingerprint(db: &Db) -> Option<u64> {
    let json = db
        .with_conn_mut(|conn| {
            let tx = conn.transaction()?;
            let tree = (collections::list(&tx)?, notes::list(&tx, true)?);
            tx.commit()?;
            Ok(serde_json::to_vec(&tree).ok())
        })
        .ok()??;
    let mut hasher = DefaultHasher::new();
    json.hash(&mut hasher);
    Some(hasher.finish())
}

/// The tree as a sync last saw it, so that the next sync can tell the window
/// whether to reload it. A sync can change the tree and then fail.
#[derive(Default)]
pub struct TreeWatch(Mutex<Option<u64>>);

impl TreeWatch {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// Whether the tree changed since the last call, or cannot be read.
    pub fn moved(&self, db: &Db) -> bool {
        let now = fingerprint(db);
        let mut last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let moved = now.is_none() || *last != now;
        *last = now;
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_moves_only_when_the_tree_does() {
        let db = crate::db::open_memory_for_tests();
        db.with_conn(|conn| {
            conn.execute("INSERT INTO notes (id, title, body, position, created, modified) VALUES ('note', 'Note', 'body', 0, 1, 1)", [])?;
            Ok(())
        }).unwrap();
        let before = fingerprint(&db);
        assert!(before.is_some());
        assert_eq!(fingerprint(&db), before);

        // The body is not in the tree.
        db.with_conn(|conn| {
            conn.execute("UPDATE notes SET body = 'edited' WHERE id = 'note'", [])?;
            Ok(())
        })
        .unwrap();
        assert_eq!(fingerprint(&db), before);

        db.with_conn(|conn| {
            mindstream_storage_core::sync_items::live_for_tests(
                conn, "notes", "note", "uid", "etag",
            );
            Ok(())
        })
        .unwrap();
        assert_ne!(fingerprint(&db), before);
    }

    #[test]
    fn a_tree_change_is_reported_by_the_next_look_whenever_it_happened() {
        let db = crate::db::open_memory_for_tests();
        let watch = TreeWatch::new();
        assert!(watch.moved(&db));
        assert!(!watch.moved(&db));

        // Pulled by a sync that failed afterwards.
        db.with_conn(|conn| {
            conn.execute("INSERT INTO notes (id, title, body, position, created, modified) VALUES ('note', 'Note', '', 0, 1, 1)", [])?;
            Ok(())
        })
        .unwrap();
        assert!(watch.moved(&db));
        assert!(!watch.moved(&db));
    }
}
