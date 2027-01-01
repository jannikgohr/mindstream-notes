//! The vault commands over [`mindstream_host::profiles`].

pub use mindstream_host::profiles::*;
use serde::Serialize;

use crate::error::CommandResult;

/// What the frontend renders: the list of profiles plus both the **live**
/// active id (read from `ActiveProfile` state, so it stays correct even
/// when an env override diverges from the on-disk index) and the active
/// id persisted in `profiles.json`.
#[derive(Debug, Clone, Serialize)]
pub struct ProfilesView {
    pub active: String,
    pub index_active: String,
    pub profiles: Vec<Profile>,
}

#[tauri::command]
pub fn list_profiles(app: tauri::AppHandle) -> CommandResult<ProfilesView> {
    use tauri::Manager;
    let root = crate::paths::app_data_root(&app)?;
    let index = load_or_init(&root)?;
    let active = app
        .try_state::<crate::paths::ActiveProfile>()
        .map(|p| p.id.clone())
        .unwrap_or_else(|| index.active.clone());
    Ok(ProfilesView {
        active,
        index_active: index.active,
        profiles: index.profiles,
    })
}

#[tauri::command]
pub fn create_profile(app: tauri::AppHandle, name: String) -> CommandResult<Profile> {
    let root = crate::paths::app_data_root(&app)?;
    Ok(add_profile(&root, &name)?)
}

#[tauri::command]
pub fn switch_profile(app: tauri::AppHandle, id: String) -> CommandResult<()> {
    let root = crate::paths::app_data_root(&app)?;
    Ok(set_active(&root, &id)?)
}

#[tauri::command]
pub fn rename_profile(app: tauri::AppHandle, id: String, name: String) -> CommandResult<Profile> {
    let root = crate::paths::app_data_root(&app)?;
    let profile = set_name(&root, &id, &name)?;
    #[cfg(desktop)]
    crate::tray::sync_vault_name(&app);
    Ok(profile)
}

#[tauri::command]
pub fn delete_profile(app: tauri::AppHandle, id: String) -> CommandResult<()> {
    use tauri::Manager;
    let root = crate::paths::app_data_root(&app)?;
    let active = app
        .try_state::<crate::paths::ActiveProfile>()
        .map(|p| p.id.clone())
        .unwrap_or_else(|| DEFAULT_PROFILE_ID.to_string());
    delete(&root, &id, &active)?;
    #[cfg(desktop)]
    crate::vault_supervisor::device_settings_changed(&app);
    // Best-effort: drop the deleted vault's keyring session so no stale
    // credential lingers after its files are gone.
    crate::auth::forget_profile_keyring(&app, &id);
    Ok(())
}
