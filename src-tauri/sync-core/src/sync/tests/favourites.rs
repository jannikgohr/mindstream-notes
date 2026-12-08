//! A favourite is the account's: it goes up into the vault, whatever space
//! the note is in, so the members of a shared folder never see each other's.
//! Like the quarantine tests whose helpers it uses, it syncs against a
//! development sync server with open signup: MINDSTREAM_TEST_SERVER_URL
//! selects it.

use super::quarantine::{move_note, new_note, shared_space, signup, sync};
use super::*;

fn mark(db: &Db, id: &str, favourite: bool) {
    db.with_conn(|c| mindstream_storage_core::favourites::set(c, id, favourite))
        .unwrap();
}

fn marked(db: &Db, id: &str) -> bool {
    db.with_conn(|c| mindstream_storage_core::notes::load(c, id))
        .unwrap()
        .summary
        .favourite
}

/// The notes the live favourite items of `space` name.
fn favourites_in(account: &Account, space: &str) -> Vec<String> {
    let cm = account.collection_manager().unwrap();
    let im = cm.item_manager(&cm.fetch(space, None).unwrap()).unwrap();
    let mut ids = Vec::new();
    for item in im.list(None).unwrap().data() {
        if item.is_deleted() || ItemMeta::of(item).item_type.as_deref() != Some(ITEM_TYPE_FAVOURITE)
        {
            continue;
        }
        let payload: FavouritePayload = rmp_serde::from_slice(&item.content().unwrap()).unwrap();
        ids.push(payload.id);
    }
    ids
}

/// Delete the note `id` of `space` for good, straight on the server, as
/// another member's device would.
fn delete_for_good_elsewhere(account: &Account, space: &str, id: &str) {
    let cm = account.collection_manager().unwrap();
    let im = cm.item_manager(&cm.fetch(space, None).unwrap()).unwrap();
    let mut item = im
        .list(None)
        .unwrap()
        .data()
        .iter()
        .find(|item| {
            !item.is_deleted()
                && item
                    .content()
                    .ok()
                    .and_then(|raw| NotePayload::pulled(&raw).ok())
                    .is_some_and(|note| note.id == id)
        })
        .unwrap()
        .clone();
    let mut meta = ItemMeta::for_delete(&item, ITEM_TYPE_NOTE);
    meta.mtime = Some(now_unix_ms());
    meta.order = Some(mindstream_storage_core::moves::MoveKey {
        moved_at: now_unix_ms(),
        ..Default::default()
    });
    meta.row = Some(id.into());
    meta.set_on(&mut item).unwrap();
    item.delete().unwrap();
    im.transaction([&item].into_iter(), None).unwrap();
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_favourite_of_a_shared_note_follows_the_account_and_stays_out_of_the_share() {
    let (account, username) = signup("favourites");
    let first = open_memory_for_tests();
    let share = shared_space(&first, &account, &username, "s-root");
    new_note(&first, "n");
    move_note(&first, "n", Some("s-root"));
    sync(&first, &account, &username).unwrap();
    let vault = first.with_conn(spaces::vault_collection).unwrap().unwrap();
    let second = open_memory_for_tests();
    sync(&second, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();

    // Both devices mark the note before either hears of the other.
    mark(&first, "n", true);
    mark(&second, "n", true);
    sync(&first, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();
    sync(&first, &account, &username).unwrap();
    assert!(marked(&first, "n") && marked(&second, "n"));
    assert_eq!(favourites_in(&account, &vault), ["n"]);
    assert!(favourites_in(&account, &share).is_empty());

    // Unmarked on one device, it is unmarked on the other.
    mark(&second, "n", false);
    sync(&second, &account, &username).unwrap();
    sync(&first, &account, &username).unwrap();
    assert!(!marked(&first, "n"));
    assert!(favourites_in(&account, &vault).is_empty());

    // Marked again, it goes up under a new item.
    mark(&first, "n", true);
    sync(&first, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();
    assert!(marked(&second, "n"));
    assert_eq!(favourites_in(&account, &vault), ["n"]);

    // Unmarked and marked again before a sync, it never reads as unmarked
    // elsewhere.
    mark(&first, "n", false);
    mark(&first, "n", true);
    sync(&first, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();
    assert!(marked(&second, "n"));
    assert_eq!(favourites_in(&account, &vault), ["n"]);

    // Another member deletes the note for good: the favourite goes with it,
    // on both devices and on the server.
    delete_for_good_elsewhere(&account, &share, "n");
    sync(&first, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();
    for db in [&first, &second] {
        let left: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM favourites", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(left, 0);
    }
    assert!(favourites_in(&account, &vault).is_empty());
}
