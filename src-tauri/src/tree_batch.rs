//! Native adapters for shared tree batch storage.
use crate::db::in_turn;
use crate::error::{AppResult, CommandResult};
pub use mindstream_storage_core::tree_batch::*;
use mindstream_storage_core::tree_change::{self, TreeChange};
use rusqlite::Connection;
use tauri::{AppHandle, Runtime};

pub fn move_many_items(
    conn: &mut Connection,
    items: Vec<TreeItemRef>,
    target_collection_id: Option<String>,
) -> AppResult<BatchCounts> {
    mindstream_storage_core::tree_batch::move_many_items(conn, items, target_collection_id)
        .map_err(Into::into)
}

pub fn trash_many_items(conn: &mut Connection, items: Vec<TreeItemRef>) -> AppResult<BatchCounts> {
    mindstream_storage_core::tree_batch::trash_many_items(conn, items).map_err(Into::into)
}

pub fn restore_many_items(
    conn: &mut Connection,
    items: Vec<TreeItemRef>,
) -> AppResult<BatchCounts> {
    mindstream_storage_core::tree_batch::restore_many_items(conn, items).map_err(Into::into)
}

pub fn purge_many_items(conn: &mut Connection, items: Vec<TreeItemRef>) -> AppResult<BatchCounts> {
    mindstream_storage_core::tree_batch::purge_many_items(conn, items).map_err(Into::into)
}

#[tauri::command]
pub async fn move_many<R: Runtime>(
    app: AppHandle<R>,
    items: Vec<TreeItemRef>,
    target_collection_id: Option<String>,
) -> CommandResult<TreeChange> {
    in_turn(app, move |db| {
        db.with_conn_mut(|c| Ok(tree_change::move_many(c, items, target_collection_id)?))
    })
    .await
}

#[tauri::command]
pub async fn trash_many<R: Runtime>(
    app: AppHandle<R>,
    items: Vec<TreeItemRef>,
) -> CommandResult<TreeChange> {
    in_turn(app, move |db| {
        db.with_conn_mut(|c| Ok(tree_change::trash_many(c, items)?))
    })
    .await
}

#[tauri::command]
pub async fn restore_many<R: Runtime>(
    app: AppHandle<R>,
    items: Vec<TreeItemRef>,
) -> CommandResult<TreeChange> {
    in_turn(app, move |db| {
        db.with_conn_mut(|c| Ok(tree_change::restore_many(c, items)?))
    })
    .await
}

#[tauri::command]
pub async fn purge_many<R: Runtime>(
    app: AppHandle<R>,
    items: Vec<TreeItemRef>,
) -> CommandResult<TreeChange> {
    in_turn(app, move |db| {
        db.with_conn_mut(|c| Ok(tree_change::purge_many(c, items)?))
    })
    .await
}

#[cfg(test)]
mod tests;

#[cfg(test)]
use crate::{collections, db::Db, notes};
#[cfg(test)]
use rusqlite::params;

#[cfg(test)]
use crate::error::AppError;
