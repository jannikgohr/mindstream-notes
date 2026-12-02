//! Which spaces a sync visits, and when the account's cursor may move.

use super::*;

fn folder(conn: &Connection, id: &str, scope: Option<&str>, dirty: i64) {
    conn.execute(
        "INSERT INTO collections (id, name, position, created, modified, space_id, pushed_rev)
             VALUES (?1, ?1, 0, 1, 1, ?2, 1 - ?3)",
        params![id, spaces::for_tests(conn, scope), dirty],
    )
    .unwrap();
}

fn note(conn: &Connection, id: &str, scope: Option<&str>, dirty: i64) {
    conn.execute(
        "INSERT INTO notes (id, title, body, position, created, modified, space_id, pushed_rev)
             VALUES (?1, ?1, '', 0, 1, 1, ?2, 1 - ?3)",
        params![id, spaces::for_tests(conn, scope), dirty],
    )
    .unwrap();
}

fn asset(conn: &Connection, id: &str, owner: Option<&str>, scope: Option<&str>, dirty: i64) {
    conn.execute(
        "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 space_id, pushed_rev, content_hash)
             VALUES (?1, ?2, 'image/png', x'00', 1, 1, 1, ?3, 1 - ?4, 'hash_' || ?1)",
        params![id, owner, spaces::for_tests(conn, scope), dirty],
    )
    .unwrap();
}

fn tombstone(conn: &Connection, kind: &str, uid: &str, scope: Option<&str>) {
    conn.execute(
        "INSERT INTO sync_items (kind, uid, space_id, state)
             VALUES (?1, ?2, ?3, 'retiring')",
        params![kind, uid, spaces::for_tests(conn, scope)],
    )
    .unwrap();
}

/// A database where every row has been sent: two spaces, nothing dirty.
fn settled() -> Db {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        folder(c, "f_vault", None, 0);
        note(c, "n_vault", None, 0);
        asset(c, "a_vault", Some("n_vault"), None, 0);
        folder(c, "f_share", Some("share_a"), 0);
        note(c, "n_share", Some("share_a"), 0);
        asset(c, "a_share", Some("n_share"), Some("share_a"), 0);
        Ok(())
    })
    .unwrap();
    db
}

fn dirty(db: &Db, table: &str, id: &str) {
    db.with_conn(|c| {
        c.execute(
            &format!("UPDATE {table} SET rev = rev + 1 WHERE id = ?1"),
            params![id],
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn nothing_waits_when_every_row_has_been_sent() {
    let db = settled();

    assert!(!vault_has_local_work(&db).unwrap());
    assert!(scopes_with_local_work(&db).unwrap().is_empty());
}

#[test]
fn each_kind_of_row_in_the_vault_is_work_for_the_vault_alone() {
    for (table, id) in [
        ("collections", "f_vault"),
        ("notes", "n_vault"),
        ("assets", "a_vault"),
    ] {
        let db = settled();
        dirty(&db, table, id);

        assert!(vault_has_local_work(&db).unwrap(), "{table}");
        assert!(scopes_with_local_work(&db).unwrap().is_empty(), "{table}");
    }
}

#[test]
fn each_kind_of_row_in_a_shared_folder_is_work_for_that_folder_alone() {
    for (table, id) in [
        ("collections", "f_share"),
        ("notes", "n_share"),
        ("assets", "a_share"),
    ] {
        let db = settled();
        dirty(&db, table, id);

        assert!(!vault_has_local_work(&db).unwrap(), "{table}");
        assert_eq!(
            scopes_with_local_work(&db).unwrap(),
            vec!["share_a".to_string()],
            "{table}"
        );
    }
}

#[test]
fn deletion_waiting_to_be_passed_on_is_work() {
    let db = settled();
    db.with_conn(|c| {
        tombstone(c, "note", "uid_gone", None);
        Ok(())
    })
    .unwrap();
    assert!(vault_has_local_work(&db).unwrap());
    assert!(scopes_with_local_work(&db).unwrap().is_empty());

    let db = settled();
    db.with_conn(|c| {
        tombstone(c, "folder", "uid_gone", Some("share_b"));
        Ok(())
    })
    .unwrap();
    assert!(!vault_has_local_work(&db).unwrap());
    // A folder with nothing left here but a deletion to pass on.
    assert_eq!(
        scopes_with_local_work(&db).unwrap(),
        vec!["share_b".to_string()]
    );
}

#[test]
fn signature_waiting_is_work_for_the_vault() {
    let db = settled();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO signatures (id, data, created, modified, pushed_rev)
             VALUES ('s1', 'data', 1, 1, 0)",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    assert!(vault_has_local_work(&db).unwrap());
}

/// The push leaves an attachment without a note alone: it is about to be
/// swept. Counting it would make every sync visit its space until then.
#[test]
fn attachment_without_a_note_is_not_work() {
    let db = settled();
    db.with_conn(|c| {
        asset(c, "orphan_vault", None, None, 1);
        asset(c, "orphan_share", None, Some("share_a"), 1);
        Ok(())
    })
    .unwrap();

    assert!(!vault_has_local_work(&db).unwrap());
    assert!(scopes_with_local_work(&db).unwrap().is_empty());
}

#[test]
fn folders_with_work_are_named_once_each_and_in_order() {
    let db = settled();
    db.with_conn(|c| {
        note(c, "n_b1", Some("share_b"), 1);
        note(c, "n_b2", Some("share_b"), 1);
        folder(c, "f_b", Some("share_b"), 1);
        tombstone(c, "note", "uid_b", Some("share_b"));
        note(c, "n_a2", Some("share_a"), 1);
        Ok(())
    })
    .unwrap();

    assert_eq!(
        scopes_with_local_work(&db).unwrap(),
        vec!["share_a".to_string(), "share_b".to_string()]
    );
}

#[test]
fn vault_is_left_alone_only_when_nothing_calls_for_it() {
    // full list, settled, changed on the server, work to send
    assert!(!visits_vault(false, true, false, false));

    assert!(visits_vault(true, true, false, false));
    assert!(visits_vault(false, false, false, false));
    assert!(visits_vault(false, true, true, false));
    assert!(visits_vault(false, true, false, true));
}

#[test]
fn folder_with_work_is_fetched_unless_the_list_brought_it() {
    let work = vec!["share_a".to_string(), "share_b".to_string()];

    // The server named neither, so both are fetched.
    assert_eq!(scopes_to_fetch(&[], &work), work);
    // It named one. That one is in hand.
    assert_eq!(
        scopes_to_fetch(&["share_a"], &work),
        vec!["share_b".to_string()]
    );
    assert!(scopes_to_fetch(&["share_a", "share_b", "share_c"], &work).is_empty());
    // A changed folder with nothing to send is not fetched a second time.
    assert!(scopes_to_fetch(&["share_c"], &[]).is_empty());
}

#[test]
fn space_that_still_waits_holds_the_account_cursor_back() {
    let db = settled();
    assert!(!holds_remain(&db).unwrap());

    // A cursor of a space is not a hold.
    save_cursor(&db, Some("share_a"), Some("st_1")).unwrap();
    save_cursor(&db, None, Some("st_2")).unwrap();
    assert!(!holds_remain(&db).unwrap());

    db.with_conn(|c| {
        c.execute("UPDATE spaces SET holds = 1 WHERE id = 'share_a'", [])?;
        Ok(())
    })
    .unwrap();
    assert!(holds_remain(&db).unwrap());
}

fn signed_in(db: &Db) {
    db.with_conn(|c| sign_in(c, "https://sync.example", "ada"))
        .unwrap();
}

#[test]
fn forgetting_the_account_cursor_leaves_every_other_cursor() {
    let db = settled();
    signed_in(&db);
    save_account_cursor(&db, Some("st_account")).unwrap();
    save_cursor(&db, None, Some("st_vault")).unwrap();
    save_cursor(&db, Some("share_a"), Some("st_share")).unwrap();

    db.with_conn(forget_account_cursor).unwrap();

    assert_eq!(load_account_cursor(&db).unwrap(), None);
    assert_eq!(load_cursor(&db, None).unwrap().as_deref(), Some("st_vault"));
    assert_eq!(
        load_cursor(&db, Some("share_a")).unwrap().as_deref(),
        Some("st_share")
    );
    // Forgetting what is not there is fine.
    db.with_conn(forget_account_cursor).unwrap();
}

#[test]
fn another_account_starts_without_the_cursor_and_the_same_one_keeps_it() {
    let db = settled();
    signed_in(&db);
    save_account_cursor(&db, Some("st_account")).unwrap();

    signed_in(&db);
    assert_eq!(
        load_account_cursor(&db).unwrap().as_deref(),
        Some("st_account")
    );

    db.with_conn(|c| sign_in(c, "https://sync.example", "bo"))
        .unwrap();
    assert_eq!(load_account_cursor(&db).unwrap(), None);
}

/// A sign-out keeps what this device knows of the server's items, see
/// `auth::reset_sync_cursors`. The same account signing in again carries on
/// with it; another one starts over and gets every row.
#[test]
fn another_account_signing_in_drops_the_items_of_the_last() {
    let db = settled();
    signed_in(&db);
    let unsent = |db: &Db| -> i64 {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT COUNT(*) FROM notes WHERE rev > pushed_rev)
                      + (SELECT COUNT(*) FROM collections WHERE rev > pushed_rev)
                      + (SELECT COUNT(*) FROM assets WHERE rev > pushed_rev)",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap()
    };
    let items = |db: &Db| -> i64 {
        db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM sync_items", [], |r| r.get(0))?))
            .unwrap()
    };
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET collection_uid = 'vault_col' WHERE id = 'vault'",
            [],
        )?;
        for (table, id) in [
            ("notes", "n_vault"),
            ("notes", "n_share"),
            ("assets", "a_vault"),
        ] {
            sync_items::live_for_tests(c, table, id, &format!("{id}_uid"), "etag");
        }
        c.execute(
            "INSERT INTO sync_items (space_id, uid, kind, state, row_id, etag)
             VALUES ('vault', 'left', 'note', 'retiring', 'n_vault', 'etag')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let before = unsent(&db);

    signed_in(&db);
    assert_eq!(items(&db), 4, "the same account keeps them");
    assert_eq!(unsent(&db), before);

    db.with_conn(|c| sign_in(c, "https://sync.example", "bo"))
        .unwrap();
    assert_eq!(items(&db), 0);
    assert_eq!(unsent(&db), 6, "every row goes up to the new account");
    let vault: Option<String> = db.with_conn(|c| Ok(spaces::vault_collection(c)?)).unwrap();
    assert_eq!(vault, None);
}

/// The first sync of every run asks about everything, so opening the
/// database drops the cursor and keeps the rest.
#[test]
fn opening_the_database_forgets_the_account_cursor() {
    let dir = std::env::temp_dir().join(format!(
        "mindstream-account-cursor-{}-{}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    let path = dir.join("notes.db");
    {
        let db = Db::open(&path).unwrap();
        signed_in(&db);
        save_account_cursor(&db, Some("st_account")).unwrap();
        save_cursor(&db, None, Some("st_vault")).unwrap();
    }

    let db = Db::open(&path).unwrap();
    assert_eq!(load_account_cursor(&db).unwrap(), None);
    assert_eq!(load_cursor(&db, None).unwrap().as_deref(), Some("st_vault"));

    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}
