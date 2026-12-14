//! Example notes: the ones setup can add to a vault, and the ones a dev
//! build or a browser vault starts with. All are ordinary notes.
//!
//! Setup's notes come from `src/lib/onboarding/demo-notes/<slug>/<lang>.md`.
//! The editor turns each file into the document the note starts from (see
//! src/lib/onboarding/demo-notes.ts) and names it, because the notes link to
//! each other by id.

use rusqlite::Connection;
use serde::Deserialize;

use crate::collections::{self, CreateCollection};
use crate::error::{AppError, AppResult};
use crate::notes::{self, CreateNote};

pub const MAX_NOTES: usize = 32;
pub const MAX_TITLE: usize = 512;
pub const MAX_BODY: usize = 64 * 1024;
pub const MAX_STATE: usize = 1024 * 1024;

/// One demo note as the editor rendered it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DemoNote {
    /// `note_<uuid>`, as [`notes::create`] makes them.
    pub id: String,
    pub title: String,
    /// The markdown the editor serialised from `yrs_state`.
    pub body: String,
    /// The y-prosemirror document the note starts from.
    pub yrs_state: Vec<u8>,
}

impl DemoNote {
    pub fn validate(&self) -> AppResult<()> {
        let id_ok = self
            .id
            .strip_prefix("note_")
            .is_some_and(|uuid| uuid.len() == 36 && uuid::Uuid::parse_str(uuid).is_ok());
        if !id_ok
            || self.title.is_empty()
            || self.title.len() > MAX_TITLE
            || self.body.len() > MAX_BODY
            || self.yrs_state.len() > MAX_STATE
            || !crate::yrs_doc::has_editor_content(&self.yrs_state)
        {
            return Err(AppError::InvalidArg(format!(
                "invalid demo note {}",
                self.title
            )));
        }
        Ok(())
    }
}

/// Add the notes and return their ids in order. One that is there already
/// was added by this same request before, when setup was retried, and is
/// left as it is.
pub fn insert(conn: &Connection, demo: Vec<DemoNote>) -> AppResult<Vec<String>> {
    if demo.len() > MAX_NOTES {
        return Err(AppError::InvalidArg("too many demo notes".into()));
    }
    for note in &demo {
        note.validate()?;
    }
    for note in &demo {
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM notes WHERE id = ?1)",
            [&note.id],
            |row| row.get(0),
        )?;
        if !exists {
            notes::create_as(
                conn,
                note.id.clone(),
                markdown(&note.title, note.body.clone(), None),
                Some(note.yrs_state.clone()),
            )?;
        }
    }
    Ok(demo.into_iter().map(|note| note.id).collect())
}

fn markdown(title: &str, body: String, parent: Option<&str>) -> CreateNote {
    CreateNote {
        title: Some(title.into()),
        body: Some(body),
        parent_collection_id: parent.map(str::to_string),
        note_kind: None,
        tags: Vec::new(),
        plugin_data: None,
        folio: false,
    }
}

/// What a dev build or a browser vault starts with, so that it isn't empty.
pub fn seed(conn: &Connection) -> AppResult<()> {
    let folder = |name: &str| {
        collections::create(
            conn,
            CreateCollection {
                name: name.into(),
                parent_collection_id: None,
            },
        )
    };
    let work = folder("Work")?;
    let personal = folder("Personal")?;
    notes::create(conn, markdown("Welcome", WELCOME_BODY.into(), None))?;
    notes::create(
        conn,
        markdown(
            "Sprint planning",
            "# Sprint planning\n\n## Agenda\n\n1. Carry-over from last sprint\n2. Capacity check\n3. Commit\n".into(),
            Some(&work.id),
        ),
    )?;
    notes::create(
        conn,
        markdown(
            "Ideas",
            "# Ideas\n\n- Try a graph view\n- Backlinks panel\n- Daily notes\n".into(),
            Some(&personal.id),
        ),
    )?;
    Ok(())
}

const WELCOME_BODY: &str = "# Welcome\n\nThis is a **local-first** note-taking boilerplate built on Tauri v2, SvelteKit\n(SPA mode), Svelte 5 runes, dockview, and Milkdown's Crepe editor.\n\n- The left sidebar is the file tree\n- The right sidebar shows metadata for the active note\n- The middle area is a `dockview` instance — drag tabs to split panes\n\n> Notes now live in a SQLite database under your app data folder.\n";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yrs_doc::editor_state_for_tests;

    fn conn() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        crate::migrations::run(&mut conn).unwrap();
        conn
    }

    fn note(title: &str, text: &str) -> DemoNote {
        DemoNote {
            id: format!("note_{}", uuid::Uuid::new_v4()),
            title: title.into(),
            body: format!("{text}\n"),
            yrs_state: editor_state_for_tests(text),
        }
    }

    #[test]
    fn rejects_what_the_editor_cannot_have_made() {
        for bad in [
            note("", "Hello"),
            DemoNote {
                id: "demo_welcome_en_0011223344556677".into(),
                ..note("Welcome", "Hello")
            },
            DemoNote {
                id: "note_1".into(),
                ..note("Welcome", "Hello")
            },
            DemoNote {
                yrs_state: crate::yrs_doc::init_with_markdown("Hello"),
                ..note("Welcome", "Hello")
            },
            DemoNote {
                yrs_state: Vec::new(),
                ..note("Welcome", "Hello")
            },
        ] {
            assert!(bad.validate().is_err(), "accepted {}", bad.id);
        }
        assert!(note("Welcome", "Hello").validate().is_ok());
    }

    /// A demo note is a note like any other: it syncs, and a second device
    /// that adds the same text gets a note of its own.
    #[test]
    fn demo_and_seed_notes_are_ordinary_notes() {
        let conn = conn();
        let demo = || DemoNote {
            id: "note_00000000-0000-4000-8000-000000000001".into(),
            ..note("Welcome", "Hello")
        };
        let id = demo().id;
        let state = demo().yrs_state;
        assert_eq!(insert(&conn, vec![demo()]).unwrap(), vec![id.clone()]);
        // Setup retried with the same request.
        assert_eq!(insert(&conn, vec![demo()]).unwrap(), vec![id.clone()]);
        let row: (String, Vec<u8>, i64) = conn
            .query_row(
                "SELECT body, yrs_state, rev > pushed_rev FROM notes WHERE id = ?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, ("Hello\n".into(), state, 1));

        seed(&conn).unwrap();
        seed(&conn).unwrap();
        let (notes, ordinary): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), SUM(id LIKE 'note\\_%' ESCAPE '\\' AND rev > pushed_rev) FROM notes",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((notes, ordinary), (7, 7));
    }
}
