//! Sign-in, sync, live rooms and sharing, against the server that hosts the
//! page. Everything here reaches the server, so it is async and runs beside
//! the worker's queue of storage requests rather than in it: notes can be
//! opened and saved while a sync waits on the network. Every step takes the
//! connection for one closure at a time, as the app's sync does.
//!
//! The worker keeps the saved session in IndexedDB, under a key the browser
//! will not hand out, and gives it back with `restore`. Rust holds the
//! restored account for as long as the worker lives.

use std::cell::RefCell;
use std::rc::Rc;

use etebase::utils::{from_base64, randombytes, to_base64};
use etebase::{Account, InviteLink, RecoveryKey, SignupWith, User};
use futures_util::lock::Mutex as AsyncMutex;
use mindstream_storage_core::db::Db;
use mindstream_storage_core::error::{AppError, AppResult};
use mindstream_sync_core::session::{self, Session};
use mindstream_sync_core::sharing::{
    self, CreateShareLinkInput, InviteCollectionInput, RemoveMemberInput, SetMemberAccessInput,
};
use mindstream_sync_core::sync::{
    self, collab_room, room_keys::Seal, RunError, SyncCompletedEvent, SyncIncompatibleEvent,
    SyncUnreachableEvent, TreeWatch,
};
use mindstream_sync_core::{device, server};
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsValue;

use crate::command_error;

const REASON_NOT_SIGNED_IN: &str = "not_signed_in";
const REASON_NOT_A_LINK: &str = "link_invalid";
const REASON_OTHER_SERVER: &str = "link_other_server";
/// What was typed is not a recovery key: too short, or a typing mistake.
const REASON_NOT_A_RECOVERY_KEY: &str = "recovery_key_malformed";

#[derive(Default)]
pub(crate) struct Remote {
    signed: RefCell<Option<Rc<Signed>>>,
    /// Syncs take turns, as the app's scheduler lock makes them. Signing in
    /// or out, and a share change that moves a folder between spaces, wait
    /// for the sync that runs.
    turn: AsyncMutex<()>,
    tree: TreeWatch,
}

struct Signed {
    username: String,
    server_url: String,
    account: Account,
    seal: Option<Seal>,
}

impl Signed {
    fn session<'a>(&'a self, db: &'a Db) -> Session<'a> {
        Session {
            db,
            account: &self.account,
            server_url: &self.server_url,
            username: &self.username,
        }
    }

    fn info(&self) -> SessionInfo {
        SessionInfo {
            username: self.username.clone(),
            server_url: self.server_url.clone(),
        }
    }
}

#[derive(Serialize)]
struct SessionInfo {
    username: String,
    server_url: String,
}

/// What the worker keeps to restore the session: the account, encrypted
/// under `secret`. The worker encrypts the secret in turn, and never hands
/// either to the page.
#[derive(Serialize)]
struct Saved {
    blob: String,
    secret: String,
}

#[derive(Serialize)]
struct Opened {
    session: SessionInfo,
    saved: Saved,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_key: Option<String>,
}

/// How a sync ended, for the page to tell the user and its listeners.
#[derive(Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
enum SyncOutcome {
    Completed {
        event: SyncCompletedEvent,
    },
    Unreachable {
        event: SyncUnreachableEvent,
    },
    Incompatible {
        event: SyncIncompatibleEvent,
        message: String,
    },
    /// The server ended this device's session. The device is signed out.
    SessionEnded {
        session: SessionInfo,
        message: String,
    },
}

#[derive(Deserialize)]
#[serde(
    tag = "command",
    content = "args",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum RemoteRequest {
    ServerInfo {
        server_url: String,
    },
    Login {
        server_url: String,
        username: String,
        password: String,
        code: Option<String>,
    },
    Signup {
        server_url: String,
        username: String,
        email: String,
        password: String,
        signup_code: Option<String>,
        invite_link: Option<String>,
    },
    Recover {
        server_url: String,
        username: String,
        recovery_key: String,
        new_password: String,
        code: Option<String>,
    },
    Restore {
        username: String,
        server_url: String,
        blob: String,
        secret: String,
    },
    Session,
    Logout,
    Sync,
    NoteRoomInfo {
        id: String,
    },
    NoteRoomTicket {
        collection: String,
        item: String,
    },
    ListIncomingShares,
    AcceptShare {
        invitation_id: String,
        trust_changed_key: Option<bool>,
    },
    DeclineShare {
        invitation_id: String,
    },
    LeaveSharedCollection {
        collection_id: String,
        unsaved: Vec<String>,
        discard: Vec<String>,
    },
    TakeLostFolders,
    StopSharingSynced {
        collection_id: String,
    },
    ListCollectionMembers {
        collection_id: String,
    },
    SetCollectionMemberAccess {
        input: SetMemberAccessInput,
    },
    RemoveCollectionMember {
        input: RemoveMemberInput,
    },
    GetCollectionShareState {
        collection_id: String,
    },
    InviteCollection {
        input: InviteCollectionInput,
    },
    CreateShareLink {
        input: CreateShareLinkInput,
    },
    ListShareLinks {
        collection_id: String,
    },
    RevokeShareLink {
        uid: String,
    },
    OpenShareLink {
        link: String,
    },
    ClaimShareLink {
        link: String,
    },
    UserKeyInfo {
        username: String,
    },
    OwnKeyFingerprint,
}

impl Remote {
    fn signed(&self) -> Option<Rc<Signed>> {
        self.signed.borrow().clone()
    }

    fn require(&self) -> AppResult<Rc<Signed>> {
        self.signed().ok_or(AppError::Refused {
            reason: REASON_NOT_SIGNED_IN,
            message: "not signed in".into(),
        })
    }

    /// Hold `account` as the session and say how to restore it.
    fn open(&self, username: String, server_url: String, account: Account) -> AppResult<Opened> {
        let secret = randombytes(32);
        let blob = account
            .save(Some(&secret))
            .map_err(|e| AppError::InvalidArg(format!("save session: {e}")))?;
        let secret_text =
            to_base64(&secret).map_err(|e| AppError::InvalidArg(format!("encode key: {e}")))?;
        self.hold(username, server_url, account, &secret);
        let signed = self.require()?;
        Ok(Opened {
            session: signed.info(),
            saved: Saved {
                blob,
                secret: secret_text,
            },
            recovery_key: None,
        })
    }

    fn hold(&self, username: String, server_url: String, account: Account, secret: &[u8]) {
        let seal = Seal::from_session_secret(secret).ok();
        *self.signed.borrow_mut() = Some(Rc::new(Signed {
            username,
            server_url,
            account,
            seal,
        }));
    }

    /// Forget the session here, as when the vault closes. The stored copy is
    /// the worker's to keep or drop.
    pub(crate) fn sign_out_locally(&self) {
        self.signed.borrow_mut().take();
    }

    /// What a sign-out leaves: the room keys sealed for this session can no
    /// longer be opened, and the cursors start over.
    fn end_session(&self, db: &Db) {
        self.sign_out_locally();
        if let Err(err) = session::reset_sync_cursors(db) {
            log::warn!("[auth] reset the sync cursors: {err}");
        }
    }
}

/// The server's info, once it is known to speak this app's protocol.
async fn check_server(server_url: &str) -> AppResult<server::ServerInfo> {
    server::fetch_server_info(&reqwest::Client::new(), server_url).await
}

/// A code as the field was left: nothing when it is empty.
fn typed(code: &Option<String>) -> Option<&str> {
    code.as_deref()
        .map(str::trim)
        .filter(|code| !code.is_empty())
}

fn json<T: Serialize>(value: &T) -> AppResult<JsValue> {
    let text = serde_json::to_string(value).map_err(|e| AppError::InvalidArg(e.to_string()))?;
    js_sys::JSON::parse(&text)
        .map_err(|_| AppError::InvalidArg("could not encode the response".into()))
}

pub(crate) async fn handle(
    db: Rc<Db>,
    remote: Rc<Remote>,
    request: RemoteRequest,
    on_pulled: js_sys::Function,
) -> Result<JsValue, JsValue> {
    run(&db, &remote, request, &on_pulled)
        .await
        .map_err(command_error)
}

async fn run(
    db: &Db,
    remote: &Remote,
    request: RemoteRequest,
    on_pulled: &js_sys::Function,
) -> AppResult<JsValue> {
    use RemoteRequest as R;
    let client_name = device::name();
    // A sync that ends the session must not end one opened while it ran.
    let _turn = match request {
        R::Login { .. } | R::Signup { .. } | R::Recover { .. } | R::Logout | R::Sync => {
            Some(remote.turn.lock().await)
        }
        _ => None,
    };
    match request {
        R::ServerInfo { server_url } => json(&check_server(&server_url).await?),
        R::Login {
            server_url,
            username,
            password,
            code,
        } => {
            check_server(&server_url).await?;
            let client = server::client_for(&server_url, &client_name)?;
            let account = Account::login_with_code(client, &username, &password, typed(&code))
                .await
                .map_err(|e| mindstream_sync_core::error::from_server("sign in", e))?;
            json(&remote.open(username, server_url, account)?)
        }
        R::Signup {
            server_url,
            username,
            email,
            password,
            signup_code,
            invite_link,
        } => {
            let link = typed(&invite_link)
                .map(|text| {
                    InviteLink::parse(text).map_err(|_| AppError::Refused {
                        reason: REASON_NOT_A_LINK,
                        message: "that is not an invite link".into(),
                    })
                })
                .transpose()?;
            // The page talks to its own server alone.
            if let Some(link) = &link {
                if !sharing::same_server(link.server_url().as_str(), &server_url) {
                    return Err(AppError::Refused {
                        reason: REASON_OTHER_SERVER,
                        message: format!("this link is for {}", link.server_url()),
                    });
                }
            }
            check_server(&server_url).await?;
            let client = server::client_for(&server_url, &client_name)?;
            let username = username.trim().to_string();
            let user = User::new(&username, email.trim());
            let mut with = SignupWith::new();
            if let Some(code) = typed(&signup_code) {
                with = with.signup_code(code);
            }
            if let Some(link) = &link {
                with = with.invite_link(link);
            }
            let (account, recovery_key) = Account::signup_with(client, &user, &password, &with)
                .await
                .map_err(|e| mindstream_sync_core::error::from_server("sign up", e))?;
            // Joining is its own step, and a failure there must not undo a
            // signup that worked: the link can be pasted again.
            if let Some(link) = &link {
                if let Err(e) = account.claim_invite_link(link).await {
                    log::warn!("[account] signed up by an invite link but could not join: {e}");
                }
            }
            let mut opened = remote.open(username, server_url, account)?;
            opened.recovery_key = Some(recovery_key.to_string());
            json(&opened)
        }
        R::Recover {
            server_url,
            username,
            recovery_key,
            new_password,
            code,
        } => {
            // Checked here, so a typing mistake costs no attempt at the server.
            let key = RecoveryKey::parse(&recovery_key).map_err(|_| AppError::Refused {
                reason: REASON_NOT_A_RECOVERY_KEY,
                message: "that is not a recovery key; check it for typing mistakes".into(),
            })?;
            check_server(&server_url).await?;
            let client = server::client_for(&server_url, &client_name)?;
            let username = username.trim().to_string();
            let recovery = Account::recover(client, &username, &key, typed(&code))
                .await
                .map_err(|e| mindstream_sync_core::error::from_server("recover", e))?;
            let (account, new_key) = recovery
                .complete(&new_password)
                .await
                .map_err(|e| mindstream_sync_core::error::from_server("recover", e))?;
            let mut opened = remote.open(username, server_url, account)?;
            opened.recovery_key = Some(new_key.to_string());
            json(&opened)
        }
        R::Restore {
            username,
            server_url,
            blob,
            secret,
        } => {
            let secret = from_base64(&secret)
                .map_err(|e| AppError::InvalidArg(format!("decode key: {e}")))?;
            let client = server::client_for(&server_url, &client_name)?;
            let account = Account::restore(client, &blob, Some(&secret))
                .map_err(|e| AppError::InvalidArg(format!("restore session: {e}")))?;
            remote.hold(username, server_url, account, &secret);
            json(&remote.require()?.info())
        }
        R::Session => json(&remote.signed().map(|signed| signed.info())),
        R::Logout => {
            let signed = remote.signed();
            remote.end_session(db);
            if let Some(signed) = signed {
                // Best effort: offline, or the session gone already, the
                // user still means to sign out here.
                if let Err(e) = signed.account.logout().await {
                    log::warn!("[auth] remote logout failed: {e}");
                }
            }
            Ok(JsValue::NULL)
        }
        R::Sync => json(&sync_once(db, remote, on_pulled).await?),
        R::TakeLostFolders => json(&db.with_conn(sharing::take_lost_folders)?),
        R::NoteRoomInfo { id } => {
            let (Some(signed), Some((collection, item))) =
                (remote.signed(), collab_room::room_of(db, &id)?)
            else {
                return Ok(JsValue::NULL);
            };
            let info = collab_room::room_info(
                db,
                &signed.account,
                signed.seal.as_ref(),
                &id,
                collection,
                item,
            )
            .await
            .map_err(AppError::InvalidArg)?;
            json(&info)
        }
        R::NoteRoomTicket { collection, item } => {
            if !collab_room::valid_room_uid(&collection) || !collab_room::valid_room_uid(&item) {
                return Err(AppError::InvalidArg("malformed room".into()));
            }
            let Some(signed) = remote.signed() else {
                return Ok(JsValue::NULL);
            };
            json(
                &collab_room::room_ticket(&signed.account, &collection, &item)
                    .await
                    .map_err(AppError::InvalidArg)?,
            )
        }
        R::GetCollectionShareState { collection_id } => {
            json(&db.with_conn(|conn| sharing::get_collection_share_state(conn, &collection_id))?)
        }
        R::OpenShareLink { link } => {
            let signed = remote.signed();
            let session = signed.as_ref().map(|signed| signed.session(db));
            json(&sharing::open_share_link(db, session.as_ref(), &client_name, &link).await?)
        }
        R::ClaimShareLink { link } => {
            let signed = remote.signed();
            if let Some(signed) = &signed {
                check_server(&signed.server_url).await?;
            }
            let session = signed.as_ref().map(|signed| signed.session(db));
            sharing::claim_share_link(session.as_ref(), &client_name, &link).await?;
            Ok(JsValue::NULL)
        }
        request => {
            let signed = remote.require()?;
            check_server(&signed.server_url).await?;
            let session = signed.session(db);
            share(remote, &session, request).await
        }
    }
}

/// A share action, for the signed-in session on a server known to speak
/// this app's protocol.
async fn share(
    remote: &Remote,
    session: &Session<'_>,
    request: RemoteRequest,
) -> AppResult<JsValue> {
    use RemoteRequest as R;
    match request {
        R::ListIncomingShares => json(&sharing::list_incoming_shares(session).await?),
        R::AcceptShare {
            invitation_id,
            trust_changed_key,
        } => {
            sharing::accept_share(session, &invitation_id, trust_changed_key.unwrap_or(false))
                .await?;
            Ok(JsValue::NULL)
        }
        R::DeclineShare { invitation_id } => {
            sharing::decline_share(session, &invitation_id).await?;
            Ok(JsValue::NULL)
        }
        R::LeaveSharedCollection {
            collection_id,
            unsaved,
            discard,
        } => {
            let _turn = remote.turn.lock().await;
            json(
                &sharing::leave_shared_collection(session, &collection_id, &unsaved, &discard)
                    .await?,
            )
        }
        R::StopSharingSynced { collection_id } => {
            let _turn = remote.turn.lock().await;
            sharing::stop_sharing_synced(session, &collection_id).await?;
            Ok(JsValue::NULL)
        }
        R::ListCollectionMembers { collection_id } => {
            json(&sharing::list_collection_members(session, &collection_id).await?)
        }
        R::SetCollectionMemberAccess { input } => {
            sharing::set_collection_member_access(session, input).await?;
            Ok(JsValue::NULL)
        }
        R::RemoveCollectionMember { input } => {
            sharing::remove_collection_member(session, input).await?;
            Ok(JsValue::NULL)
        }
        R::InviteCollection { input } => {
            let _turn = remote.turn.lock().await;
            json(&sharing::invite_collection(session, input).await?)
        }
        R::CreateShareLink { input } => {
            let _turn = remote.turn.lock().await;
            json(&sharing::create_share_link(session, input).await?)
        }
        R::ListShareLinks { collection_id } => {
            json(&sharing::list_share_links(session, &collection_id).await?)
        }
        R::RevokeShareLink { uid } => {
            sharing::revoke_share_link(session.account, &uid).await?;
            Ok(JsValue::NULL)
        }
        R::UserKeyInfo { username } => json(&sharing::user_key_info(session, &username).await?),
        R::OwnKeyFingerprint => json(&sharing::own_key_fingerprint(session.account)?),
        _ => Err(AppError::InvalidArg("not a share request".into())),
    }
}

/// One sync, and what the page should hear of how it ended.
async fn sync_once(
    db: &Db,
    remote: &Remote,
    on_pulled: &js_sys::Function,
) -> AppResult<SyncOutcome> {
    let signed = remote.require()?;
    db.with_conn(|c| sync::sign_in(c, &signed.server_url, &signed.username))?;
    let result = match check_server(&signed.server_url).await {
        Ok(_) => {
            sync::run(
                db,
                &signed.account,
                Some(&signed.username),
                signed.seal.as_ref(),
                &|settled| {
                    let _ = on_pulled.call1(&JsValue::NULL, &settled.into());
                },
            )
            .await
        }
        Err(err) => Err(RunError::from_server_check(err)),
    };
    match result {
        Ok(mut delta) => {
            delta.settle(db, signed.seal.as_ref(), &remote.tree)?;
            Ok(SyncOutcome::Completed {
                event: delta.completed_event(),
            })
        }
        Err(RunError::Unreachable(detail)) => Ok(SyncOutcome::Unreachable {
            event: SyncUnreachableEvent {
                server_url: signed.server_url.clone(),
                detail,
            },
        }),
        Err(RunError::Failed(err @ AppError::Refused { reason, .. }))
            if matches!(
                reason,
                server::REASON_SERVER_TOO_OLD | server::REASON_SERVER_TOO_NEW
            ) =>
        {
            Ok(SyncOutcome::Incompatible {
                event: SyncIncompatibleEvent {
                    server_url: signed.server_url.clone(),
                    reason,
                },
                message: err.to_string(),
            })
        }
        Err(RunError::Failed(err)) if sync::is_auth_error(&err) => {
            log::warn!("[sync] the server rejected this device's session: {err}");
            remote.end_session(db);
            Ok(SyncOutcome::SessionEnded {
                session: signed.info(),
                message: sync::describe_run_error(err),
            })
        }
        Err(RunError::Failed(err)) => Err(err),
    }
}
