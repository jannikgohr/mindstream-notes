//! Moving an item from one collection to another in one request: the
//! delete where it was and the create where it goes land together or not
//! at all.

mod common;

use std::iter;

use common::*;
use etebase::error::Error;
use etebase::managers::ItemManager;
use etebase::{Account, Client, Collection, CollectionAccessLevel, Item};

fn items_of(account: &Account, collection: &Collection) -> ItemManager {
    let collections = account.collection_manager().unwrap();
    collections
        .item_manager(&collections.fetch(collection.uid(), None).unwrap())
        .unwrap()
}

/// An item uploaded to `collection`, as its owner's device holds it.
fn uploaded(items: &ItemManager, content: &[u8]) -> Item {
    let item = items.create(&named("note"), content).unwrap();
    items.transaction(iter::once(&item), None).unwrap();
    item
}

/// `item` marked deleted, ready to go up as the source half of a move.
fn deleted(item: &Item) -> Item {
    let mut item = item.clone();
    item.delete().unwrap();
    item
}

fn move_one(
    target: &ItemManager,
    created: &Item,
    source: &Collection,
    gone: &Item,
) -> etebase::error::Result<()> {
    target.move_items(iter::once(created), &[(source.uid(), vec![gone])])
}

fn is_live(items: &ItemManager, uid: &str) -> Option<bool> {
    match items.fetch(uid, None) {
        Ok(item) => Some(!item.is_deleted()),
        Err(Error::NotFound(_)) => None,
        Err(err) => panic!("fetch {uid}: {err:?}"),
    }
}

#[test]
fn a_move_deletes_where_it_was_and_creates_where_it_goes() {
    let owner = signup("move-both");
    let vault = new_collection(&owner, "vault");
    let shared = new_collection(&owner, "shared");
    let (from, to) = (items_of(&owner, &vault), items_of(&owner, &shared));
    let note = uploaded(&from, b"note");

    let created = to.create(&named("note"), b"note").unwrap();
    move_one(&to, &created, &vault, &deleted(&note)).expect("the move lands");

    assert_eq!(is_live(&from, note.uid()), Some(false));
    assert_eq!(is_live(&to, created.uid()), Some(true));
}

#[test]
fn a_move_whose_source_changed_since_leaves_both_collections_as_they_were() {
    let owner = signup("move-stale");
    let vault = new_collection(&owner, "vault");
    let shared = new_collection(&owner, "shared");
    let (from, to) = (items_of(&owner, &vault), items_of(&owner, &shared));
    let note = uploaded(&from, b"note");
    // Another device edits the note before this one's move goes up.
    let mut edited = from.fetch(note.uid(), None).unwrap();
    edited.set_content(b"edited elsewhere").unwrap();
    from.transaction(iter::once(&edited), None).unwrap();

    let created = to.create(&named("note"), b"note").unwrap();
    match move_one(&to, &created, &vault, &deleted(&note)) {
        Err(Error::Conflict(_)) => {}
        other => panic!("a stale source was moved: {other:?}"),
    }
    assert_eq!(is_live(&from, note.uid()), Some(true));
    assert_eq!(is_live(&to, created.uid()), None);
}

#[test]
fn a_move_that_does_not_delete_its_source_is_refused() {
    let owner = signup("move-not-deleted");
    let vault = new_collection(&owner, "vault");
    let shared = new_collection(&owner, "shared");
    let (from, to) = (items_of(&owner, &vault), items_of(&owner, &shared));
    let note = uploaded(&from, b"note");
    let mut changed = note.clone();
    changed.set_content(b"not a delete").unwrap();

    let created = to.create(&named("note"), b"note").unwrap();
    match move_one(&to, &created, &vault, &changed) {
        Err(Error::Http(_)) => {}
        other => panic!("a move wrote to its source: {other:?}"),
    }
    let unknown = from.create(&named("never uploaded"), b"x").unwrap();
    match move_one(&to, &created, &vault, &deleted(&unknown)) {
        Err(Error::Http(_)) => {}
        other => panic!("a move deleted an item its source does not have: {other:?}"),
    }
    assert_eq!(is_live(&from, note.uid()), Some(true));
    assert_eq!(is_live(&to, created.uid()), None);
}

#[test]
fn a_move_needs_write_access_to_both_collections() {
    let owner = signup("move-owner");
    let member = signup("move-member");
    let readable = new_collection(&owner, "read only");
    let writable = new_collection(&owner, "read write");
    share(&owner, &readable, &member, CollectionAccessLevel::ReadOnly);
    share(&owner, &writable, &member, CollectionAccessLevel::ReadWrite);
    let own = new_collection(&member, "member vault");
    let in_readable = uploaded(&items_of(&owner, &readable), b"r");
    let in_writable = uploaded(&items_of(&owner, &writable), b"w");
    let in_own = uploaded(&items_of(&member, &own), b"o");

    // Out of a folder the member can only read.
    let to_own = items_of(&member, &own);
    let created = to_own.create(&named("note"), b"r").unwrap();
    let gone = deleted(
        &items_of(&member, &readable)
            .fetch(in_readable.uid(), None)
            .unwrap(),
    );
    match move_one(&to_own, &created, &readable, &gone) {
        Err(Error::PermissionDenied(_)) => {}
        other => panic!("moved out of a read-only folder: {other:?}"),
    }
    assert_eq!(is_live(&to_own, created.uid()), None);

    // Into it.
    let into_readable = items_of(&member, &readable);
    let created = into_readable.create(&named("note"), b"o").unwrap();
    match move_one(&into_readable, &created, &own, &deleted(&in_own)) {
        Err(Error::PermissionDenied(_)) => {}
        other => panic!("moved into a read-only folder: {other:?}"),
    }
    assert_eq!(is_live(&to_own, in_own.uid()), Some(true));

    // Out of a collection the member is not in at all, into one it is.
    let stranger = new_collection(&owner, "owner only");
    let private = uploaded(&items_of(&owner, &stranger), b"p");
    let into_writable = items_of(&member, &writable);
    let created = into_writable.create(&named("note"), b"p").unwrap();
    match move_one(&into_writable, &created, &stranger, &deleted(&private)) {
        Err(Error::NotFound(_)) => {}
        other => panic!("moved out of someone else's collection: {other:?}"),
    }
    assert_eq!(
        is_live(&items_of(&owner, &stranger), private.uid()),
        Some(true)
    );

    // Between two the member can write to, it goes.
    let gone = deleted(
        &items_of(&member, &writable)
            .fetch(in_writable.uid(), None)
            .unwrap(),
    );
    let created = to_own.create(&named("note"), b"w").unwrap();
    move_one(&to_own, &created, &writable, &gone).expect("a member moves out of a writable folder");
}

#[test]
fn a_move_needs_the_format_of_both_collections() {
    let owner = signup("move-format");
    let vault = new_collection(&owner, "vault");
    let shared = new_collection(&owner, "shared");
    let note = uploaded(&items_of(&owner, &vault), b"note");
    let newer = Account::login_key(
        Client::new_with_format("move-tests", server(), 2).unwrap(),
        &owner.name,
        &owner.key,
    )
    .unwrap();
    newer.mindstream().raise_format(shared.uid()).unwrap();

    // The target is newer than this app.
    let to = items_of(&owner, &shared);
    let created = to.create(&named("note"), b"note").unwrap();
    match move_one(&to, &created, &vault, &deleted(&note)) {
        Err(Error::Refused { status, code, .. }) => {
            assert_eq!((status, code.as_str()), (426, "format_too_old"))
        }
        other => panic!("moved into a space of a newer format: {other:?}"),
    }
    // The source is older than the newer app, which waits for a raise.
    let to = items_of(&newer, &shared);
    let created = to.create(&named("note"), b"note").unwrap();
    let gone = deleted(&items_of(&newer, &vault).fetch(note.uid(), None).unwrap());
    match move_one(&to, &created, &vault, &gone) {
        Err(Error::PermissionDenied(detail)) => assert!(detail.contains("owner"), "{detail}"),
        other => panic!("moved out of a space of an older format: {other:?}"),
    }
    assert_eq!(is_live(&items_of(&owner, &vault), note.uid()), Some(true));
    assert_eq!(is_live(&to, created.uid()), None);
}
