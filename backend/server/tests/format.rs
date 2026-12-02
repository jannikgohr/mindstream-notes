//! The format of a space and the protocol level of a client: who may raise
//! the one, and what the server says when either side is behind.

mod common;

use std::iter;

use common::*;
use etebase::error::Error;
use etebase::{Account, Client, CollectionAccessLevel};

/// The same account on a device whose app reads and writes `format`.
fn device_at(account: &TestAccount, format: u32) -> Account {
    let client = Client::new_with_format("format-tests", server(), format).expect("client");
    Account::login_key(client, &account.name, &account.key).expect("login")
}

fn format_of(account: &Account, uid: &str) -> Option<u32> {
    account
        .collection_manager()
        .unwrap()
        .fetch(uid, None)
        .unwrap()
        .format()
}

fn write_one(account: &Account, uid: &str) -> etebase::error::Result<()> {
    let collections = account.collection_manager().unwrap();
    let collection = collections.fetch(uid, None).unwrap();
    let items = collections.item_manager(&collection).unwrap();
    let item = items.create(&named("note"), b"content").unwrap();
    items.batch(iter::once(&item), None)
}

fn refused_with(result: etebase::error::Result<()>, expected: &str) {
    match result {
        Err(Error::Refused { status, code, .. }) => {
            assert_eq!((status, code.as_str()), (426, expected))
        }
        other => panic!("expected a {expected} refusal, got {other:?}"),
    }
}

#[test]
fn a_space_starts_at_its_creators_format() {
    let account = signup("format-new");
    let newer = device_at(&account, 3);
    let collection = new_collection(&newer, "vault");
    assert_eq!(format_of(&newer, collection.uid()), Some(3));
    assert_eq!(
        format_of(&account, new_collection(&account, "old").uid()),
        Some(1)
    );
}

#[test]
fn an_app_older_than_the_space_may_not_write_to_it() {
    let account = signup("format-old");
    let collection = new_collection(&account, "vault");
    let newer = device_at(&account, 2);
    newer
        .mindstream()
        .raise_format(collection.uid())
        .expect("any device of the owner raises");
    assert_eq!(format_of(&account, collection.uid()), Some(2));

    refused_with(write_one(&account, collection.uid()), "format_too_old");
    write_one(&newer, collection.uid()).expect("the newer app writes");

    // Nor may it edit live: a room carries edits like a write.
    let collections = newer.collection_manager().unwrap();
    let items = collections
        .item_manager(&collections.fetch(collection.uid(), None).unwrap())
        .unwrap();
    let note = items.list(None).unwrap().data()[0].uid().to_owned();
    match account.mindstream().room_ticket(collection.uid(), &note) {
        Err(Error::Refused { status, code, .. }) => {
            assert_eq!((status, code.as_str()), (426, "format_too_old"))
        }
        other => panic!("an older app got into a raised space's room: {other:?}"),
    }
    newer
        .mindstream()
        .room_ticket(collection.uid(), &note)
        .expect("the newer app enters");
}

#[test]
fn an_app_newer_than_the_space_waits_for_it_to_be_raised() {
    let account = signup("format-ahead");
    let collection = new_collection(&account, "vault");
    let newer = device_at(&account, 2);
    match write_one(&newer, collection.uid()) {
        Err(Error::PermissionDenied(detail)) => assert!(detail.contains("owner"), "{detail}"),
        other => panic!("expected the write to wait for a raise, got {other:?}"),
    }
}

#[test]
fn the_format_never_goes_down() {
    let account = signup("format-down");
    let collection = new_collection(&account, "vault");
    device_at(&account, 3)
        .mindstream()
        .raise_format(collection.uid())
        .unwrap();
    // Raising to where it is changes nothing.
    device_at(&account, 3)
        .mindstream()
        .raise_format(collection.uid())
        .unwrap();
    let lower = device_at(&account, 2)
        .mindstream()
        .raise_format(collection.uid());
    refused_with(lower, "format_too_old");
    assert_eq!(format_of(&account, collection.uid()), Some(3));
}

#[test]
fn only_the_owner_raises_a_shared_folders_format() {
    let owner = signup("format-owner");
    let member = signup("format-member");
    let collection = new_collection(&owner, "shared");
    share(&owner, &collection, &member, CollectionAccessLevel::Admin);

    let newer_member = device_at(&member, 2);
    match newer_member.mindstream().raise_format(collection.uid()) {
        Err(Error::PermissionDenied(detail)) => assert!(detail.contains("owner"), "{detail}"),
        other => panic!("an admin who is not the owner raised the format: {other:?}"),
    }
    assert_eq!(format_of(&member, collection.uid()), Some(1));
    write_one(&member, collection.uid()).expect("the member's own app still writes");

    device_at(&owner, 2)
        .mindstream()
        .raise_format(collection.uid())
        .expect("the owner raises");
    assert_eq!(format_of(&member, collection.uid()), Some(2));
    refused_with(write_one(&member, collection.uid()), "format_too_old");
    write_one(&newer_member, collection.uid()).expect("the member's newer app writes");
}

/// Stop Sharing pulls the folder one last time and then deletes it. A raise
/// from the owner's newer app can land in between, and the delete still
/// ends the share.
#[test]
fn the_owner_stops_sharing_a_folder_raised_after_the_last_pull() {
    let owner = signup("format-unshare");
    let member = signup("format-unshare-member");
    let collection = new_collection(&owner, "shared");
    share(
        &owner,
        &collection,
        &member,
        CollectionAccessLevel::ReadWrite,
    );
    let collections = owner.collection_manager().unwrap();
    let mut pulled = collections.fetch(collection.uid(), None).unwrap();

    device_at(&owner, 2)
        .mindstream()
        .raise_format(collection.uid())
        .expect("the owner's newer app raises");
    pulled.delete().unwrap();
    collections
        .upload(&pulled, None)
        .expect("the delete goes through");

    assert!(collections
        .fetch(collection.uid(), None)
        .unwrap()
        .is_deleted());
    assert!(member
        .collection_manager()
        .unwrap()
        .fetch(collection.uid(), None)
        .is_err());
}

#[test]
fn a_raise_shows_in_the_changes_since_a_cursor() {
    let account = signup("format-listed");
    let collection = new_collection(&account, "vault");
    let collections = account.collection_manager().unwrap();
    let before = collections.list(COLLECTION_TYPE, None).unwrap();
    let cursor = before.stoken().map(str::to_owned);

    device_at(&account, 2)
        .mindstream()
        .raise_format(collection.uid())
        .unwrap();
    let options = etebase::FetchOptions::new().stoken(cursor.as_deref());
    let after = collections.list(COLLECTION_TYPE, Some(&options)).unwrap();
    let listed: Vec<_> = after
        .data()
        .iter()
        .map(|col| (col.uid().to_owned(), col.format()))
        .collect();
    assert_eq!(listed, [(collection.uid().to_owned(), Some(2))]);
}

/// A client names its protocol level, and the server says which side is
/// behind when it is not its own.
#[tokio::test]
async fn a_protocol_mismatch_says_which_side_to_update() {
    let http = common::http();
    let info = format!("{}/api/v1/mindstream/info/", server());
    for (level, code) in [
        ("1", Some("client_protocol_too_old")),
        ("3", Some("client_protocol_too_new")),
        ("2", None),
    ] {
        let response = http
            .get(&info)
            .header("mindstream-protocol", level)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let body = response.bytes().await.unwrap();
        match code {
            Some(code) => {
                assert_eq!(status, 426, "level {level}");
                let refusal: serde_json::Value = rmp_serde::from_slice(&body).unwrap();
                assert_eq!(refusal["code"], code);
            }
            None => assert_eq!(status, 200, "level {level}"),
        }
    }
    let plain = http.get(&info).send().await.unwrap();
    assert_eq!(plain.status(), 200, "a request without the header passes");
}
