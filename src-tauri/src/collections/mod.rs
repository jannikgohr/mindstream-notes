//! Tauri adapters for shared folder storage.
use crate::db::{save_in_turn, Db};
use crate::error::CommandResult;
pub use mindstream_storage_core::collections::*;

#[tauri::command]
pub fn list_collections(db: tauri::State<'_, Db>) -> CommandResult<Vec<Collection>> {
    db.with_conn(list).map_err(Into::into)
}

#[tauri::command]
pub async fn create_collection<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    input: CreateCollection,
) -> CommandResult<Collection> {
    save_in_turn(app, move |db| db.with_conn(|c| create(c, input))).await
}

#[tauri::command]
pub async fn update_collection<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    input: UpdateCollection,
) -> CommandResult<Collection> {
    // One transaction, so a move the re-home refuses (a demo note heading
    // into a shared folder) leaves the folder where it was.
    save_in_turn(app, move |db| {
        db.with_conn_mut(|c| {
            let tx = c.transaction()?;
            let folder = update(&tx, input)?;
            tx.commit()?;
            Ok(folder)
        })
    })
    .await
}

#[tauri::command]
pub async fn delete_collection<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: String,
) -> CommandResult<()> {
    crate::db::in_turn(app, move |db| db.with_conn(|c| delete(c, &id))).await
}

#[cfg(test)]
mod tests;

#[cfg(test)]
use crate::error::AppError;
#[cfg(test)]
use rusqlite::params;
