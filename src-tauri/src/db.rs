//! The open vault's database, for code that fails with the app's own error.
//! The database itself is [`mindstream_host::db::Db`].

use std::path::Path;

use rusqlite::Connection;
use tauri::{AppHandle, Manager, Runtime};

use crate::error::{AppResult, CommandError, CommandResult};
use crate::vault_jobs::{Jobs, Saves};

pub mod migrations;

pub use mindstream_host::db::{earlier_changes_made, sidecar};

pub struct Db(mindstream_host::db::Db);

impl std::ops::Deref for Db {
    type Target = mindstream_host::db::Db;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Db {
    pub fn open(path: &Path) -> AppResult<Self> {
        Ok(Self(mindstream_host::db::Db::open(path)?))
    }

    pub fn open_owned(path: &Path, ownership: crate::storage_locks::VaultLock) -> AppResult<Self> {
        Ok(Self(mindstream_host::db::Db::open_owned(path, ownership)?))
    }

    pub fn into_inner(self) -> Connection {
        self.0.into_inner()
    }

    pub fn open_reader(&self) -> AppResult<Connection> {
        Ok(self.0.open_reader()?)
    }

    pub fn read<R>(&self, f: impl FnOnce(&Connection) -> AppResult<R>) -> AppResult<R> {
        self.0.read(f)
    }

    pub fn with_conn<F, R>(&self, f: F) -> AppResult<R>
    where
        F: FnOnce(&Connection) -> AppResult<R>,
    {
        self.0.with_conn(f)
    }

    pub fn with_conn_mut<F, R>(&self, f: F) -> AppResult<R>
    where
        F: FnOnce(&mut Connection) -> AppResult<R>,
    {
        self.0.with_conn_mut(f)
    }
}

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
    let turn = mindstream_host::db::turn().await;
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
    let turn = mindstream_host::db::turn().await;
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

#[cfg(test)]
pub use mindstream_host::db::cut_in;

#[cfg(test)]
pub fn open_memory_for_tests() -> Db {
    Db(mindstream_host::db::open_memory_for_tests())
}
