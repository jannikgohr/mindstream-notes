//! Links between notes, read from Markdown bodies in one query, so the link
//! graph and backlinks don't load each note on its own.
use std::collections::HashSet;

use rusqlite::{Connection, ToSql};
use serde::{Deserialize, Serialize};

use crate::error::AppResult;

pub fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_string())
}

const PREFIX: &str = "](mindstream://note/";

#[derive(Debug, Serialize, PartialEq)]
pub struct NoteLinks {
    pub id: String,
    /// The `modified` the links were read at, so a caller can cache them.
    pub modified: String,
    /// Each linked note ID once, in order of first appearance.
    pub targets: Vec<String>,
}

/// The note IDs a Markdown body links to.
pub fn link_targets(body: &str) -> Vec<String> {
    let mut targets: Vec<String> = Vec::new();
    for (start, _) in body.match_indices(PREFIX) {
        let rest = &body[start + PREFIX.len()..];
        let end = rest
            .find(|c: char| c == ')' || c.is_whitespace())
            .unwrap_or(rest.len());
        if end == 0 || !rest[end..].starts_with(')') {
            continue;
        }
        let id = percent_decode(&rest[..end]);
        if !targets.contains(&id) {
            targets.push(id);
        }
    }
    targets
}

/// The links of every Markdown note outside the trash.
pub fn list(conn: &Connection) -> AppResult<Vec<NoteLinks>> {
    let mut stmt =
        conn.prepare("SELECT id, modified, body FROM active_notes WHERE note_kind = 'markdown'")?;
    let rows = stmt.query_map([], |row| {
        let body: String = row.get(2)?;
        Ok(NoteLinks {
            id: row.get(0)?,
            modified: row.get::<_, i64>(1).map(crate::time::to_rfc3339)?,
            targets: link_targets(&body),
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Which notes' links to read: those `of`, and those linking to one in `linking_to`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Around {
    pub of: Vec<String>,
    pub linking_to: Vec<String>,
}

/// Every Markdown note's links, or with `around` only those it names.
pub fn read(conn: &Connection, around: Option<Around>) -> AppResult<Vec<NoteLinks>> {
    match around {
        Some(around) => self::around(conn, &around.of, &around.linking_to),
        None => list(conn),
    }
}

/// The links of the Markdown notes in `of`, and of every Markdown note that
/// links to one in `linking_to`, outside the trash.
pub fn around(
    conn: &Connection,
    of: &[String],
    linking_to: &[String],
) -> AppResult<Vec<NoteLinks>> {
    // The trigram index finds the bodies that mention an ID, so this reads a
    // few bodies instead of every one. An ID's last 12 characters find the
    // same bodies at a tenth of the cost. An ID it can't find that way
    // (shorter than a trigram, or escaped in a link) reads every body. A link
    // that escapes a plain letter or digit there is missed: nothing writes one.
    let indexed = linking_to.iter().all(|id| {
        id.len() >= 3
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.~".contains(&b))
    });
    let of_json = serde_json::to_string(of).unwrap_or_default();
    // Indexed IDs are ASCII, so the byte slice is on a character boundary.
    let mentions = linking_to
        .iter()
        .filter(|_| indexed)
        .map(|id| format!("\"{}\"", &id[id.len().saturating_sub(12)..]))
        .collect::<Vec<_>>()
        .join(" OR ");
    let mut args: Vec<&dyn ToSql> = vec![&of_json];
    let mentioning = if mentions.is_empty() {
        ""
    } else {
        args.push(&mentions);
        // The sidebar asks after each autosave, so a note still to be indexed
        // is read here instead of being indexed first.
        " UNION SELECT notes.id FROM notes JOIN note_search
                ON notes.rowid = note_search.rowid WHERE note_search MATCH ?2
          UNION SELECT notes.id FROM note_search_stale s CROSS JOIN notes
                ON notes.rowid = s.note"
    };
    // CROSS JOIN keeps SQLite from scanning the view first.
    let sql = if indexed {
        format!(
            "SELECT a.id, a.modified, a.body
             FROM (SELECT value AS id FROM json_each(?1){mentioning}) c
             CROSS JOIN active_notes a ON a.id = c.id
             WHERE a.note_kind = 'markdown'"
        )
    } else {
        args.clear();
        "SELECT id, modified, body FROM active_notes WHERE note_kind = 'markdown'".into()
    };
    let mut stmt = conn.prepare(&sql)?;
    let wanted: HashSet<&str> = of.iter().map(String::as_str).collect();
    let linked: HashSet<&str> = linking_to.iter().map(String::as_str).collect();
    let mut found = Vec::new();
    let mut rows = stmt.query(args.as_slice())?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let targets = link_targets(&row.get::<_, String>(2)?);
        if wanted.contains(id.as_str()) || targets.iter().any(|t| linked.contains(t.as_str())) {
            found.push(NoteLinks {
                id,
                modified: row.get::<_, i64>(1).map(crate::time::to_rfc3339)?,
                targets,
            });
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    fn note(conn: &Connection, id: &str, body: &str) {
        conn.execute(
            "INSERT INTO notes (id, title, body, created, modified) VALUES (?1, ?1, ?2, 1, 1)",
            params![id, body],
        )
        .unwrap();
    }

    fn ids(links: Vec<NoteLinks>) -> Vec<String> {
        let mut ids: Vec<String> = links.into_iter().map(|l| l.id).collect();
        ids.sort();
        ids
    }

    #[test]
    fn around_reads_the_given_notes_and_those_linking_to_others() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let link = |id: &str| format!("[x](mindstream://note/{id})");
        note(&conn, "note_focus", &link("note_out"));
        note(&conn, "note_out", "");
        note(&conn, "note_in", &link("note_focus"));
        // Names the focus without linking to it.
        note(&conn, "note_mention", "note_focus");
        note(&conn, "note_far", &link("note_in"));
        note(&conn, "b", &link("a"));
        note(&conn, "note_board", &link("note_focus"));
        conn.execute(
            "UPDATE notes SET note_kind = 'kanban' WHERE id = 'note_board'",
            [],
        )
        .unwrap();
        note(&conn, "a", "");
        let both = [String::from("note_focus")];

        assert_eq!(
            ids(around(&conn, &both, &both).unwrap()),
            ["note_focus", "note_in"]
        );
        assert_eq!(
            ids(around(&conn, &["note_out".into(), "note_in".into()], &[]).unwrap()),
            ["note_in", "note_out"]
        );
        // Too short for the trigram index, or never in a link unescaped.
        assert_eq!(ids(around(&conn, &[], &["a".into()]).unwrap()), ["b"]);
        assert!(around(&conn, &[], &["note-üüüüüüüüx".into()])
            .unwrap()
            .is_empty());
        let found = around(&conn, &[], &["note_in".into()]).unwrap();
        assert_eq!(found[0].targets, ["note_in"]);

        // A link saved a moment ago, which the search index lacks.
        for (body, linking) in [(link("note_out"), vec!["note_far"]), (link("a"), vec![])] {
            conn.execute("UPDATE notes SET body = ?1 WHERE id = 'note_far'", [body])
                .unwrap();
            assert_eq!(
                ids(around(&conn, &[], &["note_out".into()]).unwrap()),
                [linking, vec!["note_focus"]].concat()
            );
        }
    }

    #[test]
    fn reads_note_links_once_each_and_skips_other_links() {
        assert_eq!(
            link_targets(
                "[A](mindstream://note/a) [B](mindstream://note/a%20b) [A again](mindstream://note/a) \
                 [web](https://x.y) [user](mindstream://user/u) [cut](mindstream://note/c d) \
                 [empty](mindstream://note/)"
            ),
            ["a", "a b"]
        );
    }
}
