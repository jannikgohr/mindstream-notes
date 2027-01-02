//! Tauri adapters for shared attachment storage.
use crate::db::Db;
use crate::error::CommandResult;
use crate::notes::Note;
pub use mindstream_storage_core::assets::*;
pub mod binary;
#[cfg(test)]
use crate::error::{AppError, AppResult};
#[cfg(test)]
use rusqlite::{params, Connection};

/// The attachment `id` of the one space that has it, for a test.
#[cfg(test)]
pub fn load_only_for_tests(conn: &Connection, id: &str) -> AppResult<Asset> {
    let space: String = conn.query_row(
        "SELECT space_id FROM assets WHERE id = ?1",
        params![id],
        |r| r.get(0),
    )?;
    mindstream_storage_core::assets::load(conn, &space, id)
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
