//! An account has one vault: the server refuses a second one, also when
//! two devices make theirs at the same moment.

mod common;

use common::raw::Device;
use common::*;
use etebase::error::Error;

fn new_vault(account: &etebase::Account) -> etebase::error::Result<String> {
    let collections = account.collection_manager().unwrap();
    let vault = collections
        .create("mindstream.vault", &named("Vault"), b"")
        .unwrap();
    collections.upload_vault(&vault)?;
    Ok(vault.uid().to_owned())
}

#[test]
fn a_second_vault_is_refused_and_other_collections_are_not() {
    let alice = signup("vault-alice");
    let first = new_vault(&alice).expect("the first vault");
    match new_vault(&alice) {
        Err(Error::Conflict(conflict)) => assert!(conflict.detail.contains("vault"), "{conflict}"),
        other => panic!("expected the second vault to be refused, got {other:?}"),
    }

    let collections = alice.collection_manager().unwrap();
    let listed = collections.list("mindstream.vault", None).unwrap();
    let uids: Vec<&str> = listed.data().iter().map(|c| c.uid()).collect();
    assert_eq!(uids, [first.as_str()]);

    new_collection(&alice, "one");
    new_collection(&alice, "two");

    let bob = signup("vault-bob");
    new_vault(&bob).expect("another account's vault");
}

#[tokio::test(flavor = "multi_thread")]
async fn of_vaults_made_at_once_one_is_kept() {
    let device = Device::signup(server(), "vault-race").await;
    let attempts = (0..8).map(|_| device.create_collection_as(true));
    let answers = futures_util::future::join_all(attempts).await;

    let made = answers
        .iter()
        .filter(|(_, status, _)| *status == 201)
        .count();
    assert_eq!(made, 1, "{answers:?}");
    for (_, status, body) in answers.iter().filter(|(_, status, _)| *status != 201) {
        assert_eq!(*status, 409);
        assert_eq!(body["code"].as_str(), Some("vault_exists"), "{body:?}");
    }

    let (_, status, _) = device.create_collection_as(false).await;
    assert_eq!(status, 201, "a collection that is not the vault");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_vault_makes_room_for_a_new_one() {
    let device = Device::signup(server(), "vault-deleted").await;
    let (first, status, _) = device.create_collection_as(true).await;
    assert_eq!(status, 201);
    device.delete_item(&first, &first).await;

    let (_, status, body) = device.create_collection_as(true).await;
    assert_eq!(status, 201, "{body:?}");
    let (_, status, body) = device.create_collection_as(true).await;
    assert_eq!(status, 409, "{body:?}");
    assert_eq!(body["code"].as_str(), Some("vault_exists"), "{body:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_collection_is_named_like_the_apps_vault() {
    let device = Device::signup(server(), "vault-named").await;
    for vault in [false, true] {
        let (_, status, body) = device.create_collection_named("vault", vault).await;
        assert_eq!(status, 400, "{body:?}");
        assert_eq!(body["code"].as_str(), Some("reserved_uid"), "{body:?}");
    }
}

/// A collection deleted from the start could never be written to, and as a
/// vault it would keep the account from making one it can use.
#[tokio::test(flavor = "multi_thread")]
async fn a_collection_deleted_from_the_start_is_refused() {
    let device = Device::signup(server(), "vault-born-deleted").await;
    for vault in [true, false] {
        let (status, body) = device.create_deleted_collection(vault).await;
        assert_eq!(status, 400, "vault={vault}: {body:?}");
    }
    let (_, status, body) = device.create_collection_as(true).await;
    assert_eq!(status, 201, "{body:?}");
}
