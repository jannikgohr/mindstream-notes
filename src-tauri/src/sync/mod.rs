//! The sync commands, and how the windows hear of a sync. What runs is in
//! [`mindstream_host::sync`].

pub mod collab_room;
pub mod quarantine;
pub mod repair;

pub use mindstream_host::sync::*;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::app_events::AppEvent;
use crate::auth;
use crate::db::Db;
use crate::error::{AppResult, CommandError, CommandResult};
use scheduler::SyncScheduler;

/// The vault this process has open.
#[derive(Clone)]
pub struct AppVault(pub AppHandle);

impl AppVault {
    fn emit(&self, event: AppEvent, payload: impl Serialize + Clone) {
        let name = event.as_str();
        if let Err(err) = self.0.emit(name, payload) {
            log::warn!("[sync] failed to emit {name}: {err}");
        }
    }
}

impl Vault for AppVault {
    fn db(&self) -> &Db {
        self.0.state::<Db>().inner()
    }

    fn jobs(&self) -> &crate::vault_jobs::Jobs {
        self.0.state::<crate::vault_jobs::Jobs>().inner()
    }

    fn scheduler(&self) -> &SyncScheduler {
        self.0.state::<SyncScheduler>().inner()
    }

    fn session(&self) -> AppResult<auth::SessionStore> {
        auth::store(&self.0)
    }

    fn tell(&self, news: News<'_>) {
        match news {
            News::Running(running) => self.emit(AppEvent::SyncRunning, running),
            News::Pulled { settled } => self.emit(AppEvent::TreePulled, settled),
            News::Completed(event) => self.emit(AppEvent::SyncCompleted, event),
            News::Failed(err) => self.emit(AppEvent::SyncFailed, CommandError::from(err)),
            News::Unreachable(event) => self.emit(AppEvent::SyncUnreachable, &event),
            News::Incompatible(event) => self.emit(AppEvent::SyncIncompatible, &event),
            News::SessionEnded(info) => {
                self.emit(AppEvent::UiSettingsChanged, ());
                self.emit(AppEvent::SessionEnded, info);
            }
            News::Invitations => self.emit(AppEvent::InvitationsChanged, ()),
            News::Settings => {
                self.emit(AppEvent::UiSettingsChanged, ());
                #[cfg(desktop)]
                crate::vault_supervisor::device_settings_changed(&self.0);
            }
            News::Edited(notes) => self.emit(AppEvent::ApiChanged, notes),
        }
    }

    fn directories(&self) -> AppResult<Directories> {
        Ok(Directories {
            root: crate::paths::app_data_root(&self.0)?,
            vault: crate::paths::app_data_dir(&self.0)?,
            vault_id: self.0.state::<crate::paths::ActiveProfile>().id.clone(),
        })
    }

    fn is_importing(&self) -> bool {
        self.0
            .try_state::<crate::import::ImportState>()
            .is_some_and(|import| import.is_running())
    }

    fn has_windows(&self) -> bool {
        true
    }
}

#[tauri::command]
pub async fn sync_now(app: AppHandle) -> CommandResult<SyncReport> {
    let report = mindstream_host::sync::sync_now(&AppVault(app)).await?;
    Ok(report.ok_or("sync server unreachable")?)
}

/// The JS side drives the schedule: the settings UI calls this whenever
/// `account.syncEnabled` / `account.syncInterval` change, and once at app start
/// with the restored values.
#[tauri::command]
pub fn set_sync_schedule(
    scheduler: State<'_, SyncScheduler>,
    enabled: bool,
    interval_secs: u64,
    live: bool,
) -> CommandResult<()> {
    Ok(scheduler::apply_sync_schedule(
        &scheduler,
        enabled,
        interval_secs,
        live,
    )?)
}

/// The user is back at one of the windows, or the network is back. The page
/// says so, see `src/lib/sync/user-return.ts`.
#[tauri::command]
pub fn sync_on_return(scheduler: State<'_, SyncScheduler>) {
    scheduler.user_returned();
}

/// The app or its window left the screen, and the editors have saved.
#[tauri::command]
pub fn sync_on_leave(scheduler: State<'_, SyncScheduler>) {
    scheduler.user_left();
}
