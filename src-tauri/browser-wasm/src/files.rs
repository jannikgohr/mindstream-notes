//! Attachment bytes between the page and the vault, without JSON. Wasm memory
//! never shrinks, so a file is held there only while SQLite needs it whole.

use js_sys::{Array, Function, Object, Reflect, Uint8Array};
use mindstream_storage_core::assets;
use mindstream_storage_core::error::{AppError, AppResult};
use rusqlite::{params, Connection};
use wasm_bindgen::prelude::*;

const CHUNK_BYTES: usize = 1 << 20;

#[wasm_bindgen]
extern "C" {
    pub type Blob;
    #[wasm_bindgen(method, getter)]
    fn size(this: &Blob) -> f64;
    #[wasm_bindgen(method)]
    fn slice(this: &Blob, start: f64, end: f64) -> Blob;

    type FileReaderSync;
    #[wasm_bindgen(constructor)]
    fn new() -> FileReaderSync;
    #[wasm_bindgen(method, catch, js_name = readAsArrayBuffer)]
    fn read(this: &FileReaderSync, blob: &Blob) -> Result<JsValue, JsValue>;
}

fn no_memory() -> JsValue {
    crate::command_error(AppError::InvalidArg(
        "There is not enough memory for this file".into(),
    ))
}

/// The bytes of a file the page handed over. Throws the browser's own error
/// if it can no longer be read.
pub fn read(file: &Blob) -> Result<Vec<u8>, JsValue> {
    let size = file.size() as usize;
    let mut bytes = Vec::new();
    // A failed allocation would otherwise end the worker.
    bytes.try_reserve_exact(size).map_err(|_| no_memory())?;
    let reader = FileReaderSync::new();
    while bytes.len() < size {
        let start = bytes.len();
        let end = size.min(start + CHUNK_BYTES);
        let chunk = Uint8Array::new(&reader.read(&file.slice(start as f64, end as f64))?);
        if chunk.length() as usize != end - start {
            return Err(crate::command_error(AppError::InvalidArg(
                "The file changed while it was read".into(),
            )));
        }
        bytes.resize(end, 0);
        chunk.copy_to(&mut bytes[start..]);
    }
    Ok(bytes)
}

/// A buffer outside Wasm memory, or `None` if the browser has no room for it.
pub fn buffer(size: f64) -> Result<Option<Uint8Array>, JsValue> {
    let constructor: Function =
        Reflect::get(&js_sys::global(), &"Uint8Array".into())?.dyn_into()?;
    match Reflect::construct(&constructor, &Array::of1(&size.into())) {
        Ok(bytes) => Ok(Some(bytes.dyn_into()?)),
        Err(_) => Ok(None),
    }
}

/// The attachment `id` as the note `note_id` shows it: its summary as JSON and
/// its bytes, in a buffer the worker can transfer.
pub fn fetch(conn: &Connection, note_id: &str, id: &str) -> Result<JsValue, JsValue> {
    let (summary, row, size) = find(conn, note_id, id).map_err(crate::command_error)?;
    let bytes = buffer(size)?.ok_or_else(no_memory)?;
    copy(conn, row, &bytes).map_err(crate::command_error)?;
    let answer = Object::new();
    Reflect::set(&answer, &"json".into(), &summary.into())?;
    Reflect::set(&answer, &"bytes".into(), &bytes)?;
    Ok(answer.into())
}

fn find(conn: &Connection, note_id: &str, id: &str) -> AppResult<(String, i64, f64)> {
    let summary = assets::load_summary_for_note(conn, note_id, id)?;
    let (row, size) = conn.query_row(
        "SELECT a.rowid, length(a.bytes) FROM assets a JOIN notes n ON n.space_id = a.space_id
         WHERE n.id = ?1 AND a.id = ?2",
        params![note_id, id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let summary = serde_json::to_string(&summary)
        .map_err(|e| AppError::InvalidArg(format!("Cannot encode response: {e}")))?;
    Ok((summary, row, size))
}

fn copy(conn: &Connection, row: i64, bytes: &Uint8Array) -> AppResult<()> {
    let blob = conn.blob_open("main", "assets", "bytes", row, true)?;
    let mut chunk = vec![0; blob.len().min(CHUNK_BYTES)];
    for start in (0..blob.len()).step_by(CHUNK_BYTES) {
        let end = blob.len().min(start + CHUNK_BYTES);
        let part = &mut chunk[..end - start];
        blob.read_at_exact(part, start)?;
        bytes.subarray(start as u32, end as u32).copy_from(part);
    }
    Ok(())
}
