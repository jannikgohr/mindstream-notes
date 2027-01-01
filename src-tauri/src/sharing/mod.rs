//! The sharing commands over [`mindstream_sync_core::sharing`]. Each one
//! restores the session, checks the server's protocol, and runs on the
//! blocking pool, because the client library blocks.

use etebase::Account;
use mindstream_sync_core::session::Session;
pub use mindstream_sync_core::sharing::*;
use tauri::{AppHandle, Manager};

use crate::db::Db;
use crate::error::{AppError, AppResult, CommandError, CommandResult};

/// The account, after its server was found to speak this app's protocol.
fn restore_required(app: &AppHandle) -> AppResult<Account> {
    let account = crate::auth::try_restore(app)
        .map_err(|e| AppError::InvalidArg(format!("restore session: {e}")))?
        .ok_or_else(|| AppError::InvalidArg("not signed in".into()))?;
    mindstream_host::session::check_server(&account)?;
    Ok(account)
}

/// Run `task` for the signed-in session on the blocking pool.
async fn with_session<T: Send + 'static>(
    app: AppHandle,
    label: &'static str,
    task: impl FnOnce(&Session) -> mindstream_sync_core::error::AppResult<T> + Send + 'static,
) -> CommandResult<T> {
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    tauri::async_runtime::spawn_blocking(move || -> CommandResult<T> {
        let _job = job;
        let account = restore_required(&app)?;
        let info = crate::auth::read_session_info(&app)?
            .ok_or_else(|| AppError::InvalidArg("not signed in".into()))?;
        let db = app.state::<Db>();
        let session = Session {
            db: &db,
            account: &account,
            server_url: &info.server_url,
            username: &info.username,
        };
        Ok(task(&session)?)
    })
    .await
    .map_err(|e| CommandError::task(format!("{label} task: {e}")))?
}

/// [`with_session`] for a change no sync may run beside, because it moves
/// a folder between spaces.
async fn with_session_held<T: Send + 'static>(
    app: AppHandle,
    label: &'static str,
    task: impl FnOnce(&Session) -> mindstream_sync_core::error::AppResult<T> + Send + 'static,
) -> CommandResult<T> {
    let held = app.clone();
    let scheduler = held.state::<crate::sync::scheduler::SyncScheduler>();
    let _guard = scheduler.acquire_in_flight().await;
    with_session(app, label, task).await
}

/// The invitations to shared folders that wait for an answer.
#[tauri::command]
pub async fn list_incoming_shares(app: AppHandle) -> CommandResult<Vec<IncomingShare>> {
    with_session(app, "list incoming shares", |session| {
        mindstream_sync_core::sharing::list_incoming_shares(session)
    })
    .await
}

/// Accept an invitation to a shared folder, see
/// [`mindstream_sync_core::sharing::accept_share`].
#[tauri::command]
pub async fn accept_share(
    app: AppHandle,
    invitation_id: String,
    trust_changed_key: Option<bool>,
) -> CommandResult<()> {
    with_session(app, "accept share", move |session| {
        mindstream_sync_core::sharing::accept_share(
            session,
            &invitation_id,
            trust_changed_key.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
pub async fn decline_share(app: AppHandle, invitation_id: String) -> CommandResult<()> {
    with_session(app, "decline share", move |session| {
        mindstream_sync_core::sharing::decline_share(session, &invitation_id)
    })
    .await
}

/// Leave a folder shared with the current user, see
/// [`mindstream_sync_core::sharing::leave_shared_collection`].
#[tauri::command]
pub async fn leave_shared_collection(
    app: AppHandle,
    collection_id: String,
    unsaved: Vec<String>,
    discard: Vec<String>,
) -> CommandResult<Vec<String>> {
    with_session_held(app, "leave shared collection", move |session| {
        mindstream_sync_core::sharing::leave_shared_collection(
            session,
            &collection_id,
            &unsaved,
            &discard,
        )
    })
    .await
}

/// Stop sharing a folder the current user owns, see
/// [`mindstream_sync_core::sharing::stop_sharing_synced`].
#[tauri::command]
pub async fn stop_sharing_collection(app: AppHandle, collection_id: String) -> CommandResult<()> {
    crate::sync::sync_now(app.clone())
        .await
        .map_err(|e| format!("Sync before you stop sharing: {e}"))?;
    with_session_held(app.clone(), "stop sharing collection", move |session| {
        stop_sharing_synced(session, &collection_id)
    })
    .await?;
    if let Err(e) = crate::sync::sync_now(app).await {
        log::warn!("[sharing] sync after stop sharing: {e:?}");
    }
    Ok(())
}

#[tauri::command]
pub async fn list_collection_members(
    app: AppHandle,
    collection_id: String,
) -> CommandResult<Vec<CollectionMember>> {
    with_session(app, "list collection members", move |session| {
        mindstream_sync_core::sharing::list_collection_members(session, &collection_id)
    })
    .await
}

#[tauri::command]
pub async fn set_collection_member_access(
    app: AppHandle,
    input: SetMemberAccessInput,
) -> CommandResult<()> {
    with_session(app, "set collection member access", move |session| {
        mindstream_sync_core::sharing::set_collection_member_access(session, input)
    })
    .await
}

#[tauri::command]
pub async fn remove_collection_member(
    app: AppHandle,
    input: RemoveMemberInput,
) -> CommandResult<()> {
    with_session(app, "remove collection member", move |session| {
        mindstream_sync_core::sharing::remove_collection_member(session, input)
    })
    .await
}

#[tauri::command]
pub fn get_collection_share_state(
    db: tauri::State<'_, Db>,
    collection_id: String,
) -> CommandResult<CollectionShareState> {
    db.read(|conn| {
        Ok(mindstream_sync_core::sharing::get_collection_share_state(
            conn,
            &collection_id,
        )?)
    })
    .map_err(Into::into)
}

#[tauri::command]
pub async fn invite_collection(
    app: AppHandle,
    input: InviteCollectionInput,
) -> CommandResult<CollectionShareState> {
    with_session_held(app, "invite collection", move |session| {
        mindstream_sync_core::sharing::invite_collection(session, input)
    })
    .await
}

#[tauri::command]
pub async fn create_share_link(
    app: AppHandle,
    input: CreateShareLinkInput,
) -> CommandResult<CreatedShareLink> {
    with_session_held(app, "create share link", move |session| {
        mindstream_sync_core::sharing::create_share_link(session, input)
    })
    .await
}

#[tauri::command]
pub async fn list_share_links(
    app: AppHandle,
    collection_id: String,
) -> CommandResult<Vec<ShareLink>> {
    with_session(app, "list share links", move |session| {
        mindstream_sync_core::sharing::list_share_links(session, &collection_id)
    })
    .await
}

#[tauri::command]
pub async fn revoke_share_link(app: AppHandle, uid: String) -> CommandResult<()> {
    with_session(app, "revoke share link", move |session| {
        mindstream_sync_core::sharing::revoke_share_link(session.account, &uid)
    })
    .await
}

/// The session as far as `link` needs it: none when signed out or signed in
/// to another server. Unlike [`with_session`] this does not ask the server
/// first.
fn link_session(
    app: &AppHandle,
    link: &str,
) -> AppResult<Option<(Account, crate::auth::SessionInfo)>> {
    let Some(info) = crate::auth::read_session_info(app)? else {
        return Ok(None);
    };
    if check_link_server(Some(&info.server_url), link).is_err() {
        return Ok(None);
    }
    let account = crate::auth::try_restore(app)
        .map_err(|e| AppError::InvalidArg(format!("restore session: {e}")))?;
    Ok(account.map(|account| (account, info)))
}

/// Look at what a pasted link leads to. Joins nothing and needs no account.
#[tauri::command]
pub async fn open_share_link(app: AppHandle, link: String) -> CommandResult<ShareLinkPreview> {
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    tauri::async_runtime::spawn_blocking(move || -> CommandResult<ShareLinkPreview> {
        let _job = job;
        let signed_in = link_session(&app, &link)?;
        let db = app.state::<Db>();
        let session = signed_in.as_ref().map(|(account, info)| Session {
            db: &db,
            account,
            server_url: &info.server_url,
            username: &info.username,
        });
        Ok(mindstream_sync_core::sharing::open_share_link(
            &db,
            session.as_ref(),
            &mindstream_sync_core::device::name(),
            &link,
        )?)
    })
    .await
    .map_err(|e| CommandError::task(format!("open share link task: {e}")))?
}

/// Join the shared folder a link leads to.
#[tauri::command]
pub async fn claim_share_link(app: AppHandle, link: String) -> CommandResult<()> {
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    tauri::async_runtime::spawn_blocking(move || -> CommandResult<()> {
        let _job = job;
        let info = crate::auth::read_session_info(&app)?;
        check_link_server(info.as_ref().map(|info| info.server_url.as_str()), &link)?;
        let signed_in = link_session(&app, &link)?;
        if let Some((account, _)) = &signed_in {
            mindstream_host::session::check_server(account)?;
        }
        let db = app.state::<Db>();
        let session = signed_in.as_ref().map(|(account, info)| Session {
            db: &db,
            account,
            server_url: &info.server_url,
            username: &info.username,
        });
        Ok(mindstream_sync_core::sharing::claim_share_link(
            session.as_ref(),
            &mindstream_sync_core::device::name(),
            &link,
        )?)
    })
    .await
    .map_err(|e| CommandError::task(format!("claim share link task: {e}")))?
}

/// The key the server gives for a user now, held against the one this
/// device remembers.
#[tauri::command]
pub async fn user_key_info(app: AppHandle, username: String) -> CommandResult<UserKey> {
    with_session(app, "user key info", move |session| {
        mindstream_sync_core::sharing::user_key_info(session, &username)
    })
    .await
}

/// This account's own key as digits.
#[tauri::command]
pub async fn own_key_fingerprint(app: AppHandle) -> CommandResult<String> {
    with_session(app, "own key fingerprint", |session| {
        mindstream_sync_core::sharing::own_key_fingerprint(session.account)
    })
    .await
}

#[cfg(feature = "e2e-data-dir")]
#[tauri::command]
pub async fn e2e_create_standalone_collection_invite(
    app: AppHandle,
    input: E2eStandaloneInviteInput,
) -> CommandResult<E2eStandaloneInviteResult> {
    with_session(app, "create standalone invite", move |session| {
        mindstream_sync_core::sharing::e2e_create_standalone_collection_invite(
            session.account,
            input,
        )
    })
    .await
}

#[cfg(feature = "e2e-data-dir")]
#[tauri::command]
pub async fn e2e_remember_other_key(app: AppHandle, username: String) -> CommandResult<()> {
    with_session(app, "remember other key", move |session| {
        mindstream_sync_core::sharing::e2e_remember_other_key(
            session.db,
            session.server_url,
            &username,
        )
    })
    .await
}
