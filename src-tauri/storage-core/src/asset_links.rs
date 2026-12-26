//! Which notes name which attachments, for a pull that brings attachments
//! after the notes that show them.
//!
//! Finding the notes that name one attachment means reading every note, and
//! decoding every drawing. A pull can bring a thousand attachments, so it
//! reads the notes once and keeps what they name. A note written meanwhile
//! is read again: the database numbers every write to a note's content
//! (`change_seq`).

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection};

use crate::assets::{count_asset_refs, shown_in};
use crate::error::AppResult;

/// What each note names, as [`crate::assets::register_body_refs`] reads it.
#[derive(Default)]
pub struct AssetLinks {
    /// The number of the last write read. `None` before the first.
    read_to: Option<i64>,
    /// The notes that name an attachment, of every space: a note can move to
    /// another without a write that is numbered.
    named: HashMap<String, HashSet<String>>,
}

impl AssetLinks {
    /// Give every note of the space `space_id` that names the attachment
    /// `asset_id` its row in `asset_refs`. The attachment is in that space.
    pub fn register(&mut self, conn: &Connection, space_id: &str, asset_id: &str) -> AppResult<()> {
        self.catch_up(conn)?;
        let naming = self
            .named
            .iter()
            .filter(|(_, assets)| assets.contains(asset_id));
        for (note_id, _) in naming {
            conn.execute(
                "INSERT OR IGNORE INTO asset_refs (asset_id, note_id)
                 SELECT ?1, id FROM notes WHERE id = ?2 AND space_id = ?3",
                params![asset_id, note_id, space_id],
            )?;
        }
        Ok(())
    }

    /// Read the notes written since the last call, all of them the first time.
    /// Returns how many that were.
    fn catch_up(&mut self, conn: &Connection) -> AppResult<usize> {
        let last: i64 =
            conn.query_row("SELECT value FROM note_change_counter", [], |r| r.get(0))?;
        if self.read_to == Some(last) {
            return Ok(0);
        }
        // The first read takes the rows as they lie, the index on
        // `change_seq` would jump between them.
        let written = match self.read_to {
            None => "?1 IS NULL",
            Some(_) => "change_seq > ?1",
        };
        let mut stmt = conn.prepare(&format!(
            "SELECT id, body, note_kind IN ('ink', 'pdf', 'freeform'),
                    CASE WHEN note_kind IN ('ink', 'pdf', 'freeform') THEN yrs_state END
               FROM notes WHERE {written}"
        ))?;
        let mut rows = stmt.query(params![self.read_to])?;
        let mut read = 0;
        while let Some(row) = rows.next()? {
            read += 1;
            let id = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
            let assets = names(
                row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?,
                row.get(2)?,
                row.get_ref(3)?
                    .as_blob_or_null()
                    .map_err(rusqlite::Error::from)?,
            );
            if assets.is_empty() {
                self.named.remove(id);
            } else {
                self.named.insert(id.to_string(), assets);
            }
        }
        self.read_to = Some(last);
        Ok(read)
    }
}

fn names(body: &str, drawn: bool, state: Option<&[u8]>) -> HashSet<String> {
    if drawn {
        return shown_in(body, state);
    }
    // Most notes name none, and parsing a body costs far more than this.
    if !body.contains("asset:mindstream/") && !body.contains("pdfAssetId") {
        return HashSet::new();
    }
    let mut counts = HashMap::new();
    count_asset_refs(body, &mut counts);
    counts.into_keys().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory_for_tests;

    fn write_note(c: &Connection, id: &str, body: &str) {
        c.execute(
            "INSERT INTO notes (id, title, body, created, modified) VALUES (?1, ?1, ?2, 1, 1)
             ON CONFLICT (id) DO UPDATE SET body = excluded.body",
            params![id, body],
        )
        .unwrap();
    }

    #[test]
    fn notes_are_read_once_and_again_when_written() {
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            let shows = |asset: &str| format!("![picture](asset:mindstream/{asset})");
            c.execute(
                "INSERT INTO spaces (id, kind, collection_uid) VALUES ('s', 'shared', 's')",
                [],
            )?;
            for id in ["a", "b", "moved", "gone"] {
                write_note(c, id, &shows("asset_1"));
            }
            write_note(c, "plain", "asset_1");
            c.execute(
                "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                                     content_hash)
                 VALUES ('asset_1', 'a', 'image/png', x'01', 1, 1, 1, 'h'),
                        ('asset_2', 'a', 'image/png', x'01', 1, 1, 1, 'h')",
                [],
            )?;
            let mut links = AssetLinks::default();
            assert_eq!(links.catch_up(c)?, 5);

            c.execute("DELETE FROM notes WHERE id = 'gone'", [])?;
            c.execute("UPDATE notes SET space_id = 's' WHERE id = 'moved'", [])?;
            write_note(c, "b", &shows("asset_2"));
            write_note(c, "late", &shows("asset_1"));
            assert_eq!(links.catch_up(c)?, 2);

            links.register(c, crate::spaces::VAULT, "asset_1")?;
            links.register(c, crate::spaces::VAULT, "asset_2")?;
            assert_eq!(links.catch_up(c)?, 0);
            let refs: Vec<(String, String)> = c
                .prepare("SELECT asset_id, note_id FROM asset_refs ORDER BY 1, 2")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let expected = [("asset_1", "a"), ("asset_1", "late"), ("asset_2", "b")];
            assert_eq!(refs, expected.map(|(a, n)| (a.to_string(), n.to_string())));
            Ok(())
        })
        .unwrap();
    }
}
