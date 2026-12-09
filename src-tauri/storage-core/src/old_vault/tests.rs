use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OpenFlags};

use super::*;
use crate::{migrations, notes, tags_crdt, yrs_doc};

/// A note's document as the 0.4 editor wrote it, copied out of a database a
/// 0.4 build made in the sync lab. Its body was the text below.
const OLD_EDITOR_STATE: &[u8] = include_bytes!("editor_state.bin");
const OLD_EDITOR_BODY: &str = "NP base\n\nSEED-NP\n\nA1-OUT-NP\n\nA1-BACK-NP";

const CREATED: &str = "2026-01-02T03:04:05.678901234+01:00";
const CREATED_MS: i64 = 1_767_319_445_678;
const MODIFIED: &str = "2026-02-03T04:05:06Z";
const MODIFIED_MS: i64 = 1_770_091_506_000;
const TRASHED: &str = "2026-03-04T05:06:07.5Z";
const TRASHED_MS: i64 = 1_772_600_767_500;

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("ms-old-vault-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn old(&self) -> PathBuf {
        self.0.join("mindstream-obsolete.db")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn old_database(path: &Path, version: u32) -> Connection {
    old_database_for_tests(path, version)
}

fn fresh(source: &str) -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    migrations::run(&mut conn).unwrap();
    mark_pending(&conn, source).unwrap();
    conn
}

fn open_in(dir: &Path) -> impl FnOnce(&str) -> AppResult<Connection> + '_ {
    move |name: &str| {
        let path = dir.join(name);
        if !path.exists() {
            return Err(AppError::NotFound(name.to_string()));
        }
        Ok(Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?)
    }
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// Every kind of row the import reads, and the sync state, history and
/// plugin rows it must leave behind.
fn fill(old: &Connection) {
    let note = |id: &str, parent: Option<&str>, kind: &str, state: Option<Vec<u8>>, schema: i64| {
        old.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                                note_kind, yrs_state, payload_schema, etebase_uid, etebase_etag,
                                dirty, share_scope_id)
             VALUES (?1, ?2, ?3, ?4, 7, ?5, ?6, ?7, ?8, ?9, ?10, 'etag', 0, NULL)",
            params![
                id,
                parent,
                format!("Title {id}"),
                format!("Body of {id}"),
                CREATED,
                MODIFIED,
                kind,
                state,
                schema,
                format!("uid-{id}")
            ],
        )
        .unwrap();
    };
    let folder =
        |id: &str, parent: Option<&str>| {
            old.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                                      etebase_uid, etebase_etag, dirty)
             VALUES (?1, ?2, ?3, 4, ?4, ?5, ?6, 'etag', 0)",
            params![id, parent, format!("Folder {id}"), CREATED, MODIFIED, format!("uid-{id}")],
        )
        .unwrap();
        };
    folder("f_work", None);
    folder("f_sub", Some("f_work"));
    folder("f_owned", None);
    folder("f_in", None);
    folder("f_in_child", Some("f_in"));
    folder("f_trashed", Some("trash"));
    folder("f_trashed_gone", Some("trash"));
    old.execute_batch(&format!(
        "UPDATE collections SET share_id = 'S1', share_scope_id = 'S1', shared_by_me = 1,
                shared_role = 'admin' WHERE id = 'f_owned';
         UPDATE collections SET share_id = 'S2', share_scope_id = 'S2', shared_role = 'read_write',
                shared_owner = 'someone' WHERE id = 'f_in';
         UPDATE collections SET share_scope_id = 'S2' WHERE id = 'f_in_child';
         UPDATE collections SET trashed_at = '{TRASHED}', trashed_from = 'f_work' WHERE id = 'f_trashed';
         UPDATE collections SET trashed_at = '{TRASHED}', trashed_from = 'gone' WHERE id = 'f_trashed_gone';"
    ))
    .unwrap();

    note(
        "n_v2",
        Some("f_work"),
        "markdown",
        Some(OLD_EDITOR_STATE.to_vec()),
        2,
    );
    note(
        "n_v1",
        Some("f_sub"),
        "markdown",
        Some(yrs_doc::init_with_markdown("v1")),
        1,
    );
    // 0.4 stamped schema 2 on every push, whatever the state held.
    note(
        "n_v1_stamped",
        None,
        "markdown",
        Some(yrs_doc::init_with_markdown("v1")),
        2,
    );
    note("n_plain", None, "markdown", None, 1);
    note("n_empty_state", None, "markdown", Some(Vec::new()), 2);
    note(
        "n_kanban",
        Some("f_work"),
        "kanban",
        Some(yrs_doc::init_with_markdown("board")),
        1,
    );
    note(
        "n_ink",
        None,
        "ink",
        Some(yrs_doc::ink_note_for_tests(&[(
            "p1",
            vec![vec![(1.0, 2.0)]],
        )])),
        1,
    );
    note(
        "n_pdf",
        None,
        "pdf",
        Some(yrs_doc::ink_note_for_tests(&[("p1", vec![])])),
        1,
    );
    note(
        "n_freeform",
        None,
        "freeform",
        Some(yrs_doc::init_with_markdown("{}")),
        1,
    );
    note("n_trashed", Some("trash"), "markdown", None, 1);
    note("n_trashed_root", Some("trash"), "markdown", None, 1);
    note(
        "n_in_trashed_folder",
        Some("f_trashed"),
        "markdown",
        None,
        1,
    );
    note("n_owned", Some("f_owned"), "markdown", None, 1);
    note("n_in", Some("f_in_child"), "markdown", None, 1);
    let tags_state = tags_crdt::init(&["alpha".into(), "beta".into()]);
    old.execute_batch(&format!(
        "UPDATE notes SET body = '{OLD_EDITOR_BODY}', favourite = 1, position = 3 WHERE id = 'n_v2';
         INSERT INTO note_tags VALUES ('n_v2', 'alpha'), ('n_v2', 'beta'), ('n_plain', 'loose');
         UPDATE notes SET body = 'Picture ![x](asset:mindstream/asset_img)' WHERE id = 'n_plain';
         UPDATE notes SET pdf_text = 'handwritten words', pdf_text_signature = 'sig-ink' WHERE id = 'n_ink';
         UPDATE notes SET pdf_text = 'pdf words', pdf_text_signature = 'sig-pdf' WHERE id = 'n_pdf';
         UPDATE notes SET trashed_at = '{TRASHED}', trashed_from = 'f_sub' WHERE id = 'n_trashed';
         UPDATE notes SET trashed_at = '{TRASHED}' WHERE id = 'n_trashed_root';
         UPDATE notes SET share_scope_id = 'S1' WHERE id = 'n_owned';
         UPDATE notes SET share_scope_id = 'S2' WHERE id = 'n_in';
         INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                             etebase_uid, dirty, share_scope_id, content_hash)
         VALUES ('asset_img', 'n_plain', 'image/png', x'89504e47', 4, '{CREATED}', '{MODIFIED}', 'uid-a', 0, NULL, NULL),
                ('asset_pdf', 'n_pdf', 'application/pdf', x'25504446', 4, '{CREATED}', '{MODIFIED}', 'uid-p', 0, 'S2', 'stale'),
                ('asset_orphan', NULL, 'image/png', x'00', 1, '{CREATED}', '{MODIFIED}', NULL, 0, NULL, NULL);
         INSERT INTO asset_refs VALUES ('asset_img', 'n_plain'), ('asset_pdf', 'n_pdf'),
                                       ('asset_orphan', 'n_v2');
         INSERT INTO pdf_page_text VALUES ('asset_pdf', 0, 1, 'page one');
         INSERT INTO signatures (id, data, created, modified, etebase_uid, dirty)
         VALUES ('sig_1', '{{\"strokes\":[]}}', '{CREATED}', '{MODIFIED}', 'uid-s', 0);
         INSERT INTO note_versions (id, note_id, created, note_kind, body, size)
         VALUES ('v1', 'n_v2', '{CREATED}', 'markdown', x'00', 1);
         INSERT INTO tombstones (kind, etebase_uid, queued_at) VALUES ('note', 'gone', '{CREATED}');
         INSERT INTO sync_state (kind, etebase_collection_uid, stoken) VALUES ('vault', 'c', 's');
         INSERT INTO room_keys VALUES ('n_v2', x'01');
         INSERT INTO known_keys VALUES ('srv', 'bob', x'02', '{CREATED}');
         INSERT INTO plugin_settings VALUES ('p', 'k', '1', '{CREATED}');
         INSERT INTO custom_dictionary VALUES ('Mindstream', 'mindstream', '{CREATED}');"
    ))
    .unwrap();
    old.execute(
        "UPDATE notes SET tags_state = ?1 WHERE id = 'n_v2'",
        [tags_state],
    )
    .unwrap();
}

#[test]
fn a_0_4_vault_comes_over_with_its_ids_and_nothing_of_its_sync_state() {
    let dir = Dir::new();
    let old = old_database(&dir.old(), NEWEST_VERSION);
    fill(&old);
    old.execute(
        "INSERT INTO placements (id, moved_at, nonce) VALUES ('n_v2', 1, 'x')",
        [],
    )
    .unwrap();
    drop(old);
    let before = std::fs::read(dir.old()).unwrap();

    let mut new = fresh("mindstream-obsolete.db");
    let outcome = run(&mut new, open_in(&dir.0)).unwrap().unwrap();
    let Outcome::Imported {
        notes: note_count,
        folders,
        attachments,
        mut shared_folders,
        ..
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    shared_folders.sort();
    assert_eq!((note_count, folders, attachments), (14, 7, 3));
    assert_eq!(shared_folders, ["Folder f_in", "Folder f_owned"]);
    assert_eq!(
        std::fs::read(dir.old()).unwrap(),
        before,
        "the old file changed"
    );

    let v2 = notes::load(&new, "n_v2").unwrap();
    assert_eq!(v2.summary.title, "Title n_v2");
    assert_eq!(v2.body, OLD_EDITOR_BODY);
    assert_eq!(
        v2.yrs_state, OLD_EDITOR_STATE,
        "a 0.4 editor document stays byte for byte"
    );
    assert_eq!(v2.summary.parent_collection_id.as_deref(), Some("f_work"));
    assert_eq!((v2.summary.position, v2.summary.favourite), (3, true));
    assert_eq!(v2.summary.tags, ["alpha", "beta"]);
    let (created, modified, tags_state): (i64, i64, Vec<u8>) = new
        .query_row(
            "SELECT created, modified, tags_state FROM notes WHERE id = 'n_v2'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((created, modified), (CREATED_MS, MODIFIED_MS));
    let old_tags_state: Vec<u8> = Connection::open(dir.old())
        .unwrap()
        .query_row("SELECT tags_state FROM notes WHERE id = 'n_v2'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(tags_state, old_tags_state);

    for id in ["n_v1", "n_v1_stamped", "n_plain", "n_empty_state"] {
        assert!(notes::load(&new, id).unwrap().yrs_state.is_empty(), "{id}");
    }
    assert_eq!(
        notes::load(&new, "n_plain").unwrap().summary.tags,
        ["loose"]
    );
    for id in ["n_kanban", "n_ink", "n_pdf", "n_freeform"] {
        let stored: Vec<u8> = new
            .query_row("SELECT yrs_state FROM notes WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(!stored.is_empty(), "{id}");
        assert_eq!(notes::load(&new, id).unwrap().yrs_state, stored);
    }
    assert_eq!(
        yrs_doc::ink_pages(&notes::load(&new, "n_ink").unwrap().yrs_state).len(),
        1
    );
    let pdf: (String, String) = new
        .query_row(
            "SELECT pdf_text, pdf_text_signature FROM notes WHERE id = 'n_pdf'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(pdf, ("pdf words".into(), "sig-pdf".into()));
    assert_eq!(
        count(
            &new,
            "SELECT COUNT(*) FROM note_search WHERE note_search MATCH 'handwritten'"
        ),
        1
    );
    assert_eq!(
        count(&new, "SELECT COUNT(*) FROM note_search WHERE note_search MATCH '\"SEED-NP\"' AND tags LIKE '%alpha%'"),
        1
    );

    let row = |sql: &str| -> (Option<String>, Option<i64>) {
        new.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
    };
    assert_eq!(
        row("SELECT parent_collection_id, trashed_at FROM notes WHERE id = 'n_trashed'"),
        (Some("f_sub".into()), Some(TRASHED_MS))
    );
    assert_eq!(
        row("SELECT parent_collection_id, trashed_at FROM notes WHERE id = 'n_trashed_root'"),
        (None, Some(TRASHED_MS))
    );
    assert_eq!(
        row("SELECT parent_collection_id, trashed_at FROM notes WHERE id = 'n_in_trashed_folder'"),
        (Some("f_trashed".into()), None)
    );
    assert_eq!(
        row("SELECT parent_collection_id, trashed_at FROM collections WHERE id = 'f_trashed'"),
        (Some("f_work".into()), Some(TRASHED_MS))
    );
    assert_eq!(
        row("SELECT parent_collection_id, trashed_at FROM collections WHERE id = 'f_trashed_gone'"),
        (None, Some(TRASHED_MS))
    );
    assert_eq!(
        row("SELECT parent_collection_id, position FROM collections WHERE id = 'f_in_child'"),
        (Some("f_in".into()), Some(4))
    );
    assert_eq!(
        count(&new, "SELECT COUNT(*) FROM collections WHERE id = 'trash'"),
        0
    );
    assert_eq!(
        count(
            &new,
            "SELECT COUNT(*) FROM collections WHERE trashed_at IS NULL AND anchor = 0"
        ),
        5
    );

    let asset: (String, Vec<u8>, String, Option<String>) = new
        .query_row(
            "SELECT mime_type, bytes, content_hash, owning_note_id FROM assets WHERE id = 'asset_img'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(asset.0, "image/png");
    assert_eq!(asset.1, b"\x89PNG");
    assert_eq!(asset.2, crate::asset_hash::content_hash(b"\x89PNG"));
    assert_eq!(asset.3.as_deref(), Some("n_plain"));
    let pdf_hash: String = new
        .query_row(
            "SELECT content_hash FROM assets WHERE id = 'asset_pdf'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(pdf_hash, crate::asset_hash::content_hash(b"%PDF"));
    assert_eq!(count(&new, "SELECT COUNT(*) FROM asset_refs"), 3);
    assert_eq!(
        count(
            &new,
            "SELECT COUNT(*) FROM assets WHERE id = 'asset_orphan' AND owning_note_id = 'n_v2'"
        ),
        1,
        "an attachment whose owner 0.4 purged goes to a note that shows it"
    );
    assert_eq!(
        count(
            &new,
            "SELECT COUNT(*) FROM pdf_page_text WHERE asset_id = 'asset_pdf'"
        ),
        1
    );
    assert_eq!(
        count(&new, "SELECT COUNT(*) FROM signatures WHERE id = 'sig_1'"),
        1
    );

    for (table, space) in [
        ("notes", "space_id"),
        ("collections", "space_id"),
        ("assets", "space_id"),
        ("signatures", "'vault'"),
    ] {
        assert_eq!(
            count(
                &new,
                &format!(
                    "SELECT COUNT(*) FROM {table} WHERE rev <= pushed_rev OR {space} != 'vault'"
                )
            ),
            0,
            "{table} rows must wait to be pushed to the vault"
        );
    }
    for empty in [
        "sync_items",
        "note_versions",
        "room_keys",
        "known_keys",
        "plugin_settings",
        "plugins",
        "moves_seen",
        "account",
    ] {
        assert_eq!(
            count(&new, &format!("SELECT COUNT(*) FROM {empty}")),
            0,
            "{empty}"
        );
    }
    assert_eq!(count(&new, "SELECT COUNT(*) FROM spaces"), 1);
    assert_eq!(pending(&new).unwrap(), None);
    assert_eq!(
        count(
            &new,
            "SELECT COUNT(*) FROM sqlite_schema WHERE name = 'old_vault_import'"
        ),
        0
    );

    // Every row it brought over goes up first under a uid any device that
    // imported it derives the same, until it meets a server item.
    for (kind, table) in [
        ("note", "notes"),
        ("folder", "collections"),
        ("asset", "assets"),
        ("signature", "signatures"),
    ] {
        assert_eq!(
            count(
                &new,
                &format!("SELECT COUNT(*) FROM old_vault_rows WHERE kind = '{kind}'")
            ),
            count(&new, &format!("SELECT COUNT(*) FROM {table}")),
            "{kind}"
        );
    }
    assert_eq!(
        first_uploads(&new, "note", &["n_v2", "elsewhere"]).unwrap(),
        HashSet::from(["n_v2".to_string()])
    );
    // Each note and folder keeps the name and place it came with until then.
    assert_eq!(
        count(&new, "SELECT COUNT(*) FROM old_vault_baseline"),
        count(
            &new,
            "SELECT (SELECT COUNT(*) FROM notes) + (SELECT COUNT(*) FROM collections)"
        )
    );
    let before = baseline(&new, "note", "n_v2").unwrap().unwrap();
    let row: (String, Option<String>, i64, Option<i64>, i64) = new
        .query_row(
            "SELECT title, parent_collection_id, position, trashed_at, modified
               FROM notes WHERE id = 'n_v2'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    assert_eq!(
        (
            before.name,
            before.place.parent,
            before.place.position,
            before.place.trashed_at,
            before.modified
        ),
        row
    );
    crate::sync_items::set_live(&new, "note", "n_v2", crate::spaces::VAULT, "u1", "e1").unwrap();
    assert!(first_uploads(&new, "note", &["n_v2"]).unwrap().is_empty());
    assert!(baseline(&new, "note", "n_v2").unwrap().is_none());

    // The next start finds nothing to do.
    assert_eq!(run(&mut new, |_| panic!("opened again")).unwrap(), None);
}

/// The document the 0.4 editor wrote must keep working in this one: it is
/// read, a later edit merges into it, and its text appears once.
#[test]
fn a_0_4_editor_document_takes_an_edit_without_doubling() {
    let dir = Dir::new();
    let old = old_database(&dir.old(), NEWEST_VERSION);
    fill(&old);
    drop(old);
    let mut new = fresh("mindstream-obsolete.db");
    run(&mut new, open_in(&dir.0)).unwrap();

    assert!(yrs_doc::has_editor_content(OLD_EDITOR_STATE));
    let edited = yrs_doc::append_editor_block_for_tests(OLD_EDITOR_STATE, 77, "LATER", None);
    let saved = notes::update(
        &mut new,
        notes::UpdateNote {
            id: "n_v2".into(),
            title: None,
            body: Some(format!("{OLD_EDITOR_BODY}\n\nLATER")),
            parent_collection_id: None,
            position: None,
            tags: None,
            yrs_state: Some(edited),
            base_revision: None,
        },
    )
    .unwrap();
    let text = yrs_doc::live_strings(&saved.yrs_state);
    assert_eq!(text.matches("SEED-NP").count(), 1, "{text}");
    assert!(text.contains("LATER"), "{text}");
}

#[test]
fn a_v0_4_0_database_is_imported() {
    let dir = Dir::new();
    let old = old_database(&dir.old(), OLDEST_VERSION);
    fill(&old);
    drop(old);
    let mut new = fresh("mindstream-obsolete.db");
    let outcome = run(&mut new, open_in(&dir.0)).unwrap().unwrap();
    assert!(
        matches!(outcome, Outcome::Imported { notes: 14, .. }),
        "{outcome:?}"
    );
}

#[test]
fn a_database_older_than_v0_4_0_is_refused_and_left_as_it_was() {
    let dir = Dir::new();
    let old = old_database(&dir.old(), OLDEST_VERSION - 1);
    old.execute(
        "INSERT INTO notes (id, title, created, modified) VALUES ('n', 'Kept', ?1, ?1)",
        [CREATED],
    )
    .unwrap();
    drop(old);
    let before = std::fs::read(dir.old()).unwrap();

    let mut new = fresh("mindstream-obsolete.db");
    let outcome = run(&mut new, open_in(&dir.0)).unwrap().unwrap();
    assert_eq!(
        outcome,
        Outcome::TooOld {
            source: "mindstream-obsolete.db".into(),
            version: OLDEST_VERSION - 1
        }
    );
    assert_eq!(count(&new, "SELECT COUNT(*) FROM notes"), 0);
    assert_eq!(std::fs::read(dir.old()).unwrap(), before);
    assert_eq!(pending(&new).unwrap(), None, "a refusal is not tried again");
}

#[test]
fn a_failure_halfway_leaves_nothing_behind_and_is_tried_again() {
    let dir = Dir::new();
    let old = old_database(&dir.old(), NEWEST_VERSION);
    fill(&old);
    // Read after the notes, folders and attachments are written.
    old.execute_batch("DROP TABLE signatures").unwrap();
    drop(old);
    let before = std::fs::read(dir.old()).unwrap();

    let mut new = fresh("mindstream-obsolete.db");
    let outcome = run(&mut new, open_in(&dir.0)).unwrap().unwrap();
    assert!(
        matches!(&outcome, Outcome::Failed { source, message, retry: true }
            if source == "mindstream-obsolete.db" && message.contains("signatures")),
        "{outcome:?}"
    );
    for table in ["notes", "collections", "assets", "note_tags", "note_search"] {
        assert_eq!(
            count(&new, &format!("SELECT COUNT(*) FROM {table}")),
            0,
            "{table}"
        );
    }
    assert_eq!(std::fs::read(dir.old()).unwrap(), before);
    assert_eq!(
        pending(&new).unwrap().as_deref(),
        Some("mindstream-obsolete.db")
    );
}

#[test]
fn a_missing_file_is_reported_once() {
    let dir = Dir::new();
    let mut new = fresh("mindstream-obsolete.db");
    let outcome = run(&mut new, open_in(&dir.0)).unwrap().unwrap();
    assert!(
        matches!(outcome, Outcome::Failed { retry: false, .. }),
        "{outcome:?}"
    );
    assert_eq!(pending(&new).unwrap(), None);
}

/// A trashed folder whose old place was later moved into it would land inside
/// itself.
#[test]
fn a_trashed_folder_never_lands_inside_itself() {
    let dir = Dir::new();
    let old = old_database(&dir.old(), NEWEST_VERSION);
    old.execute_batch(&format!(
        "INSERT INTO collections (id, parent_collection_id, name, created, modified, trashed_from)
         VALUES ('a', 'trash', 'A', '{CREATED}', '{CREATED}', 'b'),
                ('b', 'a', 'B', '{CREATED}', '{CREATED}', NULL);"
    ))
    .unwrap();
    drop(old);
    let mut new = fresh("mindstream-obsolete.db");
    run(&mut new, open_in(&dir.0)).unwrap();
    let parents: Vec<(String, Option<String>)> = new
        .prepare("SELECT id, parent_collection_id FROM collections ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        parents,
        [("a".into(), None), ("b".into(), Some("a".into()))]
    );
}

/// A rename here whose clock went back leaves `modified` below the
/// baseline's. The server's older 0.4 place, with no move since, still does
/// not win over the place this device imported.
#[test]
fn an_older_0_4_place_does_not_win_over_a_rename_with_a_clock_set_back() {
    let place = |parent: &str| Place {
        parent: Some(parent.into()),
        position: 0,
        trashed_at: None,
    };
    let base = Baseline {
        name: "Projects".into(),
        place: place("newer"),
        modified: 2_000,
    };
    let local = Version {
        name: "Projects, renamed",
        place: place("newer"),
        modified: 1_000,
        order: MoveKey::default(),
    };
    let remote = Version {
        name: "Projects",
        place: place("older"),
        modified: 1_500,
        order: MoveKey::default(),
    };
    assert_eq!(
        kept_at_meeting(&base, &local, &remote),
        Kept {
            name: true,
            place: true
        }
    );
    // A move there since the import wins, whatever its time.
    let moved = Version {
        order: MoveKey {
            moved_at: 10,
            ..MoveKey::default()
        },
        ..remote
    };
    assert_eq!(
        kept_at_meeting(&base, &local, &moved),
        Kept {
            name: true,
            place: false
        }
    );
}
