//! The commands over [`mindstream_sync_core::sync::quarantine`].

use mindstream_sync_core::sync::quarantine::{self, QuarantinedItem, ReadableRevision};
use tauri::Manager;

use etebase::Account;

use crate::auth;
use crate::db::Db;
use crate::error::CommandResult;

use super::{catch_blocking_panic, scheduler};

#[tauri::command]
pub fn quarantine_list(db: tauri::State<'_, Db>) -> CommandResult<Vec<QuarantinedItem>> {
    Ok(db.with_conn(|c| Ok(quarantine::list(c)?))?)
}

/// Run `task` with the account, while no sync runs.
async fn with_account<T: Send + 'static>(
    app: tauri::AppHandle,
    label: &'static str,
    task: impl FnOnce(&Db, &Account) -> mindstream_sync_core::error::AppResult<T> + Send + 'static,
) -> CommandResult<T> {
    let scheduler_state = app.state::<scheduler::SyncScheduler>();
    let _guard = scheduler_state.acquire_in_flight().await;
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    let app_for_blocking = app.clone();
    Ok(tauri::async_runtime::spawn_blocking(move || {
        let _job = job;
        let app = app_for_blocking;
        catch_blocking_panic(label, || {
            let account = auth::try_restore(&app)
                .map_err(|e| format!("restore session: {e}"))?
                .ok_or_else(|| "not signed in".to_string())?;
            mindstream_host::session::check_server(&account).map_err(|e| e.to_string())?;
            let db = app.state::<Db>();
            task(&db, &account).map_err(|e| e.to_string())
        })
    })
    .await
    .map_err(|e| format!("{label} task: {e}"))??)
}

/// The newest revision of a set-aside item that reads, for the user to
/// look at before putting it back. `None` when there is none.
#[tauri::command]
pub async fn quarantine_find_readable(
    app: tauri::AppHandle,
    space: Option<String>,
    uid: String,
) -> CommandResult<Option<ReadableRevision>> {
    with_account(app, "quarantine", move |db, account| {
        quarantine::find_readable(db, account, space.as_deref(), &uid)
    })
    .await
}

/// Put the revision `etag` back as the item's current one. The caller syncs
/// next, which reads it.
#[tauri::command]
pub async fn quarantine_restore(
    app: tauri::AppHandle,
    space: Option<String>,
    uid: String,
    etag: String,
) -> CommandResult<()> {
    with_account(app, "quarantine", move |db, account| {
        quarantine::restore(db, account, space.as_deref(), &uid, &etag)
    })
    .await
}

#[cfg(feature = "e2e-data-dir")]
#[tauri::command]
pub async fn e2e_write_unreadable(
    app: tauri::AppHandle,
    space: Option<String>,
    note_id: Option<String>,
    uid: Option<String>,
) -> CommandResult<String> {
    with_account(app, "e2e", move |db, account| {
        quarantine::e2e_write_unreadable(db, account, space, note_id, uid)
    })
    .await
}

#[cfg(feature = "e2e-data-dir")]
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn e2e_write_later(
    app: tauri::AppHandle,
    space: Option<String>,
    kind: Option<String>,
    row_id: Option<String>,
    colour: Option<String>,
    item_type: Option<String>,
    delete: Option<String>,
) -> CommandResult<String> {
    with_account(app, "e2e", move |db, account| {
        quarantine::e2e_write_later(db, account, space, kind, row_id, colour, item_type, delete)
    })
    .await
}

#[cfg(feature = "e2e-data-dir")]
#[tauri::command]
pub async fn e2e_write_filed(
    app: tauri::AppHandle,
    space: String,
    kind: String,
    id: String,
    name: String,
    parent: Option<String>,
) -> CommandResult<String> {
    with_account(app, "e2e", move |db, account| {
        quarantine::e2e_write_filed(db, account, space, kind, id, name, parent)
    })
    .await
}

#[cfg(feature = "e2e-data-dir")]
#[tauri::command]
pub async fn e2e_later_colour(
    app: tauri::AppHandle,
    kind: String,
    row_id: String,
) -> CommandResult<(Option<String>, Option<String>)> {
    with_account(app, "e2e", move |db, account| {
        quarantine::e2e_later_colour(db, account, kind, row_id)
    })
    .await
}
