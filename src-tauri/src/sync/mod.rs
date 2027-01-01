//! The sync commands, and how the windows hear of a sync. What runs is in
//! [`mindstream_host::sync`].

pub mod collab_room;
pub mod quarantine;
pub mod repair;
pub mod scheduler;

pub use mindstream_host::sync::*;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::app_events::AppEvent;
use crate::auth;
use crate::db::Db;
use crate::error::{AppError, CommandError, CommandResult};
use mindstream_host::error::AppResult as HostResult;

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
    fn db(&self) -> &mindstream_host::db::Db {
        self.0.state::<Db>().inner()
    }

    fn jobs(&self) -> &crate::vault_jobs::Jobs {
        self.0.state::<crate::vault_jobs::Jobs>().inner()
    }

    fn scheduler(&self) -> &mindstream_host::sync::scheduler::SyncScheduler {
        self.0.state::<scheduler::SyncScheduler>().inner()
    }

    fn session(&self) -> HostResult<auth::SessionStore> {
        auth::store(&self.0).map_err(AppError::into_host)
    }

    fn tell(&self, news: News<'_>) {
        match news {
            News::Running(running) => self.emit(AppEvent::SyncRunning, running),
            News::Pulled { settled } => self.emit(AppEvent::TreePulled, settled),
            News::Completed(event) => self.emit(AppEvent::SyncCompleted, event),
            News::Failed(err) => self.emit(
                AppEvent::SyncFailed,
                CommandError::from(AppError::from(err)),
            ),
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

    fn directories(&self) -> HostResult<Directories> {
        let both = crate::paths::app_data_root(&self.0).and_then(|root| {
            Ok(Directories {
                root,
                vault: crate::paths::app_data_dir(&self.0)?,
                vault_id: self.0.state::<crate::paths::ActiveProfile>().id.clone(),
            })
        });
        both.map_err(AppError::into_host)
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
