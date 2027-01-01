pub use mindstream_host::vault_jobs::*;
use std::time::Duration;

use tauri::Manager;

/// Takes no more saves and waits for the ones under way, before an exit that
/// comes without a controlled close.
pub fn finish_saves<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    let Some(Ok(saves)) = app.try_state::<Saves>().map(|saves| saves.pause()) else {
        return;
    };
    if let Err(error) = saves.wait(Duration::from_secs(30)) {
        log::warn!("[vaults] exit with a save under way: {error}");
    }
}
