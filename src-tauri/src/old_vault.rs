//! The first start of 0.5 on a vault from 0.4, see
//! `mindstream_storage_core::old_vault`. Remove after 0.5.x.

use std::path::Path;

use mindstream_storage_core::migrations::{lineage, Lineage};
use mindstream_storage_core::old_vault::{self, Outcome};
use rusqlite::{config::DbConfig, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::db::Db;
use crate::error::{AppError, AppResult, CommandError, CommandResult};

/// What [`import_all`] did, kept in the app root until a window shows it.
const RESULTS_FILE: &str = "old-vault-imports.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultOutcome {
    pub vault_id: String,
    pub vault: String,
    pub outcome: Outcome,
}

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

/// Import every vault on the device that still waits for it, before the
/// coordinator opens the first window, so that none is left on the 0.4 file
/// until its own first open. A vault another process holds is left to it.
/// Never fails: a vault it could not import is reported, and imports on its
/// own open as before.
pub fn import_all(root: &Path) {
    let index = match crate::profiles::load(root) {
        Ok(Some(index)) => index,
        Ok(None) => return,
        Err(err) => {
            log::error!("[old-vault] no vault index: {err}");
            return;
        }
    };
    for profile in &index.profiles {
        let dir = crate::profiles::profile_dir(root, &profile.id);
        let path = dir.join("mindstream.db");
        let outcome = match import_vault(&dir, &path) {
            Ok(Some(outcome)) => outcome,
            Ok(None) => continue,
            Err(err) => {
                log::error!("[old-vault] vault {} not imported: {err}", profile.id);
                Outcome::Failed {
                    source: path.display().to_string(),
                    message: err.to_string(),
                    retry: true,
                }
            }
        };
        // Saved before the next vault: the import cleared this one's mark.
        let result = VaultOutcome {
            vault_id: profile.id.clone(),
            vault: profile.name.clone(),
            outcome,
        };
        if let Err(err) = save_results(root, vec![result]) {
            log::error!("[old-vault] could not keep the import result: {err}");
        }
    }
}

fn import_vault(dir: &Path, path: &Path) -> AppResult<Option<Outcome>> {
    if !waiting(path)? {
        return Ok(None);
    }
    let Some(lock) = crate::storage_locks::VaultLock::try_acquire(dir)? else {
        return Ok(None);
    };
    // Checked under the lock: the restore replaces this database on open.
    if crate::backup::restore_staged(dir) {
        return Ok(None);
    }
    import(&Db::open_owned(path, lock)?, dir)
}

/// Whether the vault's database is a 0.4 file, or a fresh one still waiting
/// for it. Run on every start, so it only reads.
fn waiting(path: &Path) -> AppResult<bool> {
    if crate::db::sidecar(path, ".new").exists() {
        return Ok(true);
    }
    if !path.exists() {
        return Ok(false);
    }
    let probe = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    probe.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    Ok(match lineage(&probe)? {
        Lineage::Obsolete => true,
        Lineage::Current => old_vault::pending(&probe)?.is_some(),
        Lineage::Empty | Lineage::Newer(_) => false,
    })
}

fn load_results(root: &Path) -> Vec<VaultOutcome> {
    std::fs::read(root.join(RESULTS_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Results not shown yet stay, unless this start has newer ones for a vault.
fn save_results(root: &Path, done: Vec<VaultOutcome>) -> AppResult<()> {
    let mut results = load_results(root);
    results.retain(|old| !done.iter().any(|new| new.vault_id == old.vault_id));
    results.extend(done);
    let json =
        serde_json::to_vec_pretty(&results).map_err(|err| AppError::InvalidArg(err.to_string()))?;
    crate::atomic_file::write(&root.join(RESULTS_FILE), &json)?;
    Ok(())
}

/// The results of [`import_all`] for a window to show. They stay until it
/// is dismissed. A result for this vault is left out while it still waits for
/// its import, which then runs and reports in this window.
pub fn results(root: &Path, vault_id: &str, pending: bool) -> Vec<VaultOutcome> {
    let mut results = load_results(root);
    if pending {
        results.retain(|result| result.vault_id != vault_id);
    }
    results
}

pub fn dismiss_results(root: &Path) -> AppResult<()> {
    match std::fs::remove_file(root.join(RESULTS_FILE)) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
        _ => Ok(()),
    }
}

#[tauri::command]
pub fn old_vault_pending(db: tauri::State<'_, Db>) -> CommandResult<bool> {
    Ok(db.with_conn(|conn| Ok(old_vault::pending(conn)?.is_some()))?)
}

#[tauri::command]
pub fn old_vault_results(app: AppHandle) -> CommandResult<Vec<VaultOutcome>> {
    let root = crate::paths::app_data_root(&app)?;
    let pending = app
        .state::<Db>()
        .with_conn(|conn| Ok(old_vault::pending(conn)?.is_some()))?;
    let id = &app.state::<crate::paths::ActiveProfile>().id;
    Ok(results(&root, id, pending))
}

#[tauri::command]
pub fn dismiss_old_vault_results(app: AppHandle) -> CommandResult<()> {
    Ok(dismiss_results(&crate::paths::app_data_root(&app)?)?)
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

#[cfg(test)]
mod tests;
