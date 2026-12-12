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
            Ok(c.execute("UPDATE notes SET payload_schema = 3 WHERE id = 'n'", [])?)
        })
    })
    .unwrap();
    assert_eq!(room_of(&db, "n").unwrap(), None);
}
