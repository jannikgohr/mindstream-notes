//! What must hold when two things happen at once, or when the server missed
//! hearing of one of them.
//!
//! Each test here pins a way the server once got it wrong. They hold one
//! side still with a lock the test controls, so the order of events is the
//! test's choice and not the scheduler's.

mod common;

use std::time::Duration;

use common::keyed::{new_key, public, refused, Authenticator, Extra, Person};
use common::raw::{Device, Frame, ADMIN, JOINED, READ_WRITE, UPDATE};
use common::wait_until_blocked;
use mindstream_server::admin;
use mindstream_server::limits::Entitlements;
use reqwest::Method;
use serde::Deserialize;

/// The tests here hold locks in the database the test servers share. Two
/// of them running at once can each end up waiting for what the other
/// holds, with the test code in between where the database cannot see the
/// cycle and break it. So they take turns.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn pool() -> sqlx::PgPool {
    sqlx::PgPool::connect(&common::database_url())
        .await
        .expect("connect to the test database")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listing {
    data: Vec<ListedCollection>,
    stoken: String,
    #[serde(default)]
    removed_memberships: Option<Vec<Removed>>,
}

#[derive(Deserialize)]
struct ListedCollection {
    item: ListedItem,
}

#[derive(Deserialize)]
struct ListedItem {
    uid: String,
}

#[derive(Deserialize)]
struct Removed {
    uid: String,
}

async fn list_collections(device: &Device, cursor: Option<&str>) -> Listing {
    let mut request = common::http()
        .get(format!("{}/api/v1/collection/", device.url))
        .header("Authorization", format!("Token {}", device.token));
    if let Some(cursor) = cursor {
        request = request.query(&[("stoken", cursor)]);
    }
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), 200);
    rmp_serde::from_slice(&response.bytes().await.unwrap()).unwrap()
}

/// A collection listing is built from two reads, the collections that
/// changed and the memberships that were lost, and hands out one cursor for
/// both. A change that commits between the two must not end up behind the
/// cursor without having been in the answer.
#[tokio::test]
async fn collection_cursor_never_passes_a_change_it_did_not_report() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let url = common::server();
    let device = Device::signup(url, "cursor-reader").await;
    let owner = Device::signup(url, "cursor-owner").await;
    let retained = device.create_collection().await;
    let removed = owner.create_collection().await;
    owner.share(&removed, &device, ADMIN).await;
    let cursor = list_collections(&device, None).await.stoken;

    // Hold the second read still by locking the table it reads.
    let pool = pool().await;
    let mut barrier = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE removed_members IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *barrier)
        .await
        .unwrap();
    let read = list_collections(&device, Some(&cursor));
    let change = async {
        wait_until_blocked(&pool, "SELECT c.uid, r.stoken").await;
        // First an ordinary change in a collection the reader keeps.
        device.add_item(&retained).await;
        // Then, later in the order of changes, the loss of the other one,
        // made the way the server makes it.
        let account: i64 = sqlx::query_scalar("SELECT id FROM accounts WHERE username = $1")
            .bind(&device.name)
            .fetch_one(&mut *barrier)
            .await
            .unwrap();
        let collection: i64 = sqlx::query_scalar("SELECT id FROM collections WHERE uid = $1")
            .bind(&removed)
            .fetch_one(&mut *barrier)
            .await
            .unwrap();
        sqlx::query("DELETE FROM members WHERE collection_id = $1 AND account_id = $2")
            .bind(collection)
            .bind(account)
            .execute(&mut *barrier)
            .await
            .unwrap();
        let stoken: i64 =
            sqlx::query_scalar("UPDATE change_counter SET value = value + 1 RETURNING value")
                .fetch_one(&mut *barrier)
                .await
                .unwrap();
        sqlx::query("UPDATE collections SET stoken = $2 WHERE id = $1")
            .bind(collection)
            .bind(stoken)
            .execute(&mut *barrier)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO removed_members (collection_id, account_id, stoken) VALUES ($1, $2, $3)",
        )
        .bind(collection)
        .bind(account)
        .bind(stoken)
        .execute(&mut *barrier)
        .await
        .unwrap();
        barrier.commit().await.unwrap();
    };
    let (first, _) = tokio::join!(read, change);

    // Whatever the first answer held, following its cursor must bring the
    // rest: the edit in the retained collection, and the lost membership.
    let second = list_collections(&device, Some(&first.stoken)).await;
    let reported = |listing: &Listing, uid: &str| {
        listing
            .data
            .iter()
            .any(|collection| collection.item.uid == uid)
    };
    assert!(
        reported(&first, &retained) || reported(&second, &retained),
        "the change in the retained collection was skipped"
    );
    let lost = |listing: &Listing| {
        listing
            .removed_memberships
            .iter()
            .flatten()
            .any(|collection| collection.uid == removed)
    };
    assert!(
        lost(&first) || lost(&second),
        "the lost membership was skipped"
    );
}

/// A page of items is built from two reads, what the items weigh and the
/// items. An answer that says it is the last one must hold a state the
/// collection was in: an app that gets a picture without the note showing it
/// takes the note for gone and leaves the picture out, for good.
#[tokio::test]
async fn last_page_of_items_leaves_out_nothing_that_was_there() {
    #[derive(Deserialize)]
    struct Page {
        data: Vec<ListedItem>,
        done: bool,
        stoken: String,
    }
    async fn list(device: &Device, collection: &str, cursor: &str) -> Page {
        let response = common::http()
            .get(format!(
                "{}/api/v1/collection/{collection}/item/",
                device.url
            ))
            .header("Authorization", format!("Token {}", device.token))
            .query(&[("stoken", cursor)])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        rmp_serde::from_slice(&response.bytes().await.unwrap()).unwrap()
    }

    let _turn = ONE_AT_A_TIME.lock().await;
    let device = Device::signup(common::server(), "page-reader").await;
    let collection = device.create_collection().await;
    let known = device.add_item(&collection).await;
    let cursor = list_collections(&device, None).await.stoken;
    let note = device.add_item(&collection).await;
    let picture = device.add_item(&collection).await;

    // Hold the read still until it asks for the items. Locks are given out in
    // the order they were asked for, so one that is asked for while a
    // statement waits comes right after it, unless the read keeps its own.
    let pool = pool().await;
    let lock = async || {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE revisions IN ACCESS EXCLUSIVE MODE -- gate")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx
    };
    let gate = lock().await;
    let answered = tokio::sync::Notify::new();
    let read = async {
        let page = list(&device, &collection, &cursor).await;
        answered.notify_one();
        page
    };
    let next = async |gate: sqlx::Transaction<'static, sqlx::Postgres>| {
        let release = async {
            wait_until_blocked(&pool, "MODE -- gate").await;
            gate.commit().await.unwrap();
        };
        tokio::join!(lock(), release).0
    };
    let change = async {
        let mut gate = gate;
        loop {
            tokio::select! {
                () = wait_until_blocked(&pool, "SELECT c.id, c.owner_id") => {}
                () = wait_until_blocked(&pool, "octet_length(i.encryption_key)") => {}
                () = wait_until_blocked(&pool, "SELECT i.uid, i.version") => break,
                () = answered.notified() => break,
            }
            gate = next(gate).await;
        }
        // Edits of an item the reader has, and of the note after it.
        for uid in [&known, &note] {
            sqlx::query(
                "WITH next AS (UPDATE change_counter SET value = value + 1 RETURNING value)
                 UPDATE items SET stoken = next.value FROM next WHERE uid = $1",
            )
            .bind(uid)
            .execute(&mut *gate)
            .await
            .unwrap();
        }
        gate.commit().await.unwrap();
    };
    let (page, ()) = tokio::join!(read, change);

    assert!(page.done);
    let has = |uid: &str| page.data.iter().any(|item| item.uid == uid);
    assert!(has(&picture));
    assert!(has(&note), "the picture came without its note");

    // The edits come with the next page.
    let next = list(&device, &collection, &page.stoken).await;
    let next: Vec<&str> = next.data.iter().map(|item| item.uid.as_str()).collect();
    assert_eq!(next, [known, note]);
}

/// Signing in and changing the password take turns. A sign-in with the old
/// password that is under way while the password changes either finishes
/// first, and is then signed out with every other device, or goes second and
/// finds the old password no longer stands. It never opens a session that
/// the change has already swept past.
#[tokio::test]
async fn sign_in_waits_for_a_password_change_in_progress_and_then_fails() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let person = Person::signup(common::server(), "login-race", false).await;
    let pool = pool().await;

    // A password change that has done its work and not yet committed: the
    // new key is in, the other sessions are gone.
    let mut change = pool.begin().await.unwrap();
    let account: i64 = sqlx::query_scalar(
        "UPDATE accounts SET login_pubkey = $2 WHERE username = $1 RETURNING id",
    )
    .bind(&person.name)
    .bind(public(&new_key()))
    .fetch_one(&mut *change)
    .await
    .unwrap();
    sqlx::query("DELETE FROM sessions WHERE account_id = $1")
        .bind(account)
        .execute(&mut *change)
        .await
        .unwrap();

    let extra = Extra::none();
    let login = person.login(&person.login, &extra, "racing device");
    tokio::pin!(login);
    // The old password still checks out against what has committed. The
    // sign-in must not act on that while the change is open.
    let early = tokio::time::timeout(Duration::from_millis(700), &mut login).await;
    assert!(
        early.is_err(),
        "the sign-in went ahead while the password was changing"
    );

    change.commit().await.unwrap();
    let outcome = login.await;
    assert_eq!(
        outcome.err(),
        Some(refused(401, "login_bad_signature")),
        "the old password opened a session after the change"
    );
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions WHERE account_id = $1")
        .bind(account)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(sessions, 0);
}

/// A device that is signed out while its change to the account waits its turn
/// changes nothing, and signs nobody else out.
#[tokio::test]
async fn change_by_a_device_that_was_signed_out_meanwhile_is_refused() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let pool = pool().await;
    for change in [
        "confirm",
        "password",
        "recovery",
        "sign out all",
        "sign out one",
    ] {
        let laptop = Person::signup(common::server(), "signed-out", false).await;
        let phone = laptop
            .login(&laptop.login, &Extra::none(), "Phone")
            .await
            .unwrap();
        let started = phone
            .signed(
                Method::POST,
                "/mindstream/totp/enroll/",
                "enrollTotp",
                &phone.login,
                &Extra::none(),
            )
            .await
            .value();
        let code = Authenticator::new(started["secret"].as_str().unwrap()).code();
        let sessions: Vec<(i64, String)> = sqlx::query_as(
            "SELECT s.id, s.device_name FROM sessions s JOIN accounts a ON a.id = s.account_id
             WHERE a.username = $1 ORDER BY s.id",
        )
        .bind(&laptop.name)
        .fetch_all(&pool)
        .await
        .unwrap();
        let [(laptop_session, _), (phone_session, _)] = &sessions[..] else {
            panic!("two devices are signed in, not {sessions:?}");
        };

        // The laptop signs the phone out and has not committed yet.
        let mut sign_out = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM accounts WHERE username = $1 FOR NO KEY UPDATE")
            .bind(&laptop.name)
            .execute(&mut *sign_out)
            .await
            .unwrap();
        sqlx::query("DELETE FROM sessions WHERE id = $1")
            .bind(phone_session)
            .execute(&mut *sign_out)
            .await
            .unwrap();

        let late = async {
            match change {
                "confirm" => {
                    let body = serde_json::json!({ "code": code });
                    phone.post("/mindstream/totp/confirm/", &body).await
                }
                "password" => {
                    phone
                        .signed(
                            Method::POST,
                            "/authentication/change_password/",
                            "changePassword",
                            &phone.login,
                            &Extra::password(&new_key()),
                        )
                        .await
                }
                "recovery" => {
                    phone
                        .signed(
                            Method::PUT,
                            "/mindstream/recovery/",
                            "setRecovery",
                            &phone.login,
                            &Extra::none().with_recovery(&new_key()),
                        )
                        .await
                }
                "sign out all" => phone.post("/mindstream/sessions/revoke-others/", &()).await,
                _ => {
                    phone
                        .delete(&format!("/mindstream/sessions/{laptop_session}/"))
                        .await
                }
            }
        };
        let commit = async {
            wait_until_blocked(&pool, "FOR NO KEY UPDATE").await;
            sign_out.commit().await.unwrap();
        };
        let (late, ()) = tokio::join!(late, commit);
        assert_eq!(
            late.outcome(),
            refused(401, "authentication_failed"),
            "{change}"
        );
        assert!(laptop.signed_in().await, "{change}");
        assert!(
            laptop
                .login(&laptop.login, &Extra::none(), "Tablet")
                .await
                .is_ok(),
            "{change}: the password alone still signs in"
        );
    }
}

async fn incoming(device: &Device) -> Vec<String> {
    // Decoded by hand: an invitation carries binary fields, which the
    // helper that returns JSON cannot hold.
    #[derive(Deserialize)]
    struct Invitations {
        data: Vec<Invitation>,
    }
    #[derive(Deserialize)]
    struct Invitation {
        uid: String,
    }
    let response = common::http()
        .get(format!("{}/api/v1/invitation/incoming/", device.url))
        .header("Authorization", format!("Token {}", device.token))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let list: Invitations = rmp_serde::from_slice(&response.bytes().await.unwrap()).unwrap();
    list.data
        .into_iter()
        .map(|invitation| invitation.uid)
        .collect()
}

async fn try_accept(device: &Device, invitation: &str) -> u16 {
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Accept {
        collection_type: serde_bytes::ByteBuf,
        encryption_key: serde_bytes::ByteBuf,
    }
    let body = Accept {
        collection_type: serde_bytes::ByteBuf::from(b"type".to_vec()),
        encryption_key: serde_bytes::ByteBuf::from(b"my key".to_vec()),
    };
    let path = format!("/invitation/incoming/{invitation}/accept/");
    device.call(Method::POST, &path, Some(&body)).await.0
}

/// Two accounts can each belong to what the other owns, and deleting them
/// takes both collections. Each deletion has to take them in the same order,
/// its own among them, or each ends up waiting for what the other holds.
#[tokio::test]
async fn accounts_that_share_with_each_other_can_be_deleted_at_once() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let url = common::server();
    let state = common::admin_state().await;
    let first = Device::signup(url, "first").await;
    let second = Device::signup(url, "second").await;
    let of_first = first.create_collection().await;
    let of_second = second.create_collection().await;
    first.share(&of_first, &second, ADMIN).await;
    second.share(&of_second, &first, ADMIN).await;

    // Hold the first deletion at its account, where it goes on to its own
    // collection, until the second has gone as far as it can.
    let pool = pool().await;
    let mut hold = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM accounts WHERE username = $1 FOR UPDATE")
        .bind(&first.name)
        .execute(&mut *hold)
        .await
        .unwrap();
    let delete = |name: String| {
        let state = state.clone();
        tokio::spawn(async move { admin::delete_account(&state, &name).await })
    };
    let deleting_first = delete(first.name.clone());
    wait_until_blocked(&pool, "DELETE FROM accounts").await;
    let deleting_second = delete(second.name.clone());
    wait_until_blocked(&pool, "FOR UPDATE OF c").await;
    hold.rollback().await.unwrap();

    assert!(deleting_first.await.unwrap().unwrap());
    assert!(deleting_second.await.unwrap().unwrap());
}

/// An invitation carries its sender's authority to let someone in. Once the
/// sender is no longer an admin of the collection, it lets nobody in.
#[tokio::test]
async fn invitation_from_a_removed_admin_grants_nothing() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let url = common::server();
    let owner = Device::signup(url, "owner").await;
    let admin = Device::signup(url, "admin").await;
    let guest = Device::signup(url, "guest").await;
    let collection = owner.create_collection().await;
    owner.share(&collection, &admin, ADMIN).await;
    let invitation = admin.invite(&collection, &guest, ADMIN).await;
    assert_eq!(incoming(&guest).await, vec![invitation.clone()]);

    owner.remove_member(&collection, &admin).await;

    assert!(incoming(&guest).await.is_empty());
    assert_eq!(try_accept(&guest, &invitation).await, 404);
    assert_eq!(guest.try_add_item(&collection).await.0, 404);
}

/// The same when the sender keeps their membership and loses the right to
/// invite, and it stays so if they are made an admin again: the old
/// invitation was withdrawn, not shelved.
#[tokio::test]
async fn invitation_from_a_downgraded_admin_grants_nothing_even_after_promotion() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let url = common::server();
    let owner = Device::signup(url, "owner").await;
    let admin = Device::signup(url, "admin").await;
    let guest = Device::signup(url, "guest").await;
    let collection = owner.create_collection().await;
    owner.share(&collection, &admin, ADMIN).await;
    let invitation = admin.invite(&collection, &guest, READ_WRITE).await;

    owner.set_access(&collection, &admin, READ_WRITE).await;
    assert!(incoming(&guest).await.is_empty());
    assert_eq!(try_accept(&guest, &invitation).await, 404);

    owner.set_access(&collection, &admin, ADMIN).await;
    assert!(incoming(&guest).await.is_empty());
    assert_eq!(try_accept(&guest, &invitation).await, 404);

    // A new invitation from the admin they are again works as ever.
    let again = admin.invite(&collection, &guest, READ_WRITE).await;
    assert_eq!(try_accept(&guest, &again).await, 201);
    assert_eq!(guest.try_add_item(&collection).await.0, 200);
}

/// Take `member` out of `collection` the way the server does, holding the
/// collection's lock in `tx` until the caller commits.
async fn remove_held(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    collection: &str,
    member: &Device,
) {
    let (collection, account): (i64, i64) = sqlx::query_as(
        "SELECT c.id, a.id FROM collections c, accounts a
         WHERE c.uid = $1 AND a.username = $2
         FOR UPDATE OF c",
    )
    .bind(collection)
    .bind(&member.name)
    .fetch_one(&mut **tx)
    .await
    .unwrap();
    sqlx::query("DELETE FROM members WHERE collection_id = $1 AND account_id = $2")
        .bind(collection)
        .bind(account)
        .execute(&mut **tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM invitations WHERE collection_id = $1 AND from_account_id = $2")
        .bind(collection)
        .bind(account)
        .execute(&mut **tx)
        .await
        .unwrap();
}

/// A write that arrives while its writer is being removed waits for the
/// collection, and when its turn comes the writer is no longer a member.
/// What it would have found before the wait does not let it through.
#[tokio::test]
async fn write_that_waited_out_a_removal_is_refused() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let url = common::server();
    let owner = Device::signup(url, "owner").await;
    let member = Device::signup(url, "member").await;
    let collection = owner.create_collection().await;
    owner.share(&collection, &member, READ_WRITE).await;

    let pool = pool().await;
    let mut removal = pool.begin().await.unwrap();
    remove_held(&mut removal, &collection, &member).await;
    let write = member.try_add_item(&collection);
    let remove = async {
        wait_until_blocked(&pool, "FOR UPDATE").await;
        removal.commit().await.unwrap();
    };
    let ((status, _), ()) = tokio::join!(write, remove);
    assert_eq!(status, 404);
}

/// The same for an invitation accepted while its sender is being removed:
/// the removal withdraws it, and the acceptance that waited finds it gone.
#[tokio::test]
async fn invitation_withdrawn_while_its_acceptance_waits_grants_nothing() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let url = common::server();
    let owner = Device::signup(url, "owner").await;
    let admin = Device::signup(url, "admin").await;
    let guest = Device::signup(url, "guest").await;
    let collection = owner.create_collection().await;
    owner.share(&collection, &admin, ADMIN).await;
    let invitation = admin.invite(&collection, &guest, READ_WRITE).await;

    let pool = pool().await;
    let mut removal = pool.begin().await.unwrap();
    remove_held(&mut removal, &collection, &admin).await;
    let accept = try_accept(&guest, &invitation);
    let remove = async {
        wait_until_blocked(&pool, "FOR UPDATE").await;
        removal.commit().await.unwrap();
    };
    let (status, ()) = tokio::join!(accept, remove);
    assert_eq!(status, 404);
    assert_eq!(guest.try_add_item(&collection).await.0, 404);
}

/// A chunk upload takes the collection's write lock like any other write.
/// One that arrives while the collection is being deleted waits the deletion
/// out then finds it gone, instead of landing after the deletion dropped
/// everything in there. It is refused, and nothing is stored or charged for.
#[tokio::test]
async fn chunk_uploaded_during_a_deletion_is_refused() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let owner = Device::signup(common::server(), "owner").await;
    let collection = owner.create_collection().await;

    let pool = pool().await;
    let mut deletion = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM collections WHERE uid = $1 FOR UPDATE")
        .bind(&collection)
        .execute(&mut *deletion)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE revisions r SET deleted = TRUE FROM items i, collections c
         WHERE c.uid = $1 AND i.collection_id = c.id AND i.is_main
           AND r.item_id = i.id AND r.uid = i.revision_uid",
    )
    .bind(&collection)
    .execute(&mut *deletion)
    .await
    .unwrap();
    let upload = async {
        common::http()
            .put(format!(
                "{}/api/v1/collection/{collection}/item/{}/chunk/{}/",
                owner.url,
                common::keyed::new_uid(),
                common::keyed::new_uid()
            ))
            .header("Authorization", format!("Token {}", owner.token))
            .body(vec![7u8; 1024])
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    };
    let delete = async {
        wait_until_blocked(&pool, "FOR UPDATE").await;
        deletion.commit().await.unwrap();
    };
    let (status, ()) = tokio::join!(upload, delete);
    assert_eq!(status, 403);
    let chunks: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chunks k JOIN collections c ON c.id = k.collection_id
         WHERE c.uid = $1",
    )
    .bind(&collection)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(chunks, 0);
}

/// The server learns that a session ended from a notification, and
/// notifications sent while its listening connection is down are lost. When
/// the connection comes back it asks the database about every socket it
/// holds, and closes the ones whose session is gone: in rooms and on the
/// change feed alike.
#[tokio::test]
async fn sockets_of_a_session_that_ended_unheard_close_when_the_listener_returns() {
    let _turn = ONE_AT_A_TIME.lock().await;
    // A server of its own, so that cutting its listener off disturbs no
    // other test, and named so that its connections can be told apart.
    let name = format!("mindstream-races-{}", std::process::id());
    let url = common::start_server(|config| {
        config.database_url = common::database_url_with(&format!("application_name={name}"));
    });
    let device = Device::signup(&url, "missed-revocation").await;
    let collection = device.create_collection().await;
    let item = device.add_item(&collection).await;
    let (mut sender, _) = device.enter(&collection, &item).await;
    let (mut receiver, _) = device.enter(&collection, &item).await;
    assert!(matches!(sender.next().await, Frame::Control(JOINED, _)));
    let mut feed = device.feed().await;

    let pool = pool().await;
    let listener_of = |except: i32| {
        let pool = pool.clone();
        let name = name.clone();
        async move {
            sqlx::query_scalar::<_, i32>(
                "SELECT pid FROM pg_stat_activity
                 WHERE application_name = $1 AND query ILIKE 'LISTEN %' AND pid <> $2
                 LIMIT 1",
            )
            .bind(name)
            .bind(except)
            .fetch_optional(&pool)
            .await
            .unwrap()
        }
    };
    let listener = listener_of(0).await.expect("the server is listening");

    // The session ends and the server does not hear of it.
    sqlx::query(
        "DELETE FROM sessions USING accounts
         WHERE sessions.account_id = accounts.id AND accounts.username = $1",
    )
    .bind(&device.name)
    .execute(&pool)
    .await
    .unwrap();
    // Still relaying: nothing has told the server.
    sender.send(UPDATE, b"before the listener returns").await;
    assert!(matches!(receiver.next().await, Frame::Relayed { .. }));

    sqlx::query("SELECT pg_terminate_backend($1)")
        .bind(listener)
        .execute(&pool)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while listener_of(listener).await.is_none() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the listener came back");

    assert_eq!(receiver.next().await, Frame::Closed(4401));
    assert_eq!(sender.next().await, Frame::Closed(4401));
    assert_eq!(feed.close_code().await, Some(4401));
    assert_eq!(
        device
            .call::<()>(Method::GET, "/mindstream/security/", None)
            .await
            .0,
        401
    );
}

/// Hold a collection's lock and check that `step` waits for it before it
/// takes hold of anything else, by taking `row` from here while it waits.
/// A writer that took the row first and went for the collection after would
/// be in the opposite order to `accept` and `claim`, and the two could
/// deadlock, which reaches the caller as a server error.
async fn waits_for_the_collection_first(
    pool: &sqlx::PgPool,
    collection: &str,
    row: &str,
    uid: &str,
    step: impl std::future::Future<Output = u16>,
) {
    let mut held = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM collections WHERE uid = $1 FOR UPDATE")
        .bind(collection)
        .execute(&mut *held)
        .await
        .unwrap();
    let check = async {
        wait_until_blocked(pool, "SELECT 1 FROM collections WHERE id = $1 FOR UPDATE").await;
        let take = format!("SELECT 1 FROM {row} WHERE uid = $1 FOR UPDATE");
        let take = sqlx::query(&take).bind(uid).execute(&mut *held);
        tokio::time::timeout(Duration::from_secs(5), take)
            .await
            .expect("the row was taken before the collection")
            .unwrap();
        held.commit().await.unwrap();
    };
    let (status, ()) = tokio::join!(step, check);
    assert_eq!(status, 204);
}

#[tokio::test]
async fn withdrawing_an_invitation_takes_the_collection_first() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let owner = Device::signup(common::server(), "lock-owner").await;
    let guest = Device::signup(common::server(), "lock-guest").await;
    let collection = owner.create_collection().await;
    let invitation = owner.invite(&collection, &guest, READ_WRITE).await;
    let pool = pool().await;
    let step = async {
        owner
            .call::<()>(
                Method::DELETE,
                &format!("/invitation/outgoing/{invitation}/"),
                None,
            )
            .await
            .0
    };
    waits_for_the_collection_first(&pool, &collection, "invitations", &invitation, step).await;
}

#[tokio::test]
async fn revoking_a_link_takes_the_collection_first() {
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Create<'a> {
        uid: &'a str,
        version: u8,
        collection: &'a str,
        access_level: i16,
        signed_encryption_key: serde_bytes::ByteBuf,
        claim_pubkey: serde_bytes::ByteBuf,
    }

    let _turn = ONE_AT_A_TIME.lock().await;
    let owner = Device::signup(common::server(), "lock-owner").await;
    let collection = owner.create_collection().await;
    let link = common::keyed::new_uid();
    let body = Create {
        uid: &link,
        version: 1,
        collection: &collection,
        access_level: READ_WRITE,
        signed_encryption_key: serde_bytes::ByteBuf::from(b"sealed".to_vec()),
        claim_pubkey: serde_bytes::ByteBuf::from(public(&new_key())),
    };
    let (status, _) = owner
        .call(Method::POST, "/mindstream/link/", Some(&body))
        .await;
    assert_eq!(status, 201);
    let pool = pool().await;
    let step = async {
        owner
            .call::<()>(Method::DELETE, &format!("/mindstream/link/{link}/"), None)
            .await
            .0
    };
    waits_for_the_collection_first(&pool, &collection, "invite_links", &link, step).await;
}

/// Of two vaults made at once on a plan with room for one more collection,
/// the second waits for the first and is told that the vault exists, not
/// that the plan is full, so the device that made it uses the vault there.
#[tokio::test]
async fn second_vault_made_at_once_on_a_full_plan_finds_the_first() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let device = Device::signup(common::server(), "vault-capped").await;
    let plan = Entitlements {
        plan: "one".into(),
        storage_limit_bytes: None,
        max_spaces: Some(1),
        max_members_per_space: None,
        max_item_bytes: None,
        read_only: false,
    };
    let state = common::admin_state().await;
    assert!(admin::set_entitlements(&state, &device.name, Some(&plan))
        .await
        .unwrap());

    // Hold the first create after it has counted, until the second one is
    // waiting too.
    let pool = pool().await;
    let mut hold = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE members IN EXCLUSIVE MODE")
        .execute(&mut *hold)
        .await
        .unwrap();
    let first = device.create_collection_as(true);
    let second = async {
        wait_until_blocked(&pool, "INSERT INTO members").await;
        let release = async {
            wait_until_blocked(&pool, "INSERT INTO collections").await;
            hold.commit().await.unwrap();
        };
        tokio::join!(device.create_collection_as(true), release).0
    };
    let ((_, first, _), (_, status, body)) = tokio::join!(first, second);
    assert_eq!(first, 201);
    assert_eq!(status, 409, "{body:?}");
    assert_eq!(body["code"].as_str(), Some("vault_exists"), "{body:?}");
}
