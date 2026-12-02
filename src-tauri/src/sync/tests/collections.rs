//! Finding the vault, stoken errors and moving onto another vault collection.

use super::fixtures::*;
use super::*;

#[test]
fn is_bad_stoken_error_matches_etebase_sdk_message() {
    // The exact wording the etebase-rs SDK surfaces when the
    // server returns 400 Bad Request with code='bad_stoken'.
    // Reproduced from a real failure when signing back in to a
    // different etebase server with stale local cursors.
    let folders = AppError::InvalidArg(
        "list folders: HTTP error 400! Code: 'bad_stoken'. Detail: 'Invalid stoken.'".into(),
    );
    let notes = AppError::InvalidArg(
        "list notes: HTTP error 400! Code: 'bad_stoken'. Detail: 'Invalid stoken.'".into(),
    );
    let assets = AppError::InvalidArg(
        "list assets: HTTP error 400! Code: 'bad_stoken'. Detail: 'Invalid stoken.'".into(),
    );
    assert!(is_bad_stoken_error(&folders));
    assert!(is_bad_stoken_error(&notes));
    assert!(is_bad_stoken_error(&assets));
}

#[test]
fn is_bad_stoken_error_rejects_unrelated_errors() {
    // Adjacent etebase errors must NOT trigger the retry — silently
    // resetting cursors on, say, a transient 401 would mask the
    // real failure and cost the user a full re-sync.
    let unauthorized = AppError::InvalidArg(
        "list folders: HTTP error 401! Code: 'unauthorized'. Detail: 'Bad token.'".into(),
    );
    let not_found = AppError::InvalidArg(
        "list notes: HTTP error 404! Code: 'not_found'. Detail: 'Collection not found.'".into(),
    );
    let bare = AppError::InvalidArg("list folders: connection refused".into());
    // Substring without the quotes (someone misspelling in a log
    // message) should not trip either.
    let prose = AppError::InvalidArg(
        "list folders: HTTP error 500! the server replied with bad stoken handling".into(),
    );
    assert!(!is_bad_stoken_error(&unauthorized));
    assert!(!is_bad_stoken_error(&not_found));
    assert!(!is_bad_stoken_error(&bare));
    assert!(!is_bad_stoken_error(&prose));
}

#[test]
fn is_auth_error_matches_the_servers_401_detail() {
    // Verbatim from an Android device whose stored token the server no
    // longer recognised. etebase-rs maps 401 to `Error::Unauthorized`,
    // whose Display is the bare DRF detail — so the wrapped message has
    // no HTTP status or code in it at all, unlike the bad_stoken case.
    let folders = AppError::InvalidArg("list mindstream.folders: Invalid token.".into());
    let notes = AppError::InvalidArg("list mindstream.notes: Invalid token.".into());
    // DRF's other token-auth rejection, for a disabled account.
    let inactive = AppError::InvalidArg("list folders: User inactive or deleted.".into());
    assert!(is_auth_error(&folders));
    assert!(is_auth_error(&notes));
    assert!(is_auth_error(&inactive));
}

#[test]
fn is_auth_error_rejects_unrelated_errors() {
    // A dead token is not self-healing: it makes us tell the user to
    // sign in again. Misfiring on a transient failure would send them
    // through a needless re-login, so keep the match narrow.
    let bad_stoken = AppError::InvalidArg(
        "list folders: HTTP error 400! Code: 'bad_stoken'. Detail: 'Invalid stoken.'".into(),
    );
    let offline = AppError::InvalidArg("list folders: connection refused".into());
    let not_found = AppError::InvalidArg("list notes: Collection not found.".into());
    assert!(!is_auth_error(&bad_stoken));
    assert!(!is_auth_error(&offline));
    assert!(!is_auth_error(&not_found));
}

#[test]
fn describe_run_error_replaces_the_opaque_401_detail() {
    // "Invalid token." tells the user nothing, so the IPC boundary must
    // carry the actionable wording instead. Other failures pass through
    // untouched.
    let ended = describe_run_error(AppError::InvalidArg(
        "list mindstream.folders: Invalid token.".into(),
    ));
    assert_eq!(ended, SESSION_ENDED_MESSAGE);
    assert!(!ended.contains("Invalid token"));
    // Nothing renews a session behind the user's back any more, so the
    // message must not suggest that something was tried and failed. What
    // is left to do is sign in.
    assert!(!ended.contains("automatically"));
    assert!(ended.contains("sign in again"));

    let other = describe_run_error(AppError::InvalidArg("list folders: timed out".into()));
    assert_eq!(other, "invalid argument: list folders: timed out");
}

#[test]
fn usable_vault_collection_rejects_read_only_and_deleted_ones() {
    let candidate = |is_deleted, access_level| VaultCollectionCandidate {
        is_deleted,
        access_level,
    };

    assert!(usable_vault_collection(&candidate(
        false,
        CollectionAccessLevel::Admin
    )));
    // Somebody else's, shared read-only by a client that is not this app.
    assert!(!usable_vault_collection(&candidate(
        false,
        CollectionAccessLevel::ReadOnly
    )));
    assert!(!usable_vault_collection(&candidate(
        true,
        CollectionAccessLevel::Admin
    )));
}

#[test]
fn item_kind_is_read_from_the_type_in_the_metadata() {
    assert_eq!(
        ItemKind::from_item_type(Some(ITEM_TYPE_FOLDER)),
        Some(ItemKind::Folder)
    );
    assert_eq!(
        ItemKind::from_item_type(Some(ITEM_TYPE_NOTE)),
        Some(ItemKind::Note)
    );
    assert_eq!(
        ItemKind::from_item_type(Some(ITEM_TYPE_ASSET)),
        Some(ItemKind::Asset)
    );
    assert_eq!(
        ItemKind::from_item_type(Some(ITEM_TYPE_SIGNATURE)),
        Some(ItemKind::Signature)
    );
    // Another app's item, or one without a type at all.
    assert_eq!(ItemKind::from_item_type(Some("etebase.vcard")), None);
    assert_eq!(ItemKind::from_item_type(None), None);
}

#[test]
fn pulled_items_are_sorted_so_each_comes_after_what_it_needs() {
    // The order the server sends: by when each item last changed. The
    // asset is the oldest, its note was edited later, and the folder they
    // are in was renamed last of all.
    let arrived = [
        (Some(ItemKind::Asset), "asset"),
        (Some(ItemKind::Signature), "signature"),
        (None, "another app's"),
        (Some(ItemKind::Note), "note 1"),
        (Some(ItemKind::Folder), "folder"),
        (Some(ItemKind::Note), "note 2"),
    ];

    let sorted = by_kind(arrived);

    let in_order: Vec<&str> = ItemKind::IN_ORDER
        .into_iter()
        .flat_map(|kind| sorted[kind as usize].clone())
        .collect();
    assert_eq!(
        in_order,
        vec!["folder", "note 1", "note 2", "asset", "signature"]
    );
}

#[test]
fn large_kinds_are_fetched_fewer_at_a_time() {
    assert!(ItemKind::Asset.batch() < ItemKind::Note.batch());
    assert!(ItemKind::Note.batch() < ItemKind::Folder.batch());
    for kind in ItemKind::IN_ORDER {
        assert!(kind.batch() > 0);
    }
}

#[test]
fn asking_again_for_what_the_server_held_back_reaches_every_item() {
    // The server's rule, played back: an answer gives content to as many
    // items as fit its limit together, from the first, and holds the rest
    // back.
    const LIMIT: u32 = 300;
    let answer = |wanted: &[(&'static str, u32)]| -> Vec<(&'static str, bool)> {
        let mut total = 0;
        wanted
            .iter()
            .map(|(name, size)| {
                total += size;
                (*name, total > LIMIT)
            })
            .collect()
    };

    let sizes = [("a", 200), ("b", 200), ("huge", 700), ("c", 50), ("d", 250)];
    let mut wanted: Vec<(&str, u32)> = sizes.to_vec();
    let (mut whole, mut by_chunk, mut rounds) = (Vec::new(), Vec::new(), 0);
    while !wanted.is_empty() {
        rounds += 1;
        assert!(
            rounds <= sizes.len(),
            "asking again stopped making progress"
        );
        let mut again = Vec::new();
        for (place, (name, held_back)) in answer(&wanted).into_iter().enumerate() {
            match Arrived::at(place, held_back) {
                Arrived::Whole => whole.push(name),
                Arrived::TooLarge => by_chunk.push(name),
                Arrived::Later => again.push(name),
            }
        }
        wanted.retain(|(name, _)| again.contains(name));
    }

    // Every item was applied once, and only the one no answer has room for
    // was fetched chunk by chunk.
    assert_eq!(whole, vec!["a", "b", "c", "d"]);
    assert_eq!(by_chunk, vec!["huge"]);
    assert_eq!(rounds, 4);
}

#[test]
fn asking_for_fewer_reaches_every_item_a_large_batch_was_refused_for() {
    // The server's rule, played back: more than one item that would not fit
    // together is refused, and one item is always answered.
    const LIMIT: usize = 300;
    let size = |name: &String| name.len() * 100;
    let refused = EtebaseError::Refused {
        status: 413,
        code: etebase::refusal::TOO_MUCH_AT_ONCE.to_string(),
        detail: String::new(),
    };

    let names = ["aa", "bb", "hhhhhhhhhh", "c", "ddd"];
    let batch: Vec<String> = names.iter().map(|name| name.to_string()).collect();
    let mut waiting = vec![batch.clone()];
    let (mut answered, mut rounds) = (Vec::new(), 0);
    while let Some(wanted) = waiting.pop() {
        rounds += 1;
        assert!(rounds <= 2 * names.len(), "asking stopped making progress");
        if wanted.len() > 1 && wanted.iter().map(size).sum::<usize>() > LIMIT {
            waiting.extend(in_two_turns(&refused, &wanted).expect("there is less to ask for"));
        } else {
            answered.extend(wanted);
        }
    }

    // Everything came back once, in the order it was asked for.
    assert_eq!(answered, batch);

    // Nothing is left to split in one item, and only this refusal splits.
    assert!(in_two_turns(&refused, &batch[..1]).is_none());
    let other = EtebaseError::Http("HTTP error 500".into());
    assert!(in_two_turns(&other, &batch).is_none());
}

#[test]
fn rehome_detaches_then_scope_pull_reclaims_with_local_edits() {
    // The A/B offline-merge scenario: device A has an unpushed edit to a
    // note in a folder that device B just shared. B's re-home tombstones
    // the vault copy and recreates it in the scope. A must detach (not
    // delete) on the tombstone, then reclaim the same row by stable `id`
    // when the scope copy arrives — keeping A's edit and stamping the scope
    // (which makes the vault push skip it, so no orphan copy is created).
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('folder_f', NULL, 'F', 0, 1, 1, 1)",
            [],
        )?;
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, favourite, note_kind)
             VALUES ('note_n', 'folder_f', 'A offline title', '', 0, 1, 1, NULL, NULL, 0, 0, 'markdown')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", "note_n", "uid_vault", "etag_old");
        Ok(())
    })
    .unwrap();

    // 1. Vault tombstone from B's re-home: detach, don't delete.
    db.with_conn(|c| apply_remote_delete(c, "notes", "uid_vault", None, &Fate::for_good()))
        .unwrap();
    let survived: i64 = db
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT COUNT(*) FROM notes WHERE id = 'note_n'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(survived, 1, "A's dirty note survives the re-home tombstone");

    // 2. Scope copy of the same note arrives (B's content, new uid, scope).
    let remote = remote_note("note_n", Some("folder_f"), None);
    apply_note_payload(
        &db,
        &remote,
        "uid_scope",
        "etag_scope",
        Some("scope_1"),
        true,
    )
    .unwrap();

    let (scope, uid, dirty, title): (Option<String>, Option<String>, i64, String) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT space_id, (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (rev > pushed_rev), title
                 FROM notes WHERE id = 'note_n'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        scope.as_deref(),
        Some("scope_1"),
        "the note is re-homed into the scope"
    );
    assert_eq!(
        uid.as_deref(),
        Some("uid_scope"),
        "the note now carries the scope uid"
    );
    assert_eq!(
        dirty, 1,
        "A's unpushed edit stays dirty to push into the scope"
    );
    assert_eq!(
        title, "A offline title",
        "A's offline edit is preserved over B's copy"
    );
}

#[test]
fn switch_to_collection_rehomes_vault_rows_only() {
    // A device that moves onto another vault collection: its vault rows get
    // dirtied with their old item uid and etag cleared, so push makes them
    // again there, while shared rows keep theirs. The vault's collection is
    // the new one and its pull cursor starts over.
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET collection_uid = 'old_uid', stoken = 'stok_old'
              WHERE id = 'vault'",
            [],
        )?;
        spaces::add_shared(c, "scope_1")?;
        // A deletion queued against the old collection, and one against a share.
        c.execute(
            "INSERT INTO sync_items (kind, uid, space_id, state)
             VALUES ('note', 'gone_v', 'vault', 'retiring'),
                    ('note', 'gone_s', 'scope_1', 'retiring')",
            [],
        )?;
        c.execute(
            "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev, note_kind)
             VALUES ('note_vault', 'V', '', 0, 1, 1, 1, 'markdown')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "notes",
            "note_vault",
            "item_v",
            "etag_v",
        );
        c.execute(
            "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev, note_kind,
                 space_id)
             VALUES ('note_scoped', 'S', '', 0, 1, 1, 1, 'markdown', 'scope_1')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "notes",
            "note_scoped",
            "item_s",
            "etag_s",
        );
        Ok(())
    })
    .unwrap();

    switch_to_collection(&db, "new_uid").unwrap();

    let waiting: Vec<String> = db
        .with_conn(|c| {
            let mut stmt = c.prepare("SELECT uid FROM sync_items WHERE state = 'retiring'")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    assert_eq!(
        waiting,
        vec!["gone_s".to_string()],
        "a deletion queued against the old collection names an item the new one never had"
    );

    let (uid, stoken) = vault_space(&db);
    assert_eq!(uid.as_deref(), Some("new_uid"));
    assert_eq!(stoken, None, "stale pull cursor is cleared");

    let (v_uid, v_etag, v_dirty): (Option<String>, Option<String>, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (SELECT etag FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (rev > pushed_rev) FROM notes WHERE id = 'note_vault'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();
    assert_eq!(v_uid, None, "vault row's old item uid is cleared");
    assert_eq!(v_etag, None, "vault row's old etag is cleared");
    assert_eq!(v_dirty, 1, "vault row is dirtied to be made again");

    let (s_uid, s_dirty): (Option<String>, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (rev > pushed_rev) FROM notes WHERE id = 'note_scoped'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        s_uid.as_deref(),
        Some("item_s"),
        "scoped row keeps its routing"
    );
    assert_eq!(
        s_dirty, 0,
        "scoped row is not touched by a move of the vault"
    );
}

fn vault_space(db: &Db) -> (Option<String>, Option<String>) {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT collection_uid, stoken FROM spaces WHERE id = 'vault'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
    .unwrap()
}

/// A server with the account's vault collections, as uid and whether it can
/// be used. `made` is what another device makes between this device's list
/// and its create, which the server then refuses.
#[derive(Default)]
struct Server {
    vaults: std::cell::RefCell<Vec<(String, bool)>>,
    made: std::cell::RefCell<Option<String>>,
    created: std::cell::Cell<usize>,
}

impl VaultServer for Server {
    type Collection = (String, bool);

    fn uid(collection: &(String, bool)) -> &str {
        &collection.0
    }

    fn usable(collection: &(String, bool)) -> bool {
        collection.1
    }

    fn fetch(&self, uid: &str) -> AppResult<(String, bool)> {
        self.vaults
            .borrow()
            .iter()
            .find(|(known, _)| known == uid)
            .cloned()
            .ok_or_else(|| AppError::NotFound(uid.into()))
    }

    fn list(&self) -> AppResult<Vec<(String, bool)>> {
        Ok(self.vaults.borrow().clone())
    }

    fn create(&self) -> AppResult<Option<(String, bool)>> {
        if let Some(theirs) = self.made.borrow_mut().take() {
            self.vaults.borrow_mut().push((theirs, true));
            return Ok(None);
        }
        self.created.set(self.created.get() + 1);
        let mine = ("mine".to_string(), true);
        self.vaults.borrow_mut().push(mine.clone());
        Ok(Some(mine))
    }
}

fn dirty_vault_note(db: &Db) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev, note_kind)
             VALUES ('n', 'N', '', 0, 1, 1, 0, 'markdown')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_device_that_loses_the_vault_race_uses_the_vault_that_won() {
    let db = open_memory_for_tests();
    dirty_vault_note(&db);
    let server = Server {
        made: Some("theirs".to_string()).into(),
        ..Server::default()
    };

    let vault = ensure_vault(&db, &server, &[]).unwrap();

    assert_eq!(vault.0, "theirs");
    assert_eq!(server.created.get(), 0);
    assert_eq!(vault_space(&db).0.as_deref(), Some("theirs"));
    let dirty: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (rev > pushed_rev) FROM notes WHERE id = 'n'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(dirty, 1, "the device's notes go up into that vault");
}

#[test]
fn a_new_account_makes_its_vault_and_a_known_one_is_used_as_it_is() {
    let db = open_memory_for_tests();
    let server = Server::default();
    assert_eq!(ensure_vault(&db, &server, &[]).unwrap().0, "mine");
    assert_eq!(vault_space(&db).0.as_deref(), Some("mine"));

    db.with_conn(|c| {
        c.execute("UPDATE spaces SET stoken = 'kept' WHERE id = 'vault'", [])?;
        Ok(())
    })
    .unwrap();
    assert_eq!(ensure_vault(&db, &server, &[]).unwrap().0, "mine");
    assert_eq!(server.created.get(), 1);
    assert_eq!(vault_space(&db).1.as_deref(), Some("kept"));
}

#[test]
fn a_device_that_signs_in_uses_the_vault_the_account_has() {
    let db = open_memory_for_tests();
    let server = Server {
        vaults: vec![("gone".to_string(), false), ("theirs".to_string(), true)].into(),
        ..Server::default()
    };
    assert_eq!(ensure_vault(&db, &server, &[]).unwrap().0, "theirs");
    assert_eq!(server.created.get(), 0);
}
