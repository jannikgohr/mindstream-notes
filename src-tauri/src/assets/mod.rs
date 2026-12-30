//! Tauri adapters for shared attachment storage.
use crate::db::Db;
use crate::error::{AppResult, CommandResult};
use crate::notes::Note;
pub use mindstream_storage_core::assets::*;
use rusqlite::Connection;
use std::collections::HashMap;
pub mod binary;
#[cfg(test)]
use crate::error::AppError;
#[cfg(test)]
use rusqlite::params;
pub fn import_ink_pdf_note_inner(conn: &Connection, input: ImportInkPdfNote) -> AppResult<Note> {
    mindstream_storage_core::assets::import_ink_pdf_note_inner(conn, input).map_err(Into::into)
}

pub fn store_deduped(
    conn: &Connection,
    note_id: &str,
    mime_type: &str,
    bytes: &[u8],
) -> AppResult<StoredAsset> {
    mindstream_storage_core::assets::store_deduped(conn, note_id, mime_type, bytes)
        .map_err(Into::into)
}

pub fn upload(conn: &Connection, input: UploadAsset) -> AppResult<Asset> {
    mindstream_storage_core::assets::upload(conn, input).map_err(Into::into)
}

pub fn upload_with_id(conn: &Connection, id: String, input: UploadAsset) -> AppResult<Asset> {
    mindstream_storage_core::assets::upload_with_id(conn, id, input).map_err(Into::into)
}

pub fn add_ref(conn: &Connection, asset_id: &str, note_id: &str) -> AppResult<()> {
    mindstream_storage_core::assets::add_ref(conn, asset_id, note_id).map_err(Into::into)
}

pub fn register_body_refs(conn: &Connection, note_id: &str, body: &str) -> AppResult<()> {
    mindstream_storage_core::assets::register_body_refs(conn, note_id, body).map_err(Into::into)
}

pub fn release_note_assets(conn: &Connection, note_id: &str) -> AppResult<usize> {
    mindstream_storage_core::assets::release_note_assets(conn, note_id).map_err(Into::into)
}

pub fn import_pdf_note_inner(conn: &Connection, input: ImportPdfNote) -> AppResult<Note> {
    mindstream_storage_core::assets::import_pdf_note_inner(conn, input).map_err(Into::into)
}

pub fn load_for_note(conn: &Connection, note_id: &str, id: &str) -> AppResult<Asset> {
    mindstream_storage_core::assets::load_for_note(conn, note_id, id).map_err(Into::into)
}

/// The attachment `id` of the one space that has it, for a test.
#[cfg(test)]
pub fn load_only_for_tests(conn: &Connection, id: &str) -> AppResult<Asset> {
    let space: String = conn.query_row(
        "SELECT space_id FROM assets WHERE id = ?1",
        params![id],
        |r| r.get(0),
    )?;
    mindstream_storage_core::assets::load(conn, &space, id).map_err(Into::into)
}

pub fn load_summary_for_note(
    conn: &Connection,
    note_id: &str,
    id: &str,
) -> AppResult<AssetSummary> {
    mindstream_storage_core::assets::load_summary_for_note(conn, note_id, id).map_err(Into::into)
}

pub fn asset_reference_counts(
    conn: &Connection,
    note_id: &str,
) -> AppResult<HashMap<String, usize>> {
    mindstream_storage_core::assets::asset_reference_counts(conn, note_id).map_err(Into::into)
}

pub fn purge_unreferenced_markdown_assets(conn: &Connection, note_id: &str) -> AppResult<usize> {
    mindstream_storage_core::assets::purge_unreferenced_markdown_assets(conn, note_id)
        .map_err(Into::into)
}

pub fn sweep_unreferenced_markdown_assets_inner(conn: &Connection) -> AppResult<usize> {
    mindstream_storage_core::assets::sweep_unreferenced_markdown_assets_inner(conn)
        .map_err(Into::into)
}

#[tauri::command]
pub fn import_ink_pdf_note(
    db: tauri::State<'_, Db>,
    input: ImportInkPdfNote,
) -> CommandResult<Note> {
    db.with_conn(|c| import_ink_pdf_note_inner(c, input))
        .map_err(Into::into)
}

// ---------- Tauri commands ----------

#[tauri::command]
pub fn upload_drawing_asset(db: tauri::State<'_, Db>, input: UploadAsset) -> CommandResult<Asset> {
    db.with_conn(|c| upload(c, input)).map_err(Into::into)
}

#[tauri::command]
pub async fn fetch_drawing_asset<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    note_id: String,
    id: String,
) -> CommandResult<Asset> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Db>()
            .with_conn(|c| load_for_note(c, &note_id, &id))
            .map_err(Into::into)
    })
    .await
    .map_err(|e| crate::error::CommandError::task(format!("asset task: {e}")))?
}

#[tauri::command]
pub async fn bring_inserted_assets<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    note_id: String,
    source_note_id: String,
    text: String,
) -> CommandResult<bool> {
    crate::db::save_in_turn(app, move |db| {
        db.with_conn(|c| {
            mindstream_storage_core::sharing::bring_inserted_assets(
                c,
                &note_id,
                &source_note_id,
                &text,
            )
            .map_err(Into::into)
        })
    })
    .await
}

#[tauri::command]
pub fn import_pdf_note(db: tauri::State<'_, Db>, input: ImportPdfNote) -> CommandResult<Note> {
    db.with_conn(|c| import_pdf_note_inner(c, input))
        .map_err(Into::into)
}

#[tauri::command]
pub fn sweep_unreferenced_markdown_assets(db: tauri::State<'_, Db>) -> CommandResult<usize> {
    db.with_conn(sweep_unreferenced_markdown_assets_inner)
        .map_err(Into::into)
}

#[cfg(test)]
mod tests;
