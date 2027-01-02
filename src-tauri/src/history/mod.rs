//! Native history capture keeps compression outside the connection lock,
//! except for a pulled note's version, which shares the note's commit.
use crate::db::Db;
use crate::error::{CommandError, CommandResult};
use crate::notes::NoteKind;
pub use mindstream_storage_core::history::*;
use tauri::{AppHandle, Manager};

// ---------- Tauri commands ----------

#[tauri::command]
pub async fn capture_note_version(
    app: AppHandle,
    note_id: String,
    note_kind: NoteKind,
    action: VersionAction,
    origin: Option<VersionOrigin>,
    ref_version_id: Option<String>,
    markdown: String,
) -> CommandResult<Option<VersionSummary>> {
    let job = app.state::<crate::vault_jobs::Saves>().enter()?;
    tauri::async_runtime::spawn_blocking(move || -> CommandResult<Option<VersionSummary>> {
        let _job = job;
        let db = app.state::<Db>();
        capture_off_lock(
            &db,
            &note_id,
            note_kind,
            action,
            origin.unwrap_or_default(),
            ref_version_id.as_deref(),
            &markdown,
        )
        .map_err(Into::into)
    })
    .await
    .map_err(|e| CommandError::task(format!("history capture task: {e}")))?
}

#[tauri::command]
pub async fn capture_current_note_version(
    app: AppHandle,
    note_id: String,
    action: VersionAction,
    origin: Option<VersionOrigin>,
    ref_version_id: Option<String>,
) -> CommandResult<Option<VersionSummary>> {
    let job = app.state::<crate::vault_jobs::Saves>().enter()?;
    tauri::async_runtime::spawn_blocking(move || -> CommandResult<Option<VersionSummary>> {
        let _job = job;
        let db = app.state::<Db>();
        // Read the saved state under the lock; build the (possibly large) base64
        // snapshot with the lock released.
        let (note_kind, body, yrs_state) = db.with_conn(|c| read_note_raw(c, &note_id))?;
        let snapshot = build_snapshot(note_kind.clone(), body, yrs_state)?;
        capture_off_lock(
            &db,
            &note_id,
            note_kind,
            action,
            origin.unwrap_or_default(),
            ref_version_id.as_deref(),
            &snapshot,
        )
        .map_err(Into::into)
    })
    .await
    .map_err(|e| CommandError::task(format!("history current capture task: {e}")))?
}

#[tauri::command]
pub async fn list_note_versions(
    app: AppHandle,
    note_id: String,
) -> CommandResult<Vec<VersionSummary>> {
    let job = app.state::<crate::vault_jobs::Saves>().enter()?;
    tauri::async_runtime::spawn_blocking(move || -> CommandResult<Vec<VersionSummary>> {
        let _job = job;
        let db = app.state::<Db>();
        db.with_conn(|c| list(c, &note_id)).map_err(Into::into)
    })
    .await
    .map_err(|e| CommandError::task(format!("history list task: {e}")))?
}

#[tauri::command]
pub async fn load_note_version(app: AppHandle, version_id: String) -> CommandResult<Version> {
    let job = app.state::<crate::vault_jobs::Saves>().enter()?;
    tauri::async_runtime::spawn_blocking(move || -> CommandResult<Version> {
        let _job = job;
        let db = app.state::<Db>();
        db.with_conn(|c| load(c, &version_id)).map_err(Into::into)
    })
    .await
    .map_err(|e| CommandError::task(format!("history load task: {e}")))?
}

#[tauri::command]
pub async fn prune_note_versions(
    app: AppHandle,
    retention_days: Option<u32>,
) -> CommandResult<usize> {
    let job = app.state::<crate::vault_jobs::Saves>().enter()?;
    tauri::async_runtime::spawn_blocking(move || -> CommandResult<usize> {
        let _job = job;
        let db = app.state::<Db>();
        db.with_conn(|c| prune(c, retention_days))
            .map_err(Into::into)
    })
    .await
    .map_err(|e| CommandError::task(format!("history prune task: {e}")))?
}

#[cfg(test)]
mod tests;

#[cfg(test)]
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
#[cfg(test)]
use rusqlite::params;
