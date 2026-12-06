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
        ("1", Some("server_protocol_too_new")),
        ("3", Some("server_protocol_too_old")),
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
    let plain = reqwest::Client::new().get(&info).send().await.unwrap();
    assert_eq!(plain.status(), 200, "an app that names no level may ask");
}

async fn pool() -> sqlx::PgPool {
    sqlx::PgPool::connect(&database_url())
        .await
        .expect("connect to the test database")
}

async fn count(pool: &sqlx::PgPool, sql: &str, name: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// An answer from the server, with the refusal code if it gave one.
async fn outcome(response: reqwest::Response) -> (u16, String) {
    let status = response.status().as_u16();
    let body: serde_json::Value =
        rmp_serde::from_slice(&response.bytes().await.unwrap()).unwrap_or_default();
    (status, body["code"].as_str().unwrap_or("").to_owned())
}

/// What 0.4.0 shows as "update the app": it names no protocol level, and its
/// sign-in and sign-up turn this code into that sentence.
fn too_old() -> (u16, String) {
    (426, "server_protocol_too_new".to_owned())
}

/// 0.4.0 names no protocol level. A 0.5 server must not let it make an
/// account or a session: signed in, it lists no shared folders and removes
/// its own copies of them.
#[tokio::test]
async fn an_app_that_names_no_protocol_cannot_sign_up_or_sign_in() {
    use common::keyed::{new_key, public, signed_body, Person};
    use serde_bytes::ByteBuf;

    let url = server();
    let pool = pool().await;
    let old = reqwest::Client::new();
    let api = |path: &str| format!("{url}/api/v1{path}");

    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Signup {
        user: serde_json::Value,
        salt: ByteBuf,
        login_pubkey: ByteBuf,
        pubkey: ByteBuf,
        encrypted_content: ByteBuf,
        recovery_pubkey: ByteBuf,
        recovery_encrypted_content: ByteBuf,
    }
    let name = username("old-signup");
    let body = Signup {
        user: serde_json::json!({ "username": name, "email": format!("{name}@test.local") }),
        salt: ByteBuf::from(vec![1; 32]),
        login_pubkey: ByteBuf::from(public(&new_key())),
        pubkey: ByteBuf::from(vec![3; 32]),
        encrypted_content: ByteBuf::from(vec![4; 64]),
        recovery_pubkey: ByteBuf::from(public(&new_key())),
        recovery_encrypted_content: ByteBuf::from(vec![5; 72]),
    };
    let signup = old
        .post(api("/authentication/signup/"))
        .body(rmp_serde::to_vec_named(&body).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(outcome(signup).await, too_old(), "sign-up");
    let accounts = "SELECT count(*) FROM accounts WHERE username_key = lower($1)";
    assert_eq!(count(&pool, accounts, &name).await, 0, "no account made");

    // An account made by a 0.5 app, signed in to from 0.4.0.
    let person = Person::signup(url, "old-login", true).await;
    let sessions = "SELECT count(*) FROM sessions s JOIN accounts a ON a.id = s.account_id
                    WHERE a.username_key = lower($1)";
    let before = count(&pool, sessions, &person.name).await;
    let challenge = old
        .post(api("/authentication/login_challenge/"))
        .body(rmp_serde::to_vec_named(&serde_json::json!({ "username": person.name })).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(outcome(challenge).await, too_old(), "login challenge");
    let login = old
        .post(api("/authentication/login/"))
        .body(signed_body(url, &person.name, &person.login, "login").await)
        .send()
        .await
        .unwrap();
    assert_eq!(outcome(login).await, too_old(), "login");
    assert_eq!(
        count(&pool, sessions, &person.name).await,
        before,
        "no session made"
    );
}

/// A session that a 0.4.0 app holds anyway gets nothing and changes nothing:
/// not the list of collections a sync opens with, not the vault's items, and
/// no vault of its own.
#[tokio::test]
async fn an_app_that_names_no_protocol_cannot_sync() {
    let pool = pool().await;
    let device = raw::Device::signup(server(), "old-sync").await;
    let (vault, status, _) = device.create_collection_as(true).await;
    assert_eq!(status, 201);
    device.add_item(&vault).await;
    let old = device.without_protocol();
    let collections = "SELECT count(*) FROM collections c JOIN accounts a ON a.id = c.owner_id
                       WHERE a.username_key = lower($1)";
    let items = "SELECT count(*) FROM items i JOIN collections c ON c.id = i.collection_id
                 JOIN accounts a ON a.id = c.owner_id WHERE a.username_key = lower($1)";
    let before = (
        count(&pool, collections, &device.name).await,
        count(&pool, items, &device.name).await,
    );

    let list = serde_json::json!({ "collectionTypes": [] });
    let (status, body) = old
        .call(
            reqwest::Method::POST,
            "/collection/list_multi/",
            Some(&list),
        )
        .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (426, Some("server_protocol_too_new"))
    );
    let (status, body) = old
        .call::<()>(
            reqwest::Method::GET,
            &format!("/collection/{vault}/item/"),
            None,
        )
        .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (426, Some("server_protocol_too_new"))
    );
    let (_, status, body) = old.create_collection_as(true).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (426, Some("server_protocol_too_new"))
    );
    let (status, _) = old.try_add_item(&vault).await;
    assert_eq!(status, 426, "item push");

    let after = (
        count(&pool, collections, &device.name).await,
        count(&pool, items, &device.name).await,
    );
    assert_eq!(after, before, "nothing written");
}

/// Every route but the ones that have to stay open refuses an app that names
/// no protocol level, before it looks at who is asking or what is sent.
/// `/mindstream/info/` is how an app learns the server's level, and the two
/// sockets are opened where no header can be set: a web view's room socket
/// takes a ticket, and the feed a session, which only the routes here give.
#[tokio::test]
async fn every_route_but_the_open_ones_needs_a_protocol_level() {
    use reqwest::Method;
    let old = reqwest::Client::new();
    let c = "c0ll3ct10n";
    let i = "1t3m";
    let routes = [
        (Method::GET, "/mindstream/usage/".to_owned()),
        (Method::GET, "/mindstream/security/".to_owned()),
        (Method::POST, "/mindstream/totp/enroll/".to_owned()),
        (Method::POST, "/mindstream/totp/confirm/".to_owned()),
        (Method::POST, "/mindstream/totp/disable/".to_owned()),
        (Method::POST, "/mindstream/backup-codes/".to_owned()),
        (Method::PUT, "/mindstream/recovery/".to_owned()),
        (Method::GET, "/mindstream/sessions/".to_owned()),
        (
            Method::POST,
            "/mindstream/sessions/revoke-others/".to_owned(),
        ),
        (Method::DELETE, "/mindstream/sessions/1/".to_owned()),
        (
            Method::POST,
            format!("/collection/{c}/item/{i}/room-ticket/"),
        ),
        (Method::GET, "/authentication/is_etebase/".to_owned()),
        (Method::POST, "/authentication/signup/".to_owned()),
        (Method::POST, "/authentication/login_challenge/".to_owned()),
        (Method::POST, "/authentication/login/".to_owned()),
        (Method::POST, "/authentication/logout/".to_owned()),
        (Method::POST, "/authentication/change_password/".to_owned()),
        (Method::POST, "/authentication/dashboard_url/".to_owned()),
        (Method::POST, "/authentication/recover/".to_owned()),
        (Method::POST, "/authentication/recover/complete/".to_owned()),
        (Method::GET, "/collection/".to_owned()),
        (Method::POST, "/collection/".to_owned()),
        (Method::POST, "/collection/list_multi/".to_owned()),
        (Method::GET, format!("/collection/{c}/")),
        (Method::POST, format!("/collection/{c}/format/")),
        (Method::GET, format!("/collection/{c}/item/")),
        (Method::POST, format!("/collection/{c}/item/fetch_updates/")),
        (Method::POST, format!("/collection/{c}/item/batch/")),
        (Method::POST, format!("/collection/{c}/item/transaction/")),
        (Method::POST, format!("/collection/{c}/item/move/")),
        (Method::GET, format!("/collection/{c}/item/{i}/")),
        (Method::GET, format!("/collection/{c}/item/{i}/revision/")),
        (Method::PUT, format!("/collection/{c}/item/{i}/chunk/ch/")),
        (
            Method::GET,
            format!("/collection/{c}/item/{i}/chunk/ch/download/"),
        ),
        (Method::GET, format!("/collection/{c}/member/")),
        (Method::POST, format!("/collection/{c}/member/leave/")),
        (Method::DELETE, format!("/collection/{c}/member/someone/")),
        (Method::PATCH, format!("/collection/{c}/member/someone/")),
        (Method::GET, "/invitation/incoming/".to_owned()),
        (Method::GET, "/invitation/incoming/inv/".to_owned()),
        (Method::DELETE, "/invitation/incoming/inv/".to_owned()),
        (Method::POST, "/invitation/incoming/inv/accept/".to_owned()),
        (Method::GET, "/invitation/outgoing/".to_owned()),
        (Method::POST, "/invitation/outgoing/".to_owned()),
        (
            Method::GET,
            "/invitation/outgoing/fetch_user_profile/".to_owned(),
        ),
        (Method::DELETE, "/invitation/outgoing/inv/".to_owned()),
        (Method::GET, "/mindstream/link/".to_owned()),
        (Method::POST, "/mindstream/link/".to_owned()),
        (Method::DELETE, "/mindstream/link/l1nk/".to_owned()),
        (Method::POST, "/mindstream/link/l1nk/open/".to_owned()),
        (Method::POST, "/mindstream/link/l1nk/claim/".to_owned()),
    ];
    for (method, path) in routes {
        let response = old
            .request(method.clone(), format!("{}/api/v1{path}", server()))
            .header("Authorization", "Token not-a-session")
            .send()
            .await
            .unwrap();
        assert_eq!(outcome(response).await, too_old(), "{method} {path}");
    }
    for path in ["/mindstream/info/", "/mindstream/feed/", "/room/"] {
        let response = old
            .get(format!("{}/api/v1{path}", server()))
            .send()
            .await
            .unwrap();
        assert_ne!(response.status().as_u16(), 426, "{path} stays open");
    }
}
