//! Data & Backup commands surfaced from the Settings dialog's
//! "Data & Backup" panel.
//!
//! For now this covers:
//!   - `open_data_folder` — reveal the directory holding `mindstream.db`
//!     and asset blobs in the OS file manager.
//!   - `open_log_folder` — the same for the log files, for a bug report.
//!   - `trash_counts` / `empty_trash` — the destructive "empty trash"
//!     button. Counts are shown in the confirm dialog so the user knows
//!     what they're about to lose; the purge is one transaction.
//!   - `set_trash_retention` / `sweep_trash_retention` — periodic and
//!     on-demand retention sweep. The scheduler is a tokio loop modelled
//!     on `sync::scheduler` (same enable/disable atomic pattern); the
//!     JS settings effect feeds it the current `data.trashRetentionDays`
//!     value whenever it changes. That value counts while signed out.
//!     Signed in, the account's does (`trash_retention`).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use mindstream_storage_core::trash_retention::{self, Retention};
use rusqlite::Connection;
use tauri::{AppHandle, Manager};
use tauri_plugin_shell::ShellExt;

use crate::db::Db;
use crate::error::{AppError, AppResult, CommandResult};

/// Counts surfaced in the "Empty trash" confirmation dialog. Folders
/// counts only count actual folders — the notes inside those folders are
/// rolled into `notes`, so the user sees the total damage in one line.
pub use mindstream_storage_core::trash::TrashCounts;

/// Open the directory holding `mindstream.db` in the OS file manager.
/// Resolves the same path the boot code uses ([`AppHandle::path`] →
/// `app_data_dir`); the dir is guaranteed to exist because `Db::open`
/// created it on first launch.
#[tauri::command]
pub fn open_data_folder(app: AppHandle) -> CommandResult<()> {
    let dir = crate::paths::app_data_dir(&app)
        .map_err(|e| format!("could not resolve app data dir: {e}"))?;
    let path_str = dir
        .to_str()
        .ok_or_else(|| "app data dir path is not valid UTF-8".to_string())?;
    open_with_shell(&app, path_str)
}

/// Where the logger that `run` set up writes.
#[cfg(desktop)]
pub struct LogFolder(pub std::path::PathBuf);

#[cfg(desktop)]
#[tauri::command]
pub fn open_log_folder(app: AppHandle, folder: tauri::State<'_, LogFolder>) -> CommandResult<()> {
    let path = folder
        .0
        .to_str()
        .ok_or_else(|| "log folder path is not valid UTF-8".to_string())?;
    open_with_shell(&app, path)
}

/// Open an arbitrary directory in the OS file manager. Driven from the
/// JS side with a path the user already picked through a Tauri folder
/// dialog (export destination, backup target), so we trust the caller
/// to hand us a real on-disk path — we just forward to the shell
/// plugin's `open`.
#[tauri::command]
pub fn open_folder(app: AppHandle, path: String) -> CommandResult<()> {
    open_with_shell(&app, &path)
}

fn open_with_shell(app: &AppHandle, path: &str) -> CommandResult<()> {
    // The shell plugin marks `open` as deprecated in favour of
    // tauri-plugin-opener, but we don't depend on opener yet and the
    // shell:allow-open capability is already granted. Migrate when we
    // pull opener in for the broader Data & Backup feature set.
    #[allow(deprecated)]
    Ok(app
        .shell()
        .open(path, None)
        .map_err(|e| format!("could not open folder: {e}"))?)
}

/// Notes and folders the user would lose by emptying the trash now.
/// A trashed folder holding 50 notes counts the folder and all 50 notes.
#[tauri::command]
pub fn trash_counts(
    db: tauri::State<'_, Db>,
    older_than_days: Option<u32>,
) -> CommandResult<TrashCounts> {
    db.with_conn(|c| counts(c, older_than_days))
        .map_err(Into::into)
}

/// Permanently delete what is in the trash, in the vault and in shared
/// folders this account owns.
#[tauri::command]
pub async fn empty_trash<R: tauri::Runtime>(app: AppHandle<R>) -> CommandResult<TrashCounts> {
    crate::db::in_turn(app, |db| db.with_conn_mut(empty)).await
}

fn counts(conn: &Connection, older_than_days: Option<u32>) -> AppResult<TrashCounts> {
    Ok(match older_than_days {
        Some(days) => mindstream_storage_core::trash::expired_counts(conn, days)?,
        None => mindstream_storage_core::trash::counts(conn)?,
    })
}
fn empty(conn: &mut Connection) -> AppResult<TrashCounts> {
    mindstream_storage_core::trash::empty(conn).map_err(Into::into)
}

// ---------- Retention sweep ----------

/// Tokio-driven scheduler that periodically purges trash items older
/// than the user's retention preference, or the account's. Same enable/disable atomic
/// pattern as [`crate::sync::scheduler::SyncScheduler`]; the JS
/// settings effect drives it via `set_trash_retention`.
///
/// Loop cadence is hardcoded — the value of "how old?" matters, the
/// sweep cost doesn't. An hour is short enough that "30 days" rounds
/// to 30 days and not 30 days + 1 day worth of stale rows.
pub struct TrashRetentionScheduler {
    enabled: AtomicBool,
    days: AtomicU32,
}

impl TrashRetentionScheduler {
    pub fn new() -> Self {
        Self {
            // Start disabled: the JS settings effect fires once on mount
            // with the restored preference. Running before that would
            // sweep against the schema default (30 days) even if the
            // user picked "forever".
            enabled: AtomicBool::new(false),
            days: AtomicU32::new(0),
        }
    }

    fn set(&self, days: u32) {
        self.enabled.store(days > 0, Ordering::Relaxed);
        self.days.store(days, Ordering::Relaxed);
    }

    /// This device's setting, zero while nothing goes by it.
    fn own_days(&self) -> u32 {
        if self.enabled.load(Ordering::Relaxed) {
            self.days.load(Ordering::Relaxed)
        } else {
            0
        }
    }
}

impl Default for TrashRetentionScheduler {
    fn default() -> Self {
        Self::new()
    }
}

const SWEEP_TICK_SECS: u64 = 60 * 60; // 1 hour
const DISABLED_POLL_SECS: u64 = 60;

/// Spawn the periodic retention sweep. Called once during `setup`.
/// Same lifecycle as the sync scheduler: runs for the lifetime of the
/// app and is dropped on shutdown.
pub fn spawn_retention_sweep(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let own_days = app.state::<TrashRetentionScheduler>().own_days();
            let signed_in = signed_in(&app);

            // An import holds the database's write lock until it ends.
            let importing = app
                .try_state::<crate::import::ImportState>()
                .is_some_and(|import| import.is_running());
            if (!signed_in && own_days == 0) || importing {
                tokio::time::sleep(Duration::from_secs(DISABLED_POLL_SECS)).await;
                continue;
            }

            let Ok(job) = app.state::<crate::vault_jobs::Jobs>().enter() else {
                tokio::time::sleep(Duration::from_secs(DISABLED_POLL_SECS)).await;
                continue;
            };

            let app_for_blocking = app.clone();
            let result = tauri::async_runtime::spawn_blocking(move || {
                let _job = job;
                let db = app_for_blocking.state::<Db>();
                db.with_conn_mut(|c| sweep(c, own_days, signed_in))
            })
            .await
            .unwrap_or_else(|err| Err(AppError::InvalidArg(err.to_string())));
            tokio::time::sleep(wait_after(result)).await;
        }
    });
}

/// How long until the next sweep after one that ended with `result`.
fn wait_after(result: AppResult<Option<u32>>) -> Duration {
    Duration::from_secs(match result {
        // Nothing may go now. The next sync can change that.
        Ok(None) => DISABLED_POLL_SECS,
        Ok(Some(count)) => {
            if count > 0 {
                log::info!("[trash-retention] swept {count} old items");
            }
            SWEEP_TICK_SECS
        }
        Err(err) => {
            log::warn!("[trash-retention] sweep failed: {err}");
            SWEEP_TICK_SECS
        }
    })
}

fn sweep(conn: &mut Connection, own_days: u32, signed_in: bool) -> AppResult<Option<u32>> {
    mindstream_storage_core::trash::sweep(conn, own_days, signed_in).map_err(Into::into)
}

/// Whether the account's value decides. A session that cannot be read
/// counts: purging by the device's own setting could go against it.
fn signed_in(app: &AppHandle) -> bool {
    !matches!(crate::auth::read_session_info(app), Ok(None))
}

// ---------- Retention commands ----------

/// Tell the scheduler what the current retention is. `days = 0`
/// disables it (used for the "forever" option).
#[tauri::command]
pub fn set_trash_retention(
    scheduler: tauri::State<'_, TrashRetentionScheduler>,
    days: u32,
) -> CommandResult<()> {
    scheduler.set(days);
    Ok(())
}

/// Run the sweep immediately and return how many top-level items it
/// purged. The window calls this on startup and after a change, so the user
/// doesn't have to wait up to an hour for the first scheduled tick.
#[tauri::command]
pub async fn sweep_trash_retention(app: AppHandle, days: u32) -> CommandResult<u32> {
    let signed_in = signed_in(&app);
    crate::db::in_turn(app, move |db| {
        db.with_conn_mut(|c| sweep(c, days, signed_in))
            .map(Option::unwrap_or_default)
    })
    .await
}

/// Hand over the device's own setting, `None` when the user never chose one,
/// and learn what the account's is, see [`trash_retention::settle`].
#[tauri::command]
pub fn settle_trash_retention(
    db: tauri::State<'_, Db>,
    days: Option<u32>,
    signed_in: bool,
) -> CommandResult<Retention> {
    db.with_conn(|c| Ok(trash_retention::settle(c, days, signed_in)?))
        .map_err(Into::into)
}

/// The user changed the account's value, see [`trash_retention::choose`]. The
/// next sync writes it.
#[tauri::command]
pub fn choose_trash_retention(
    db: tauri::State<'_, Db>,
    days: u32,
    shown: Option<u32>,
) -> CommandResult<Retention> {
    db.with_conn(|c| Ok(trash_retention::choose(c, days, shown)?))
        .map_err(Into::into)
}

#[cfg(test)]
mod tests;
