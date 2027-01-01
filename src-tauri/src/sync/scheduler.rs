//! The schedule's commands. The JS side drives it: the settings UI calls
//! `set_sync_schedule` whenever `account.syncEnabled` / `account.syncInterval`
//! change, and once at app start with the restored values.

pub use mindstream_host::sync::scheduler::*;
use tauri::State;

use crate::error::CommandResult;

#[tauri::command]
pub fn set_sync_schedule(
    scheduler: State<'_, SyncScheduler>,
    enabled: bool,
    interval_secs: u64,
    live: bool,
) -> CommandResult<()> {
    Ok(apply_sync_schedule(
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
