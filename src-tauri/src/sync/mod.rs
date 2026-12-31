//! Etebase sync — the commands, the schedule and the events around the
//! engine in [`mindstream_sync_core::sync`].

pub mod collab_room;
pub mod feed;
pub mod quarantine;
pub mod repair;
pub mod scheduler;

#[cfg(test)]
mod close_tests;
#[cfg(test)]
mod feed_tests;
#[cfg(test)]
mod protocol_check_tests;

use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;

use etebase::{Account, Stop};
use mindstream_sync_core::server;
pub use mindstream_sync_core::sync::*;
use tauri::{AppHandle, Emitter, Manager};

use crate::app_events::AppEvent;
use crate::auth;
use crate::db::Db;
use crate::error::{CommandError, CommandResult};
use mindstream_sync_core::error::AppError as CoreError;

pub(crate) fn catch_blocking_panic<T>(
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
pub(crate) fn run_session(
    app: &AppHandle,
    db: &Db,
    account: &Account,
    started: &auth::SignIn,
    stop: &Stop,
) -> Result<Option<SyncDelta>, CommandError> {
    let info = &started.info;
    db.with_conn(|c| Ok(sign_in(c, &info.server_url, &info.username)?))
        .map_err(|e| e.to_string())?;
    let seal = started.room_key_seal();
    let result = check_and_run(db, account, info, seal.as_ref(), &|settled| {
        let _ = app.emit(AppEvent::TreePulled.as_str(), settled);
        if !settled {
            note_lost_folders(app, db);
        }
    });
    // Whatever came of the sync after it lost them.
    note_lost_folders(app, db);
    if stop.is_stopped() && result.is_err() {
        return Ok(None);
    }
    app.state::<scheduler::SyncScheduler>().set_all_sent(
        matches!(&result, Ok(delta) if delta.limits.is_empty() && delta.formats.is_empty()),
    );
    match result {
        Ok(mut delta) => {
            delta
                .settle(db, seal.as_ref(), &TREE)
                .map_err(|e| e.to_string())?;
            Ok(Some(delta))
        }
        Err(RunError::Unreachable(detail)) => {
            announce_unreachable(app, info.server_url.clone(), detail);
            Ok(None)
        }
        Err(RunError::Failed(err @ CoreError::Refused { reason, .. })) => {
            if matches!(
                reason,
                server::REASON_SERVER_TOO_OLD | server::REASON_SERVER_TOO_NEW
            ) {
                announce_incompatible(app, info.server_url.clone(), reason);
            }
            Err(err.into())
        }
        Err(RunError::Failed(err)) if is_auth_error(&err) => {
            log::warn!("[sync] the server rejected this device's session: {err}");
            auth::end_session_locally(app, started);
            Err(CommandError::refused(
                etebase::refusal::SESSION_ENDED,
                describe_run_error(err),
            ))
        }
        Err(RunError::Failed(err)) => Err(err.into()),
    }
}

/// Keep the shared folders this sync lost for the UI to tell of.
fn note_lost_folders(app: &AppHandle, db: &Db) {
    if let Err(err) = db
        .with_conn(|c| Ok(mindstream_sync_core::sharing::take_lost_folders(c)?))
        .and_then(|lost| crate::ui_settings::remember_lost_folders(app, lost))
    {
        log::error!("[sync] could not note the lost shared folders: {err}");
    }
}

/// [`run`], once the server has been found to speak this app's protocol.
/// One on another level is sent nothing.
fn check_and_run(
    db: &Db,
    account: &Account,
    info: &auth::SessionInfo,
    seal: Option<&room_keys::Seal>,
    pulled: &dyn Fn(bool),
) -> Result<SyncDelta, RunError> {
    auth::account::check_server(account).map_err(RunError::from_server_check)?;
    run(db, account, Some(&info.username), seal, pulled)
}

/// Tells the UI that a sync runs, from its start until this is dropped. That
/// comes after the events that say how the sync went. One that a close stopped
/// and that runs again is still the same sync: an end with no such event before
/// it reads as a failure.
#[derive(Default)]
struct Running(OnceLock<AppHandle>);

impl Running {
    fn start(&self, app: &AppHandle) {
        self.0.get_or_init(|| {
            let _ = app.emit(AppEvent::SyncRunning.as_str(), true);
            app.clone()
        });
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(app) = self.0.get() {
            let _ = app.emit(AppEvent::SyncRunning.as_str(), false);
        }
    }
}

/// Tell the UI the sync server did not answer. It shows one clear offline
/// notification for it.
fn announce_unreachable(app: &AppHandle, server_url: String, detail: String) {
    log::warn!("[sync] server unreachable, skipping sync: {server_url} ({detail})");
    let event = SyncUnreachableEvent { server_url, detail };
    let event_name = AppEvent::SyncUnreachable.as_str();
    if let Err(e) = app.emit(event_name, &event) {
        log::warn!("[sync] failed to emit {event_name}: {e}");
    }
}

/// Tell the UI the sync server speaks another protocol level. Nothing was
/// sent to it, and every sync asks again until one side is updated.
fn announce_incompatible(app: &AppHandle, server_url: String, reason: &'static str) {
    log::warn!("[sync] {server_url} is on another protocol level ({reason}), not syncing");
    let event = SyncIncompatibleEvent { server_url, reason };
    let event_name = AppEvent::SyncIncompatible.as_str();
    if let Err(e) = app.emit(event_name, &event) {
        log::warn!("[sync] failed to emit {event_name}: {e}");
    }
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
async fn preflight_reachable(app: &AppHandle, stop: &Stop) -> bool {
    let info = match auth::read_session_info(app) {
        Ok(Some(info)) => info,
        Ok(None) => return true,
        Err(e) => {
            log::warn!("[sync] preflight: could not read session info: {e}");
            return true;
        }
    };
    match auth::probe_server_reachable(&info.server_url).await {
        Ok(()) => true,
        Err(_) if stop.is_stopped() => false,
        Err(detail) => {
            announce_unreachable(app, info.server_url, detail);
            false
        }
    }
}

/// One sync, and the events that tell the UI of it. `None` is a server that
/// could not be reached, or a sync that `stop` ended.
async fn sync_once(
    app: &AppHandle,
    running: &Running,
    job: crate::vault_jobs::Job,
    stop: Stop,
) -> CommandResult<Option<SyncReport>> {
    running.start(app);

    // While it is not known that the server is there, ask with the quick
    // probe first. On failure it emits `sync-unreachable` (one clear
    // offline notification); bail out rather than wait on a sync's own
    // slower requests.
    let scheduler_state = app.state::<scheduler::SyncScheduler>();
    if !scheduler_state.server_reached() && !preflight_reachable(app, &stop).await {
        return Ok(None);
    }

    let app_for_blocking = app.clone();
    let stopped_by = stop.clone();
    // This function keeps the job as well: a close asks the editors to save
    // once every job ended, and they have to hear of what came by then.
    let blocking_job = job.clone();
    let delta = tauri::async_runtime::spawn_blocking(move || {
        let _job = blocking_job;
        catch_blocking_panic("sync", || {
            let (account, sign_in) = auth::try_restore_signed_in(&app_for_blocking)
                .map_err(|e| format!("restore session: {e}"))?
                .ok_or_else(|| "not signed in".to_string())?;
            let account = account.stopped_by(&stopped_by);
            let db = app_for_blocking.state::<Db>();
            Ok(run_session(
                &app_for_blocking,
                &db,
                &account,
                &sign_in,
                &stopped_by,
            ))
        })
    })
    .await
    .map_err(|e| format!("sync task: {e}"))???;
    if !stop.is_stopped() {
        scheduler_state.set_server_reached(delta.is_some());
    }
    let Some(delta) = delta else {
        return Ok(None);
    };

    // Best-effort event emission — if no JS listeners are attached the
    // emit call is a no-op; if serialization fails (shouldn't, given
    // our derive(Serialize)) we still want the SyncReport to flow back
    // to the caller as their command result, so we just log.
    let event = delta.completed_event();
    let event_name = AppEvent::SyncCompleted.as_str();
    if let Err(err) = app.emit(event_name, &event) {
        log::warn!("[sync] failed to emit {event_name}: {err}");
    }
    Ok(Some(delta.report))
}

// ---------- Tauri command ----------

#[tauri::command]
pub async fn sync_now(app: AppHandle) -> CommandResult<SyncReport> {
    // An import holds the database's write lock until it ends. The app holds
    // its own sync requests until then, so this only stops a stray one.
    if app
        .try_state::<crate::import::ImportState>()
        .is_some_and(|import| import.is_running())
    {
        return Err("Notes are being imported. Sync again once the import ends.".into());
    }
    // What the user changed before asking for it goes along.
    crate::db::earlier_changes_made().await;
    let running = Running::default();
    let report = app
        .state::<scheduler::SyncScheduler>()
        .run_alone(&app.state::<crate::vault_jobs::Jobs>(), |job, stop| {
            sync_once(&app, &running, job, stop)
        })
        .await??;
    Ok(report.ok_or("sync server unreachable")?)
}
