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

    fn directories(&self) -> HostResult<(std::path::PathBuf, std::path::PathBuf)> {
        let both = crate::paths::app_data_root(&self.0)
            .and_then(|root| Ok((root, crate::paths::app_data_dir(&self.0)?)));
        both.map_err(AppError::into_host)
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
            News::Settings => self.emit(AppEvent::UiSettingsChanged, ()),
        }
    }

    fn keep_ended_session(&self, server_url: &str) -> HostResult<()> {
        let (root, vault) = self.directories()?;
        crate::ui_settings::remember_ended_session(&root, &vault, server_url)
    }

    fn keep_lost_folders(
        &self,
        lost: Vec<mindstream_sync_core::sharing::LostFolder>,
    ) -> HostResult<()> {
        let (root, vault) = self.directories()?;
        crate::ui_settings::remember_lost_folders(&root, &vault, lost)
    }

    fn is_importing(&self) -> bool {
        self.0
            .try_state::<crate::import::ImportState>()
            .is_some_and(|import| import.is_running())
    }
}

#[tauri::command]
pub async fn sync_now(app: AppHandle) -> CommandResult<SyncReport> {
    let report = mindstream_host::sync::sync_now(&AppVault(app)).await?;
    Ok(report.ok_or("sync server unreachable")?)
}
