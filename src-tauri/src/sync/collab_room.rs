//! The live-collab room commands over [`mindstream_sync_core::sync::collab_room`].

use mindstream_sync_core::sync::collab_room::{self, RoomInfo};
use tauri::{AppHandle, Manager};

use crate::db::Db;
use crate::error::CommandResult;

use super::catch_blocking_panic;

#[tauri::command]
pub async fn note_room_ticket(
    app: AppHandle,
    collection: String,
    item: String,
) -> CommandResult<Option<String>> {
    if !collab_room::valid_room_uid(&collection) || !collab_room::valid_room_uid(&item) {
        return Err("note_room_ticket: malformed room".to_string().into());
    }
    if !crate::auth::has_session(&app) {
        return Ok(None);
    }
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    Ok(
        tauri::async_runtime::spawn_blocking(move || -> Result<Option<String>, String> {
            let _job = job;
            catch_blocking_panic("room_ticket", || {
                let Some(account) =
                    crate::auth::try_restore(&app).map_err(|e| format!("restore session: {e}"))?
                else {
                    return Ok(None);
                };
                collab_room::room_ticket(&account, &collection, &item)
            })
        })
        .await
        .map_err(|e| format!("note_room_ticket task: {e}"))??,
    )
}

#[tauri::command]
pub async fn note_room_info(
    app: AppHandle,
    db: tauri::State<'_, Db>,
    id: String,
) -> CommandResult<Option<RoomInfo>> {
    // Live collab needs the sync server: no session, no room.
    if !crate::auth::has_session(&app) {
        return Ok(None);
    }
    let Some((col_uid, note_uid)) = collab_room::room_of(&db, &id).map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };

    // Restore the account and fetch the item on the blocking pool: the
    // client library blocks, and its runtime must not be dropped on an async
    // worker. Only plain values leave the closure.
    let app_for_blocking = app.clone();
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    Ok(
        tauri::async_runtime::spawn_blocking(move || -> Result<Option<RoomInfo>, String> {
            let _job = job;
            catch_blocking_panic("room_info", || {
                let account = match crate::auth::try_restore(&app_for_blocking)
                    .map_err(|e| format!("restore session: {e}"))?
                {
                    Some(a) => a,
                    None => return Ok(None),
                };
                let db = app_for_blocking.state::<Db>();
                let seal = crate::auth::room_key_seal(&app_for_blocking);
                collab_room::room_info(&db, &account, seal.as_ref(), &id, col_uid, note_uid)
            })
        })
        .await
        .map_err(|e| format!("note_room_info task: {e}"))??,
    )
}
