//! The first start of 0.5 on a vault from 0.4, see
//! `mindstream_storage_core::old_vault`. Remove after 0.5.x.

use std::path::Path;

use mindstream_storage_core::old_vault::{self, Outcome};
use rusqlite::{Connection, OpenFlags};
use tauri::{AppHandle, Manager};

use crate::db::Db;
use crate::error::{AppError, AppResult, CommandError, CommandResult};

/// Import the database set aside beside the vault, if this one waits for it.
/// The outcome names it by its full path.
pub fn import(db: &Db, dir: &Path) -> AppResult<Option<Outcome>> {
    let outcome = db.with_conn_mut(|conn| {
        Ok(old_vault::run(conn, |name| {
            let path = dir.join(name);
            if !path.exists() {
                return Err(mindstream_storage_core::error::AppError::NotFound(
                    path.display().to_string(),
                ));
            }
            Ok(Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?)
        })?)
    })?;
    Ok(outcome.map(|outcome| outcome.with_source(|name| dir.join(name).display().to_string())))
}

#[tauri::command]
pub fn old_vault_pending(db: tauri::State<'_, Db>) -> CommandResult<bool> {
    Ok(db.with_conn(|conn| Ok(old_vault::pending(conn)?.is_some()))?)
}

#[tauri::command]
pub async fn import_old_vault(app: AppHandle) -> CommandResult<Option<Outcome>> {
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    let dir = app.state::<crate::paths::ActiveProfile>().dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _job = job;
        import(&app.state::<Db>(), &dir)
    })
    .await
    .map_err(|e| CommandError::task(format!("Old vault import: {e}")))?
    .map_err(|e: AppError| e.into())
}
