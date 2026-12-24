//! Batched SQLite writes for an import run.
//!
//! Deliberately bypasses [`crate::notes::create`]. That helper runs a
//! `MAX(position)` query and then re-reads the row it just wrote, which is
//! two extra round trips per note — invisible when a human creates one note,
//! ruinous across a million. Here the position counters live in memory and
//! nothing is read back.
//!
//! Work is written in batches, so an import holds one batch in memory at a
//! time. [`super::run_import`] commits each batch as it goes. The app and the
//! browser both run [`super::run_import_in_one_transaction`] instead, where
//! each batch writes inside the one transaction that covers the whole run, so
//! a stopped import leaves nothing.

use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::AppResult;
use crate::notes::NoteKind;

use super::model::{AttachmentRef, FolderIndex, StagedNote};
use super::ImportStore;

/// One write step's transaction: its own, or the caller's when one is already
/// open. A nested `BEGIN` would fail, and a savepoint would keep a statement
/// journal in memory for the whole batch.
enum Batch<'c> {
    Own(rusqlite::Transaction<'c>),
    Shared(&'c Connection),
}

impl<'c> Batch<'c> {
    fn begin(conn: &'c mut Connection) -> AppResult<Self> {
        Ok(if conn.is_autocommit() {
            Batch::Own(conn.transaction()?)
        } else {
            Batch::Shared(conn)
        })
    }

    /// Commit a transaction of its own; the caller commits a shared one.
    fn commit(self) -> AppResult<()> {
        if let Batch::Own(tx) = self {
            tx.commit()?;
        }
        Ok(())
    }
}

impl std::ops::Deref for Batch<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        match self {
            Batch::Own(tx) => tx,
            Batch::Shared(conn) => conn,
        }
    }
}

/// A note ready to be written, with its attachment bytes already read.
pub struct PreparedNote {
    pub note: StagedNote,
    /// `(reference, bytes)` pairs. The body still carries each reference's
    /// placeholder; the writer swaps in the asset id it settles on, which may
    /// be an existing one if the bytes are already stored.
    pub attachments: Vec<(AttachmentRef, Vec<u8>)>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct BatchOutcome {
    pub notes: usize,
    pub attachments: usize,
    pub attachments_deduplicated: usize,
}

/// Tracks the next free position per parent folder across the whole run.
///
/// Seeded from the database the first time a parent is seen — the destination
/// folder may already hold notes — and incremented in memory after that.
#[derive(Default)]
pub struct PositionCounters {
    next: HashMap<Option<String>, i64>,
}

impl PositionCounters {
    fn take(&mut self, conn: &Connection, parent: Option<&str>, table: &str) -> AppResult<i64> {
        let key = parent.map(str::to_string);
        if let Some(slot) = self.next.get_mut(&key) {
            let value = *slot;
            *slot += 1;
            return Ok(value);
        }
        let sql = match parent {
            Some(_) => format!("SELECT MAX(position) FROM {table} WHERE parent_collection_id = ?1"),
            None => format!("SELECT MAX(position) FROM {table} WHERE parent_collection_id IS NULL"),
        };
        let max: Option<i64> = match parent {
            Some(id) => conn
                .query_row(&sql, params![id], |r| r.get(0))
                .optional()?
                .flatten(),
            None => conn.query_row(&sql, [], |r| r.get(0)).optional()?.flatten(),
        };
        let start = max.unwrap_or(-1) + 1;
        self.next.insert(key, start + 1);
        Ok(start)
    }
}

/// Create every folder the source described, in one transaction.
///
/// `destination` is the collection the whole import lands under (`None` for
/// the vault root). Folders arrive parent-before-child from the index pass, so
/// a single ordered insert satisfies the foreign key.
pub fn write_folders(
    store: &impl ImportStore,
    folders: &[FolderIndex],
    destination: Option<&str>,
    scope: Option<&str>,
) -> AppResult<usize> {
    if folders.is_empty() {
        return Ok(0);
    }
    store.with_conn_mut(|conn| {
        let tx = Batch::begin(conn)?;
        let now = crate::time::now_ms();
        let mut positions = PositionCounters::default();
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO collections(id, parent_collection_id, name, position,
                                         created, modified, space_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
            )?;
            for folder in folders {
                let parent = folder.parent_id.as_deref().or(destination);
                let position = positions.take(&tx, parent, "collections")?;
                stmt.execute(params![
                    folder.id,
                    parent,
                    folder.name,
                    position,
                    now,
                    crate::spaces::id(scope),
                ])?;
            }
        }
        tx.commit()?;
        Ok(folders.len())
    })
}

/// Run `insert`, which adds notes and edits only those, with the search
/// trigger set aside, then index them with their tags in one statement. FTS5
/// flushes its pending index at every statement savepoint, and a tag added
/// later reindexes the whole body. The trigger returns in the same transaction.
pub(crate) fn index_search_after<T>(
    conn: &Connection,
    insert: impl FnOnce() -> AppResult<T>,
) -> AppResult<T> {
    let trigger: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE type = 'trigger' AND name = 'note_search_insert'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let Some(trigger) = trigger else {
        return insert();
    };
    let last_rowid: i64 =
        conn.query_row("SELECT COALESCE(MAX(rowid), 0) FROM notes", [], |row| {
            row.get(0)
        })?;
    conn.execute_batch("DROP TRIGGER note_search_insert")?;
    let inserted = insert().and_then(|value| {
        // What the insert trigger and then each tag trigger would leave.
        conn.execute(
            "INSERT INTO note_search(rowid, title, body, tags)
             SELECT rowid, nfc(title),
                    nfc(CASE WHEN note_kind IN ('pdf', 'ink') THEN COALESCE(pdf_text, '') ELSE body END),
                    nfc(COALESCE((SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = notes.id), ''))
             FROM notes WHERE rowid > ?1 ORDER BY rowid",
            [last_rowid],
        )?;
        Ok(value)
    });
    // A failure such as a full disk can roll the whole transaction back, and
    // the trigger with it. The insert's error is then the one to report.
    let restored = conn.execute_batch(&trigger);
    let value = inserted?;
    restored?;
    Ok(value)
}

/// Write one batch of notes, their tags, and their attachments.
pub fn write_batch(
    store: &impl ImportStore,
    batch: Vec<PreparedNote>,
    destination: Option<&str>,
    scope: Option<&str>,
    positions: &mut PositionCounters,
) -> AppResult<BatchOutcome> {
    if batch.is_empty() {
        return Ok(BatchOutcome::default());
    }
    store.with_conn_mut(|conn| {
        let tx = Batch::begin(conn)?;
        let outcome = index_search_after(&tx, || {
            write_notes(&tx, batch, destination, scope, positions)
        })?;
        tx.commit()?;
        Ok(outcome)
    })
}

fn write_notes(
    tx: &Connection,
    batch: Vec<PreparedNote>,
    destination: Option<&str>,
    scope: Option<&str>,
    positions: &mut PositionCounters,
) -> AppResult<BatchOutcome> {
    let now = crate::time::now_ms();
    let mut outcome = BatchOutcome::default();

    for prepared in batch {
        let note = &prepared.note;
        let parent = note.folder_id.as_deref().or(destination);
        let position = positions.take(tx, parent, "notes")?;
        // A source can carry a time from before 1970, which no column takes.
        let time = |value: &Option<String>| {
            value
                .as_deref()
                .and_then(crate::time::from_rfc3339)
                .filter(|ms| *ms > 0)
        };
        let created = time(&note.created).unwrap_or(now);
        let modified = time(&note.modified).unwrap_or(created);

        // yrs_state is left empty exactly as notes::create leaves it: the
        // editor hydrates a Y.Doc from the body on first open. Seeding one
        // per note here would cost a CRDT encode for every note in the
        // vault to produce state the editor may never look at.
        tx.prepare_cached(
            "INSERT INTO notes(id, parent_collection_id, title, body, position,
                               created, modified, note_kind, space_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?
        .execute(params![
            note.note_id,
            parent,
            note.title,
            note.body,
            position,
            created,
            modified,
            NoteKind::Markdown,
            crate::spaces::id(scope),
        ])?;

        for tag in &note.tags {
            tx.prepare_cached("INSERT OR IGNORE INTO note_tags(note_id, tag) VALUES (?1, ?2)")?
                .execute(params![note.note_id, tag])?;
        }

        if !prepared.attachments.is_empty() {
            let stored = store_attachments(tx, note, &prepared.attachments)?;
            outcome.attachments += stored.written;
            outcome.attachments_deduplicated += stored.deduplicated;
        }
        outcome.notes += 1;
    }

    Ok(outcome)
}

struct StoredAttachments {
    written: usize,
    deduplicated: usize,
}

/// Store each attachment and patch the body to point at the asset ids.
///
/// This runs after the note row exists because `store_deduped` writes a
/// reference row against it. Notes without attachments — the overwhelming
/// majority in a wiki-scale import — never reach here and cost exactly one
/// INSERT.
fn store_attachments(
    conn: &Connection,
    note: &StagedNote,
    attachments: &[(AttachmentRef, Vec<u8>)],
) -> AppResult<StoredAttachments> {
    let mut body = note.body.clone();
    let mut written = 0usize;
    let mut deduplicated = 0usize;

    for (reference, bytes) in attachments {
        let stored =
            crate::assets::store_deduped(conn, &note.note_id, &reference.mime_type, bytes)?;
        if stored.deduplicated {
            deduplicated += 1;
        } else {
            written += 1;
        }
        body = replace_link_target(
            &body,
            &reference.placeholder,
            &format!("asset:mindstream/{}", stored.id),
        );
    }

    conn.execute(
        "UPDATE notes SET body = ?1 WHERE id = ?2",
        params![body, note.note_id],
    )?;
    Ok(StoredAttachments {
        written,
        deduplicated,
    })
}

/// Swap a link's *target* for `replacement`, leaving its text alone.
///
/// A plain `str::replace` is wrong here, and quietly so: `![pic.png](pic.png)`
/// — which is exactly what an Obsidian `![[pic.png]]` embed expands to — would
/// have its alt text rewritten into an asset URL too. Anchoring on the `](`
/// that opens a target, and requiring the match to end the target, confines
/// the edit to where it belongs.
///
/// Every occurrence is replaced, since a note may embed the same image twice.
fn replace_link_target(body: &str, target: &str, replacement: &str) -> String {
    super::links::rewrite_outside_code(body, |prose| {
        replace_prose_link_target(prose, target, replacement)
    })
}

fn replace_prose_link_target(body: &str, target: &str, replacement: &str) -> String {
    if target.is_empty() {
        return body.to_string();
    }
    let opener = format!("]({target}");
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find(&opener) {
        let after = &rest[at + opener.len()..];
        // A title can follow the target (`](a.png "Caption")`), so accept a
        // space as well as the closing paren.
        let ends_target = matches!(after.chars().next(), Some(')') | Some(' ') | Some('\t'));
        if !ends_target {
            let consumed = at + opener.len();
            out.push_str(&rest[..consumed]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..at]);
        out.push_str("](");
        out.push_str(replacement);
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Create the empty notes minted for link targets the source never defined.
pub fn write_placeholders(
    store: &impl ImportStore,
    placeholders: &[super::links::Placeholder],
    destination: Option<&str>,
    scope: Option<&str>,
    positions: &mut PositionCounters,
) -> AppResult<usize> {
    if placeholders.is_empty() {
        return Ok(0);
    }
    store.with_conn_mut(|conn| {
        let tx = Batch::begin(conn)?;
        let now = crate::time::now_ms();
        index_search_after(&tx, || {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO notes(id, parent_collection_id, title, body, position,
                                   created, modified, note_kind, space_id)
                 VALUES (?1, ?2, ?3, '', ?4, ?5, ?5, ?6, ?7)",
            )?;
            for placeholder in placeholders {
                let position = positions.take(&tx, destination, "notes")?;
                let title = if placeholder.title.is_empty() {
                    "Untitled"
                } else {
                    &placeholder.title
                };
                stmt.execute(params![
                    placeholder.note_id,
                    destination,
                    title,
                    position,
                    now,
                    NoteKind::Markdown,
                    crate::spaces::id(scope),
                ])?;
            }
            Ok(())
        })?;
        tx.commit()?;
        Ok(placeholders.len())
    })
}

#[cfg(test)]
mod tests {
    use super::replace_link_target;

    #[test]
    fn replaces_every_exact_target_without_changing_link_text() {
        let body = "![pic.png](pic.png) and [download](pic.png)";

        assert_eq!(
            replace_link_target(body, "pic.png", "asset:mindstream/asset-1"),
            "![pic.png](asset:mindstream/asset-1) and [download](asset:mindstream/asset-1)"
        );
    }

    #[test]
    fn preserves_an_optional_markdown_link_title() {
        assert_eq!(
            replace_link_target(
                "![diagram](diagram.svg \"Architecture\")",
                "diagram.svg",
                "asset:mindstream/asset-2"
            ),
            "![diagram](asset:mindstream/asset-2 \"Architecture\")"
        );
    }

    #[test]
    fn does_not_replace_a_longer_target_with_the_same_prefix() {
        let body = "![small](pic.png) ![large](pic.png.large)";

        assert_eq!(
            replace_link_target(body, "pic.png", "asset:mindstream/asset-3"),
            "![small](asset:mindstream/asset-3) ![large](pic.png.large)"
        );
    }

    #[test]
    fn leaves_code_and_escaped_links_untouched() {
        let body = "`![inline](pic.png)`\n```md\n![fenced](pic.png)\n```\n\\![escaped](pic.png)\n![prose](pic.png)";

        assert_eq!(
            replace_link_target(body, "pic.png", "asset:mindstream/asset-4"),
            "`![inline](pic.png)`\n```md\n![fenced](pic.png)\n```\n\\![escaped](pic.png)\n![prose](asset:mindstream/asset-4)"
        );
    }

    #[test]
    fn an_empty_target_is_a_no_op() {
        let body = "[empty]() and [other](file.txt)";

        assert_eq!(replace_link_target(body, "", "replacement"), body);
    }
}
