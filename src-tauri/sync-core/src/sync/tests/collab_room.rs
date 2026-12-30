//! Room key derivation and what the room commands make of the server's
//! answers.

use super::*;

/// The wire key must not be the key the note carries. One key for storage
/// at rest and for frames on the wire would mean a compromise of either
/// context compromises both.
#[test]
fn room_key_is_separated_from_the_note_key_and_bound_to_the_note() {
    let note_key = [3_u8; 32];

    let key = room_key("note_uid", &note_key).unwrap();
    assert_ne!(key, note_key);
    // Deterministic: every member has to arrive at the same key.
    assert_eq!(key, room_key("note_uid", &note_key).unwrap());
    // Two notes that somehow share a key still get different rooms.
    assert_ne!(key, room_key("other_uid", &note_key).unwrap());
    assert_ne!(key, room_key("note_uid", &[4_u8; 32]).unwrap());
}

/// Every device has to derive the same key from the same note, on every
/// build that speaks this version of the protocol. A change to the
/// derivation changes this value, and then two builds cannot share a room.
#[test]
fn room_key_is_hkdf_sha256_of_the_note_key_over_the_label_and_uid() {
    let note_key = [3_u8; 32];
    let hkdf = Hkdf::<Sha256>::new(None, &note_key);
    let mut expected = [0_u8; 32];
    hkdf.expand(b"mindstream-live-collab-key/v2note_uid", &mut expected)
        .unwrap();
    assert_eq!(room_key("note_uid", &note_key).unwrap(), expected);
}

/// "You may not enter" stops the editor asking. Anything else is worth
/// another try, so a server restart does not end live collab for the
/// session.
#[test]
fn only_a_refusal_ends_the_attempts_to_enter_a_room() {
    for refusal in [
        EtebaseError::NotFound("gone".into()),
        EtebaseError::Unauthorized("signed out".into()),
        EtebaseError::PermissionDenied("no".into()),
        EtebaseError::Refused {
            status: 426,
            code: "format_too_old".into(),
            detail: "update".into(),
        },
    ] {
        assert!(room_entry_refused(&refusal), "{refusal}");
    }
    for transient in [
        EtebaseError::Connection("refused".into()),
        EtebaseError::ServerError("500".into()),
        EtebaseError::TemporaryServerError("503".into()),
        EtebaseError::Http("429".into()),
    ] {
        assert!(!room_entry_refused(&transient), "{transient}");
    }
}

/// A note of a version this app cannot write has no room here: an editor in
/// it could send edits the storage refuses.
#[test]
fn a_note_of_an_unknown_version_has_no_room() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET collection_uid = 'col_vault' WHERE id = 'vault'",
            [],
        )?;
        c.execute(
            "INSERT INTO notes (id, title, created, modified) VALUES ('n', 'N', 1, 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", "n", "uid_n", "e");
        Ok(())
    })
    .unwrap();
    assert_eq!(
        room_of(&db, "n").unwrap(),
        Some(("col_vault".to_string(), "uid_n".to_string()))
    );
    db.with_conn(|c| {
        mindstream_storage_core::note_schema::write_pulled(c, ["n"], || {
            Ok(c.execute("UPDATE notes SET payload_schema = 4 WHERE id = 'n'", [])?)
        })
    })
    .unwrap();
    assert_eq!(room_of(&db, "n").unwrap(), None);
}

/// The key a sync learned is kept once the sync is over. One that is cut off
/// after the pull has written a moved note's new item, whose key is another:
/// the room of the note must not be entered with the old one, which nobody
/// else in it has.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_moved_notes_room_opens_with_its_new_key_after_a_sync_that_was_cut_off() {
    use super::quarantine::{move_note, new_note, shared_space, signup};
    let (account, username) = signup("room-key");
    let seal = room_keys::Seal::from_session_secret(&[9; 32]).unwrap();
    let sync = |db: &Db| {
        run(db, &account, Some(&username), Some(&seal), &|_| {})
            .map(|mut delta| {
                room_keys::keep(db, Some(&seal), std::mem::take(&mut delta.room_keys)).unwrap();
            })
            .map_err(|_| "cut off")
    };
    let room = |db: &Db| {
        let (collection, item) = room_of(db, "n").unwrap().unwrap();
        let info = room_info(db, &account, Some(&seal), "n", collection, item)
            .unwrap()
            .unwrap();
        (info.item, info.key_b64)
    };
    let here = open_memory_for_tests();
    let there = open_memory_for_tests();
    shared_space(&here, &account, &username, "s-root");
    new_note(&here, "n");
    sync(&here).unwrap();
    sync(&there).unwrap();
    assert_eq!(room(&here), room(&there));

    move_note(&here, "n", Some("s-root"));
    sync(&here).unwrap();
    new_note(&there, "unsent");
    limit_bodies(Some((0, Refusal::Cut)));
    assert_eq!(sync(&there), Err("cut off"));
    limit_bodies(None);
    assert_eq!(room(&here), room(&there));

    // And once the move is long done.
    sync(&there).unwrap();
    assert_eq!(room(&here), room(&there));
}
