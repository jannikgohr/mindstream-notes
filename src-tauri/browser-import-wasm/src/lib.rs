//! Lazy-loaded Wasm module for browser note imports (Markdown/Obsidian,
//! Evernote `.enex`, Joplin `.jex`). Split out of `mindstream-browser-wasm` so
//! `html5ever`, `encoding_rs`, `icu_*`, `yaml-rust2`, `quick-xml`, `tar` and
//! `md-5` are not downloaded or compiled during app startup.
#![cfg(target_arch = "wasm32")]

mod picked_files;

use std::sync::atomic::AtomicBool;

use mindstream_storage_core::error::AppError;
use mindstream_storage_core::{import, migrations};
use picked_files::{BrowserFiles, PickedFiles};
use rusqlite::Connection;
use serde::Serialize;
use sqlite_wasm_vfs::sahpool::{install, OpfsSAHPoolCfg};
use wasm_bindgen::prelude::*;

const POOL_CAPACITY: u32 = 8;

#[derive(Serialize)]
struct StorageError<'a> {
    code: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
}

fn to_js_json<T: Serialize>(value: &T) -> Result<JsValue, JsValue> {
    let text =
        serde_json::to_string(value).map_err(|_| JsValue::from_str("Cannot encode JSON value"))?;
    js_sys::JSON::parse(&text)
}

fn error(message: impl std::fmt::Display) -> JsValue {
    to_js_json(&StorageError {
        code: "database",
        message: message.to_string(),
        reason: None,
    })
    .unwrap_or_else(|_| JsValue::from_str("Could not encode storage error"))
}

fn command_error(err: AppError) -> JsValue {
    let code = match &err {
        AppError::Db(_) => "database",
        AppError::Io(_) => "io",
        AppError::NotFound(_) => "notFound",
        AppError::InvalidArg(_) => "invalidArgument",
        AppError::Refused { .. } | AppError::OverLimit { .. } | AppError::ServerRefused { .. } => {
            "refused"
        }
    };
    let reason = match &err {
        AppError::Refused { reason, .. } => Some(*reason),
        AppError::OverLimit { reason, .. } | AppError::ServerRefused { reason, .. } => {
            Some(reason.as_str())
        }
        _ => None,
    };
    to_js_json(&StorageError {
        code,
        message: err.to_string(),
        reason,
    })
    .unwrap_or_else(|_| JsValue::from_str("Cannot encode storage error"))
}

/// Work out which format the user picked. `name` is the folder's or the
/// file's, and `single` says which of the two they chose.
#[wasm_bindgen]
pub fn import_detect(picked: PickedFiles, name: &str, single: bool) -> Result<JsValue, JsValue> {
    let (kind, suggested_name) = if single {
        let kind = import::detect::detect_file_kind(name).ok_or_else(|| {
            command_error(AppError::InvalidArg(
                "pick a folder of notes, an Evernote .enex file, or a Joplin .jex export".into(),
            ))
        })?;
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        (kind, stem)
    } else {
        let files = BrowserFiles::new(picked);
        (import::detect::detect_directory_kind(&files), name)
    };
    to_js_json(&import::DetectedSource {
        kind,
        path: name.to_string(),
        suggested_name: suggested_name.to_string(),
    })
}

/// Run an import as one transaction against the paused vault pool in
/// `directory`. Releases the VFS before returning so the main storage module
/// can resume on the same OPFS directory.
#[wasm_bindgen]
pub async fn import_notes(
    directory: String,
    vfs_name: String,
    picked: PickedFiles,
    name: String,
    options_json: String,
    on_progress: js_sys::Function,
    receipt_token: Option<String>,
) -> Result<JsValue, JsValue> {
    let options: import::ImportOptions = serde_json::from_str(&options_json).map_err(error)?;
    let cfg = OpfsSAHPoolCfg {
        directory,
        vfs_name,
        initial_capacity: POOL_CAPACITY,
        ..Default::default()
    };
    let pool = install::<sqlite_wasm_rs::WasmOsCallback>(&cfg, true)
        .await
        .map_err(error)?;
    if pool.get_capacity() < POOL_CAPACITY {
        if let Err(err) = pool.reserve_minimum_capacity(POOL_CAPACITY).await {
            let _ = pool.pause_vfs();
            return Err(error(err));
        }
    }
    let outcome = (|| {
        let mut conn = Connection::open("notes.sqlite3").map_err(error)?;
        migrations::run(&mut conn).map_err(command_error)?;
        conn.pragma_update(None, "journal_mode", "DELETE")
            .map_err(error)?;
        conn.pragma_update(None, "synchronous", "FULL")
            .map_err(error)?;
        if receipt_token.is_some() {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS browser_import_receipts (
                    token TEXT PRIMARY KEY,
                    report TEXT NOT NULL
                 ) STRICT;
                 DELETE FROM browser_import_receipts;",
            )
            .map_err(error)?;
        }
        let files = BrowserFiles::new(picked);
        let kind = match options.kind {
            Some(kind) => kind,
            None => import::detect::detect_file_kind(&name)
                .unwrap_or_else(|| import::detect::detect_directory_kind(&files)),
        };
        let files = import::open_files(kind, Box::new(files), &name).map_err(command_error)?;
        let mut source = import::build_source(kind, files, &name);
        let report = import::run_import_in_one_transaction_with(
            &mut conn,
            source.as_mut(),
            &options,
            &AtomicBool::new(false),
            |progress| {
                if let Ok(progress) = to_js_json(&progress) {
                    let _ = on_progress.call1(&JsValue::NULL, &progress);
                }
            },
            |tx, report| {
                if let Some(token) = receipt_token.as_deref() {
                    let encoded = serde_json::to_string(report)
                        .map_err(|err| AppError::InvalidArg(err.to_string()))?;
                    tx.execute(
                        "INSERT OR REPLACE INTO browser_import_receipts (token, report)
                         VALUES (?1, ?2)",
                        [token, encoded.as_str()],
                    )?;
                }
                Ok(())
            },
        )
        .map_err(command_error)?;
        let _ = conn.close();
        to_js_json(&report)
    })();
    let _ = pool.pause_vfs();
    outcome
}
