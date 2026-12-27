//! Tauri adapters for shared folder storage.
use crate::db::{save_in_turn, Db};
use crate::error::{AppResult, CommandResult};
pub use mindstream_storage_core::collections::*;
use rusqlite::Connection;
pub fn list(conn: &Connection) -> AppResult<Vec<Collection>> {
    mindstream_storage_core::collections::list(conn).map_err(Into::into)
}

pub fn create(conn: &Connection, input: CreateCollection) -> AppResult<Collection> {
    mindstream_storage_core::collections::create(conn, input).map_err(Into::into)
}

pub fn get(conn: &Connection, id: &str) -> AppResult<Collection> {
    mindstream_storage_core::collections::get(conn, id).map_err(Into::into)
}

pub fn update(conn: &Connection, input: UpdateCollection) -> AppResult<Collection> {
    mindstream_storage_core::collections::update(conn, input).map_err(Into::into)
}

pub fn delete(conn: &Connection, id: &str) -> AppResult<()> {
    mindstream_storage_core::collections::delete(conn, id).map_err(Into::into)
}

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
