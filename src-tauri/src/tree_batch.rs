//! Native adapters for shared tree batch storage.
use crate::db::in_turn;
use crate::error::CommandResult;
pub use mindstream_storage_core::tree_batch::*;
use mindstream_storage_core::tree_change::{self, TreeChange};
use tauri::{AppHandle, Runtime};

#[tauri::command]
pub async fn move_many<R: Runtime>(
    app: AppHandle<R>,
    items: Vec<TreeItemRef>,
    target_collection_id: Option<String>,
) -> CommandResult<TreeChange> {
    in_turn(app, move |db| {
        db.with_conn_mut(|c| tree_change::move_many(c, items, target_collection_id))
    })
    .await
}

#[tauri::command]
pub async fn trash_many<R: Runtime>(
    app: AppHandle<R>,
    items: Vec<TreeItemRef>,
) -> CommandResult<TreeChange> {
    in_turn(app, move |db| {
        db.with_conn_mut(|c| tree_change::trash_many(c, items))
    })
    .await
}

#[tauri::command]
pub async fn restore_many<R: Runtime>(
    app: AppHandle<R>,
    items: Vec<TreeItemRef>,
) -> CommandResult<TreeChange> {
    in_turn(app, move |db| {
        db.with_conn_mut(|c| tree_change::restore_many(c, items))
    })
    .await
}

#[tauri::command]
pub async fn purge_many<R: Runtime>(
    app: AppHandle<R>,
    items: Vec<TreeItemRef>,
) -> CommandResult<TreeChange> {
    in_turn(app, move |db| {
        db.with_conn_mut(|c| tree_change::purge_many(c, items))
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
