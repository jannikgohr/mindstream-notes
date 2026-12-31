//! Which versions of each note kind this app reads and writes, and the
//! database rule that keeps it from writing any other.
//!
//! A note's `payload_schema` names the shape of its body, editor state and
//! plugin data. NULL is a note no app gave a version: every note 0.5.0 and
//! 0.5.1 wrote, and every note this version writes but Folio notes and boards.
//! A note of a version this app does not know is read-only here: its body,
//! state, plugin data and version are written only by a pull
//! ([`write_pulled`]). Its name, place, tags and trash stay writable.
//!
//! [`install`] puts the rule on a connection as a temporary trigger, so that
//! each app brings its own list and a write path that forgets the rule fails
//! anyway. `migrations::run` installs it, so every connection that opens a
//! vault has it.

use rusqlite::{Connection, OptionalExtension};

use crate::error::{AppError, AppResult};

/// Why a write was refused, for the UI to translate.
pub const REASON: &str = "note_schema_unknown";

/// The highest version of each built-in kind this app reads and writes;
/// every version from 1 up to it is known. 0.4 stamped 2 on every note it
/// pushed, so 2 is still the classic shape.
const KNOWN: &[(&str, i64)] = &[
    ("markdown", FOLIO),
    ("freeform", 2),
    ("ink", 2),
    ("pdf", 2),
    ("kanban", BOARD),
];

/// The version of a Markdown note whose state is a Folio block tree, not
/// y-prosemirror's fragment.
pub const FOLIO: i64 = 3;

/// The version of a board whose descriptions, labels and people merge entry
/// by entry. See `src/lib/kanban/kanban-yjs.ts` for what it adds.
pub const BOARD: i64 = 3;

/// Whether two states of a note of `kind` merge although their versions
/// differ. A board of version 3 holds one of version 2 as it was. A later
/// version has to be added here by hand, if the same is true of it.
pub fn merges(kind: &str, a: Option<i64>, b: Option<i64>) -> bool {
    let holds_a_board =
        |version: Option<i64>| version.is_none_or(|version| (1..=BOARD).contains(&version));
    a == b || (kind == "kanban" && holds_a_board(a) && holds_a_board(b))
}

/// Whether a note of `kind` at `version` keeps a Folio block tree.
pub fn is_folio(kind: &str, version: Option<i64>) -> bool {
    kind == "markdown" && version == Some(FOLIO)
}

/// The same for every plugin note kind: a plugin's own document format is
/// the plugin's to version.
const KNOWN_PLUGIN: i64 = 2;

fn highest_known(kind: &str) -> i64 {
    KNOWN
        .iter()
        .find(|(known, _)| *known == kind)
        .map_or(KNOWN_PLUGIN, |(_, highest)| *highest)
}

/// Whether this app may write a note of `kind` at `version`.
pub fn is_known(kind: &str, version: Option<i64>) -> bool {
    version.is_none_or(|version| (1..=highest_known(kind)).contains(&version))
}

/// [`highest_known`] of the note row `row`, as SQL.
fn highest_known_sql(row: &str) -> String {
    let arms: String = KNOWN
        .iter()
        .map(|(kind, highest)| format!(" WHEN '{kind}' THEN {highest}"))
        .collect();
    format!("CASE {row}.note_kind{arms} ELSE {KNOWN_PLUGIN} END")
}

/// Whether this app may write the content of the note `id`. False for a
/// note that is not there.
pub fn content_writable(conn: &Connection, id: &str) -> AppResult<bool> {
    Ok(conn
        .query_row(
            "SELECT note_kind, payload_schema FROM notes WHERE id = ?1",
            [id],
            |r| Ok(is_known(&r.get::<_, String>(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or(false))
}

/// Put the rule on `conn`. Fails rather than leaving a connection without it.
pub fn install(conn: &Connection) -> AppResult<()> {
    let highest = highest_known_sql("old");
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE IF NOT EXISTS note_schema_pass (id TEXT PRIMARY KEY) STRICT;
         DROP TRIGGER IF EXISTS temp.note_schema_guard;
         CREATE TEMP TRIGGER note_schema_guard
         BEFORE UPDATE OF body, yrs_state, plugin_data_state, payload_schema ON main.notes
         WHEN NOT EXISTS (SELECT 1 FROM temp.note_schema_pass WHERE id = old.id)
          AND (new.payload_schema IS NOT old.payload_schema
               OR (old.payload_schema IS NOT NULL
                   AND old.payload_schema NOT BETWEEN 1 AND {highest}))
         BEGIN
             SELECT RAISE(ABORT, '{REASON}');
         END;"
    ))?;
    Ok(())
}

/// Run `write` past the rule for the notes `ids`. Only for a sync write that
/// stores a note as the server has it, or drops what this device holds of it
/// for the server's to come back.
pub fn write_pulled<'a, R>(
    conn: &Connection,
    ids: impl IntoIterator<Item = &'a str>,
    write: impl FnOnce() -> AppResult<R>,
) -> AppResult<R> {
    write_past(conn, ids, write)
}

/// Run `write` past the rule for the note `id`, to change its version. Only
/// for a conversion between two versions this app knows.
pub fn write_converted<R>(
    conn: &Connection,
    id: &str,
    write: impl FnOnce() -> AppResult<R>,
) -> AppResult<R> {
    write_past(conn, [id], write)
}

fn write_past<'a, R>(
    conn: &Connection,
    ids: impl IntoIterator<Item = &'a str>,
    write: impl FnOnce() -> AppResult<R>,
) -> AppResult<R> {
    let mut pass =
        conn.prepare_cached("INSERT OR IGNORE INTO temp.note_schema_pass (id) VALUES (?1)")?;
    for id in ids {
        pass.execute([id])?;
    }
    drop(pass);
    let written = write();
    conn.execute("DELETE FROM temp.note_schema_pass", [])?;
    written
}

/// The error for a note [`content_writable`] says no to.
pub(crate) fn unknown_version() -> AppError {
    AppError::Refused {
        reason: REASON,
        message: "This note was made by a newer version of Mindstream. Update the app to edit it."
            .into(),
    }
}

/// The refusal the trigger raised, as the error the app reports.
pub(crate) fn refusal(err: &rusqlite::Error) -> Option<AppError> {
    match err {
        rusqlite::Error::SqliteFailure(_, Some(message)) if message == REASON => {
            Some(unknown_version())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
