//! When a vault syncs and what it tells the device's owner of it: the
//! schedule, the change feed and one sync from start to end, around the
//! engine in [`mindstream_sync_core::sync`].

pub mod feed;
pub mod scheduler;

#[cfg(test)]
mod close_tests;
#[cfg(test)]
mod feed_tests;
#[cfg(test)]
mod protocol_check_tests;

use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::OnceLock;

use etebase::{Account, Stop};
use mindstream_sync_core::server;
pub use mindstream_sync_core::sync::*;

use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::session::{self, SessionInfo, SessionStore, SignIn};
use crate::ui_settings;
use crate::vault_jobs::{Job, Jobs};

use scheduler::SyncScheduler;

/// Syncing needs an account.
pub const REASON_NOT_SIGNED_IN: &str = "not_signed_in";

/// What a sync has to say. The app shows it in its windows.
pub enum News<'a> {
    /// A sync started, or ended one way or the other. The end comes after
    /// the news of how it went.
    Running(bool),
    /// See [`run`].
    Pulled {
        settled: bool,
    },
    Completed(&'a SyncCompletedEvent),
    /// A sync nobody was waiting for failed, and nothing else said so.
    Failed(AppError),
    /// The sync server did not answer.
    Unreachable(SyncUnreachableEvent),
    /// The sync server speaks another protocol level. Nothing was sent to
    /// it, and every sync asks again until one side is updated.
    Incompatible(SyncIncompatibleEvent),
    /// The server ended the session, and the device is signed out.
    SessionEnded(&'a SessionInfo),
    /// The invitations waiting for the account may have changed.
    Invitations,
    /// A sync wrote to the vault's settings.
    Settings,
    /// The local API changed the tree, and the content of these notes.
    Edited(&'a [String]),
}

/// Where an open vault keeps its files.
pub struct Directories {
    /// What all vaults of the device share.
    pub root: PathBuf,
    pub vault: PathBuf,
    pub vault_id: String,
}

/// The open vault a sync is for, and who hears of it.
pub trait Vault: Clone + Send + Sync + 'static {
    fn db(&self) -> &Db;
    fn jobs(&self) -> &Jobs;
    fn scheduler(&self) -> &SyncScheduler;
    fn session(&self) -> AppResult<SessionStore>;
    fn tell(&self, news: News<'_>);
    fn directories(&self) -> AppResult<Directories>;
    /// An import holds the database's write lock until it ends.
    fn is_importing(&self) -> bool {
        false
    }
    /// The app shows the vault, and its windows do the signing in and out.
    fn has_windows(&self) -> bool {
        false
    }

    /// The server ended the session `ended`, see [`SessionStore::end`].
    fn session_ended(&self, ended: &SignIn) {
        let Ok(store) = self.session() else {
            return;
        };
        let Some(info) = store.end(ended, Some(self.db())) else {
            return;
        };
        // For the user, who may not have a window open to be told.
        let kept = self.directories().and_then(|at| {
            ui_settings::remember_ended_session(&at.root, &at.vault, &info.server_url)
        });
        if let Err(err) = kept {
            log::warn!("[auth] could not keep that the session ended: {err}");
        }
        self.tell(News::SessionEnded(&info));
    }
}

pub fn catch_blocking_panic<T>(
    label: &str,
    task: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    match catch_unwind(AssertUnwindSafe(task)) {
        Ok(result) => result,
        Err(payload) => {
            let message = panic_payload_to_string(payload);
            log::error!("[{label}] blocking task panicked: {message}");
            Err(format!("{label} task panicked: {message}"))
        }
    }
}

fn panic_payload_to_string(payload: Box<dyn Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic payload".to_string()
    }
}

static TREE: TreeWatch = TreeWatch::new();

/// [`run`], and what follows when it could not finish for a reason that is
/// not an error to report.
///
/// `Ok(None)` is a server that could not be reached. The UI has been told,
/// see [`announce_unreachable`], and the caller remembers it so that the
/// next attempt starts with the quick probe.
///
/// A session the server has ended does not come back, and asking again on
/// a timer only repeats the refusal. So the device signs itself out, see
/// [`auth::end_session_locally`], and the UI asks the user to sign in.
/// Shared by the manual `sync_now` command and the scheduler tick so both
/// treat an ended session identically.
///
/// A sync that `stop` ended is not a server that went away: the UI hears
/// nothing, and what it knew of the server stays.
///
/// Blocking — the caller is already inside `spawn_blocking`.
fn run_session(
    vault: &impl Vault,
    account: &Account,
    started: &SignIn,
    stop: &Stop,
) -> AppResult<Option<SyncDelta>> {
    let db = vault.db();
    let info = &started.info;
    db.with_conn(|c| sign_in(c, &info.server_url, &info.username))?;
    let seal = started.room_key_seal();
    let result = check_and_run(db, account, info, seal.as_ref(), &|settled| {
        vault.tell(News::Pulled { settled });
        if !settled {
            note_lost_folders(vault);
        }
    });
    // Whatever came of the sync after it lost them.
    note_lost_folders(vault);
    if stop.is_stopped() && result.is_err() {
        return Ok(None);
    }
    vault.scheduler().set_all_sent(
        matches!(&result, Ok(delta) if delta.limits.is_empty() && delta.formats.is_empty()),
    );
    match result {
        Ok(mut delta) => {
            delta.settle(db, seal.as_ref(), &TREE)?;
            Ok(Some(delta))
        }
        Err(RunError::Unreachable(detail)) => {
            announce_unreachable(vault, info.server_url.clone(), detail);
            Ok(None)
        }
        Err(RunError::Failed(err @ AppError::Refused { reason, .. })) => {
            if matches!(
                reason,
                server::REASON_SERVER_TOO_OLD | server::REASON_SERVER_TOO_NEW
            ) {
                announce_incompatible(vault, info.server_url.clone(), reason);
            }
            Err(err)
        }
        Err(RunError::Failed(err)) if is_auth_error(&err) => {
            log::warn!("[sync] the server rejected this device's session: {err}");
            vault.session_ended(started);
            Err(AppError::Refused {
                reason: etebase::refusal::SESSION_ENDED,
                message: describe_run_error(err),
            })
        }
        Err(RunError::Failed(err)) => Err(err),
    }
}

/// Keep the shared folders this sync lost for the UI to tell of.
fn note_lost_folders(vault: &impl Vault) {
    let kept = vault
        .db()
        .with_conn(mindstream_sync_core::sharing::take_lost_folders)
        .and_then(|lost| {
            if lost.is_empty() {
                return Ok(());
            }
            let at = vault.directories()?;
            ui_settings::remember_lost_folders(&at.root, &at.vault, lost)?;
            vault.tell(News::Settings);
            Ok(())
        });
    if let Err(err) = kept {
        log::error!("[sync] could not note the lost shared folders: {err}");
    }
}

/// [`run`], once the server has been found to speak this app's protocol.
/// One on another level is sent nothing.
fn check_and_run(
    db: &Db,
    account: &Account,
    info: &SessionInfo,
    seal: Option<&room_keys::Seal>,
    pulled: &dyn Fn(bool),
) -> Result<SyncDelta, RunError> {
    session::check_server(account).map_err(RunError::from_server_check)?;
    run(db, account, Some(&info.username), seal, pulled)
}

/// Tells that a sync runs, from its start until this is dropped. That
/// comes after the news of how the sync went. One that a close stopped
/// and that runs again is still the same sync: an end with no such news before
/// it reads as a failure.
struct Running<V: Vault>(OnceLock<V>);

impl<V: Vault> Default for Running<V> {
    fn default() -> Self {
        Self(OnceLock::new())
    }
}

impl<V: Vault> Running<V> {
    fn start(&self, vault: &V) {
        self.0.get_or_init(|| {
            vault.tell(News::Running(true));
            vault.clone()
        });
    }
}

impl<V: Vault> Drop for Running<V> {
    fn drop(&mut self) {
        if let Some(vault) = self.0.get() {
            vault.tell(News::Running(false));
        }
    }
}

fn announce_unreachable(vault: &impl Vault, server_url: String, detail: String) {
    log::warn!("[sync] server unreachable, skipping sync: {server_url} ({detail})");
    vault.tell(News::Unreachable(SyncUnreachableEvent {
        server_url,
        detail,
    }));
}

fn announce_incompatible(vault: &impl Vault, server_url: String, reason: &'static str) {
    log::warn!("[sync] {server_url} is on another protocol level ({reason}), not syncing");
    vault.tell(News::Incompatible(SyncIncompatibleEvent {
        server_url,
        reason,
    }));
}

/// Reachability guard for a sync that does not know whether the server is
/// there: the first of a run, and any that follows one that could not
/// reach it. Returns `true` to proceed with the sync; `false` to skip it
/// because the active vault's server didn't answer, in which case
/// [`announce_unreachable`] has told the UI.
///
/// The probe is small and gives up after a few seconds, where a sync's own
/// requests wait much longer. So while the server is away, each tick costs
/// one short question. Once a sync has gone through, the next ones skip
/// the probe: the protocol check a sync opens with finds out just as well,
/// see [`RunError::Unreachable`].
///
/// Signed-out installs return `true`; `run`'s `try_restore` then no-ops
/// exactly as before. An error *reading* the session (not a transport
/// failure) also returns `true`, so a genuine session problem still
/// surfaces through the normal path instead of being masked as "offline".
async fn preflight_reachable(vault: &impl Vault, stop: &Stop) -> bool {
    let info = match vault.session().and_then(|session| session.info()) {
        Ok(Some(info)) => info,
        Ok(None) => return true,
        Err(e) => {
            log::warn!("[sync] preflight: could not read session info: {e}");
            return true;
        }
    };
    match session::probe_server_reachable(&info.server_url).await {
        Ok(()) => true,
        Err(_) if stop.is_stopped() => false,
        Err(detail) => {
            announce_unreachable(vault, info.server_url, detail);
            false
        }
    }
}

/// One sync, and the news of it. `None` is a server that could not be
/// reached, or a sync that `stop` ended.
async fn sync_once<V: Vault>(
    vault: &V,
    running: &Running<V>,
    job: Job,
    stop: Stop,
) -> AppResult<Option<SyncReport>> {
    running.start(vault);

    // While it is not known that the server is there, ask with the quick
    // probe first. On failure it tells so (one clear offline notification);
    // bail out rather than wait on a sync's own slower requests.
    let scheduler = vault.scheduler();
    if !scheduler.server_reached() && !preflight_reachable(vault, &stop).await {
        return Ok(None);
    }

    let syncing = vault.clone();
    let stopped_by = stop.clone();
    // This function keeps the job as well: a close asks the editors to save
    // once every job ended, and they have to hear of what came by then.
    let blocking_job = job.clone();
    let delta = tokio::task::spawn_blocking(move || {
        let _job = blocking_job;
        catch_blocking_panic("sync", || Ok(restore_and_run(&syncing, &stopped_by)))
    })
    .await
    .map_err(|e| AppError::InvalidArg(format!("sync task: {e}")))?
    .map_err(AppError::InvalidArg)??;
    if !stop.is_stopped() {
        scheduler.set_server_reached(delta.is_some());
    }
    let Some(delta) = delta else {
        return Ok(None);
    };
    vault.tell(News::Completed(&delta.completed_event()));
    Ok(Some(delta.report))
}

fn restore_and_run(vault: &impl Vault, stop: &Stop) -> AppResult<Option<SyncDelta>> {
    let (account, sign_in) = vault
        .session()?
        .restore()
        .map_err(|e| AppError::InvalidArg(format!("restore session: {e}")))?
        .ok_or_else(|| AppError::Refused {
            reason: REASON_NOT_SIGNED_IN,
            message: "not signed in".into(),
        })?;
    run_session(vault, &account.stopped_by(stop), &sign_in, stop)
}

/// A sync somebody asked for. `None` is a server that could not be reached.
pub async fn sync_now<V: Vault>(vault: &V) -> AppResult<Option<SyncReport>> {
    // The app holds its own sync requests while an import runs, so this only
    // stops a stray one.
    if vault.is_importing() {
        return Err(AppError::InvalidArg(
            "Notes are being imported. Sync again once the import ends.".into(),
        ));
    }
    // What the user changed before asking for it goes along.
    crate::db::earlier_changes_made().await;
    let running = Running::default();
    vault
        .scheduler()
        .run_alone(vault.jobs(), |job, stop| {
            sync_once(vault, &running, job, stop)
        })
        .await?
}
