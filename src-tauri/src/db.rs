//! Work on the open vault's [`Db`], started by the windows.

use std::time::Duration;

use tauri::{AppHandle, Manager, Runtime};

use crate::error::{AppResult, CommandError, CommandResult};
use crate::vault_jobs::{Jobs, Saves};

pub mod migrations;

pub use mindstream_host::db::*;

/// Runs work on the vault that can take a while, off the main thread, so that
/// the window stays usable. Closing the vault waits for it.
pub async fn off_main<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    work: impl FnOnce(&Db) -> AppResult<T> + Send + 'static,
) -> CommandResult<T> {
    let job = app.state::<Jobs>().enter()?;
    run(app, job, work).await
}

/// [`off_main`] for work that changes the vault: such changes are made in the
/// order they arrived.
pub async fn in_turn<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    work: impl FnOnce(&Db) -> AppResult<T> + Send + 'static,
) -> CommandResult<T> {
    let job = app.state::<Jobs>().enter()?;
    let turn = turn().await;
    run(app, (job, turn), work).await
}

/// [`in_turn`] for the quick changes a window makes, the saves of its editors
/// first of all. The last of them come while the vault is closing, once its
/// services have stopped.
pub async fn save_in_turn<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    work: impl FnOnce(&Db) -> AppResult<T> + Send + 'static,
) -> CommandResult<T> {
    let job = app.state::<Saves>().enter()?;
    let turn = turn().await;
    run(app, (job, turn), work).await
}

async fn run<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    held: impl Send + 'static,
    work: impl FnOnce(&Db) -> AppResult<T> + Send + 'static,
) -> CommandResult<T> {
    tauri::async_runtime::spawn_blocking(move || {
        let _held = held;
        work(&app.state::<Db>()).map_err(Into::into)
    })
    .await
    .map_err(|e| CommandError::task(format!("vault task: {e}")))?
}

/// Takes no more saves and waits for the ones under way, before an exit that
/// comes without a controlled close.
pub fn finish_saves<R: Runtime>(app: &AppHandle<R>) {
    let Some(Ok(saves)) = app.try_state::<Saves>().map(|saves| saves.pause()) else {
        return;
    };
    if let Err(error) = saves.wait(Duration::from_secs(30)) {
        log::warn!("[vaults] exit with a save under way: {error}");
    }
}
