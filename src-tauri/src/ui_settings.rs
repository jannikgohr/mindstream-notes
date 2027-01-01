//! The settings commands over [`mindstream_host::ui_settings`].

pub use mindstream_host::ui_settings::*;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{AppError, AppResult, CommandResult};

fn invalid() -> AppError {
    AppError::InvalidArg("invalid UI settings document; preserve it for recovery".into())
}

fn context(
    app: &AppHandle,
    expected_vault_id: &str,
) -> AppResult<(std::path::PathBuf, std::path::PathBuf)> {
    let profile = app.state::<crate::paths::ActiveProfile>();
    if profile.id != expected_vault_id {
        return Err(AppError::InvalidArg(
            "settings vault does not match the running worker".into(),
        ));
    }
    Ok((crate::paths::app_data_root(app)?, profile.dir.clone()))
}

#[tauri::command]
pub async fn initialize_ui_settings(
    app: AppHandle,
    expected_vault_id: String,
    device_raw: Option<String>,
    vault_raw: Option<String>,
    preferences_raw: Option<String>,
    layout_raw: Option<String>,
    device_ui: Option<DeviceBrowserState>,
) -> CommandResult<Snapshot> {
    let (root, vault) = context(&app, &expected_vault_id)?;
    let job = app.state::<crate::vault_jobs::Saves>().enter()?;
    let notify = app.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        let _job = job;
        initialize_from(
            &root,
            &vault,
            &expected_vault_id,
            BrowserState {
                device_raw: device_raw.as_deref(),
                vault_raw: vault_raw.as_deref(),
                preferences_raw: preferences_raw.as_deref(),
                layout_raw: layout_raw.as_deref(),
            },
            device_ui,
        )
    })
    .await
    .map_err(|_| invalid())??;
    mindstream_host::ui_settings::API_SETTINGS.notify_one();
    let _ = notify.emit(crate::app_events::AppEvent::UiSettingsChanged.as_str(), ());
    #[cfg(desktop)]
    crate::vault_supervisor::device_settings_changed(&notify);
    Ok(snapshot)
}

#[tauri::command]
pub async fn load_ui_settings(
    app: AppHandle,
    expected_vault_id: String,
) -> CommandResult<Snapshot> {
    let (root, vault) = context(&app, &expected_vault_id)?;
    let job = app.state::<crate::vault_jobs::Saves>().enter()?;
    Ok(tauri::async_runtime::spawn_blocking(move || {
        let _job = job;
        access(&root, &vault, None)
    })
    .await
    .map_err(|_| invalid())??)
}

#[tauri::command]
pub async fn patch_ui_setting(
    app: AppHandle,
    expected_vault_id: String,
    id: String,
    value: Value,
    remove: bool,
) -> CommandResult<Snapshot> {
    let (root, vault) = context(&app, &expected_vault_id)?;
    let job = app.state::<crate::vault_jobs::Saves>().enter()?;
    let device_changed = device_scope(&id);
    let shortcut_changed = id == GLOBAL_SHORTCUTS;
    let blocking_job = job.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _job = blocking_job;
        access(&root, &vault, Some((id, (!remove).then_some(value))))
    })
    .await
    .map_err(|_| invalid())??;
    if let Err(err) = app.emit(crate::app_events::AppEvent::UiSettingsChanged.as_str(), ()) {
        log::warn!("UI settings persisted but window notification failed: {err}");
    }
    #[cfg(desktop)]
    if device_changed || shortcut_changed {
        crate::vault_supervisor::device_settings_changed(&app);
    }
    #[cfg(not(desktop))]
    let _ = (device_changed, shortcut_changed);
    Ok(result)
}
