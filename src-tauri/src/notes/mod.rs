//! Tauri adapters for shared note storage.
use crate::db::{save_in_turn, Db};
use crate::error::{AppResult, CommandResult};
pub use mindstream_storage_core::notes::*;
use rusqlite::Connection;
#[cfg(test)]
use std::str::FromStr;
pub fn list(conn: &Connection, include_trashed: bool) -> AppResult<Vec<NoteSummary>> {
    mindstream_storage_core::notes::list(conn, include_trashed).map_err(Into::into)
}

pub fn load_yrs_state(conn: &Connection, id: &str) -> AppResult<Vec<u8>> {
    mindstream_storage_core::notes::load_yrs_state(conn, id).map_err(Into::into)
}

pub fn load(conn: &Connection, id: &str) -> AppResult<Note> {
    mindstream_storage_core::notes::load(conn, id).map_err(Into::into)
}

pub fn save_yrs_state(conn: &mut Connection, id: &str, bytes: &[u8]) -> AppResult<bool> {
    mindstream_storage_core::notes::save_yrs_state(conn, id, bytes).map_err(Into::into)
}

pub fn create(conn: &Connection, input: CreateNote) -> AppResult<Note> {
    mindstream_storage_core::notes::create(conn, input).map_err(Into::into)
}

pub fn update(conn: &mut Connection, input: UpdateNote) -> AppResult<Note> {
    mindstream_storage_core::notes::update(conn, input).map_err(Into::into)
}

pub fn save(conn: &mut Connection, input: UpdateNote) -> AppResult<SavedNote> {
    mindstream_storage_core::notes::save(conn, input).map_err(Into::into)
}

pub fn trash(conn: &Connection, id: &str) -> AppResult<()> {
    mindstream_storage_core::notes::trash(conn, id).map_err(Into::into)
}

pub fn restore(conn: &Connection, id: &str) -> AppResult<()> {
    mindstream_storage_core::notes::restore(conn, id).map_err(Into::into)
}

pub fn purge(conn: &Connection, id: &str) -> AppResult<()> {
    mindstream_storage_core::notes::purge(conn, id).map_err(Into::into)
}

// ---------- Tauri commands ----------

/// Without `around` it reads every Markdown body, so it runs off the main
/// thread: a vault of tens of thousands of notes would stall the window for
/// the length of it.
#[tauri::command]
pub async fn list_note_links<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    around: Option<mindstream_storage_core::note_links::Around>,
) -> CommandResult<Vec<mindstream_storage_core::note_links::NoteLinks>> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Db>()
            .with_conn(|c| mindstream_storage_core::note_links::read(c, around).map_err(Into::into))
            .map_err(Into::into)
    })
    .await
    .map_err(|e| crate::error::CommandError::task(format!("Note link scan task: {e}")))?
}

/// Which of `ids` name a note deleted for good, for the links that name them.
#[tauri::command]
pub fn deleted_notes_among(
    db: tauri::State<'_, Db>,
    ids: Vec<String>,
) -> CommandResult<Vec<String>> {
    db.read(|c| mindstream_storage_core::deleted_notes::among(c, &ids).map_err(Into::into))
        .map_err(Into::into)
}

#[tauri::command]
pub fn list_notes(
    db: tauri::State<'_, Db>,
    include_trashed: Option<bool>,
) -> CommandResult<Vec<NoteSummary>> {
    db.with_conn(|c| list(c, include_trashed.unwrap_or(false)))
        .map_err(Into::into)
}

#[tauri::command]
pub fn load_note(db: tauri::State<'_, Db>, id: String) -> CommandResult<Note> {
    db.read(|c| load(c, &id)).map_err(Into::into)
}

#[tauri::command]
pub async fn create_note<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    input: CreateNote,
    source_note_id: Option<String>,
) -> CommandResult<Note> {
    save_in_turn(app, move |db| {
        db.with_conn(|c| match source_note_id {
            Some(source) => {
                mindstream_storage_core::notes::create_from(c, input, &source).map_err(Into::into)
            }
            None => create(c, input),
        })
    })
    .await
}

#[tauri::command]
pub async fn save_note<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    input: UpdateNote,
) -> CommandResult<SavedNote> {
    save_in_turn(app, move |db| db.with_conn_mut(|c| save(c, input))).await
}

/// [`save_note`] with the state as bytes behind the rest of the input. As a
/// JSON number array it held up typing in a large note.
#[tauri::command]
pub async fn save_note_bytes<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    request: tauri::ipc::Request<'_>,
) -> CommandResult<SavedNote> {
    let (mut input, state) = crate::assets::binary::decode::<UpdateNote>(request.body())?;
    input.yrs_state = Some(state);
    save_note(app, input).await
}

#[tauri::command]
pub async fn convert_note<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: String,
    folio: bool,
) -> CommandResult<Note> {
    save_in_turn(app, move |db| {
        db.with_conn_mut(|c| {
            mindstream_storage_core::notes::convert(c, &id, folio).map_err(Into::into)
        })
    })
    .await
}

#[tauri::command]
pub async fn trash_note<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: String,
) -> CommandResult<()> {
    save_in_turn(app, move |db| db.with_conn(|c| trash(c, &id))).await
}

#[tauri::command]
pub async fn restore_note<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: String,
) -> CommandResult<()> {
    save_in_turn(app, move |db| db.with_conn(|c| restore(c, &id))).await
}

#[tauri::command]
pub async fn purge_note<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: String,
) -> CommandResult<()> {
    crate::db::in_turn(app, move |db| db.with_conn(|c| purge(c, &id))).await
}

#[tauri::command]
pub fn set_note_favourite(
    db: tauri::State<'_, Db>,
    id: String,
    favourite: bool,
) -> CommandResult<()> {
    db.with_conn(|c| {
        mindstream_storage_core::favourites::set(c, &id, favourite).map_err(Into::into)
    })
    .map_err(Into::into)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
use crate::error::AppError;
#[cfg(test)]
use rusqlite::params;
