//! Turns a copy of the vault's file into the database and manifest of a backup.
//! This runs in a worker of its own with the database in memory, so the vault's
//! worker goes on meanwhile and the copy never reaches the disk: it still holds
//! what a backup leaves out.

use std::collections::{BTreeMap, BTreeSet};

use js_sys::Uint8Array;
use mindstream_storage_core::error::AppError;
use mindstream_storage_core::{asset_hash, backup};
use rusqlite::Connection;
use serde::Serialize;
use sqlite_wasm_rs::{MemVfsUtil, WasmOsCallback};
use wasm_bindgen::prelude::*;

use crate::{command_error, error, to_js_json};

const SNAPSHOT: &str = "backup.sqlite3";

pub fn no_memory() -> JsValue {
    command_error(AppError::InvalidArg(
        "There is not enough memory to back up this vault. Use Export vault instead.".into(),
    ))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    manifest: String,
    filename: String,
    counts: backup::Counts,
    account_present: bool,
}

struct Copy {
    from: Uint8Array,
    at: u32,
}

impl std::io::Read for Copy {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let part = self
            .from
            .subarray(self.at, self.at.saturating_add(into.len() as u32));
        let length = part.length();
        part.copy_to(&mut into[..length as usize]);
        self.at += length;
        Ok(length as usize)
    }
}

/// The vault's database in memory, as it was when it was copied.
#[wasm_bindgen]
pub struct VaultCopy(Connection);

#[wasm_bindgen]
pub struct BackupFile {
    report: Report,
    database: Vec<u8>,
}

#[wasm_bindgen]
impl VaultCopy {
    /// Takes in what `BrowserDatabase::backup` returned. The caller can let go
    /// of it afterwards.
    pub fn open(vault: Uint8Array) -> Result<VaultCopy, JsValue> {
        let size = vault.length() as usize;
        let mut copy = Connection::open_in_memory().map_err(error)?;
        copy.deserialize_read_exact("main", Copy { from: vault, at: 0 }, size, false)
            .map_err(|err| match err.sqlite_error_code() {
                Some(rusqlite::ErrorCode::OutOfMemory) => no_memory(),
                _ => error(err),
            })?;
        Ok(Self(copy))
    }

    pub fn into_backup(self) -> Result<BackupFile, JsValue> {
        let Self(mut copy) = self;
        copy.execute_batch(
            "DROP TABLE IF EXISTS browser_write_receipts;
             DROP TABLE IF EXISTS browser_import_receipts;",
        )
        .map_err(error)?;
        backup::leave_device_secrets_out(&copy).map_err(command_error)?;
        // A browser ships no plugins, so none of them count as built in here.
        backup::sanitize_snapshot(&mut copy, &BTreeSet::new(), &BTreeMap::new())
            .map_err(command_error)?;
        let mut manifest =
            backup::Manifest::for_snapshot(&copy, env!("CARGO_PKG_VERSION"), None, None, None)
                .map_err(command_error)?;
        // Last, so that nothing deleted, here or in the vault before, is left
        // in free space of the file.
        copy.execute(&format!("VACUUM INTO '{SNAPSHOT}'"), [])
            .map_err(error)?;
        copy.close().map_err(|(_, err)| error(err))?;

        let files = MemVfsUtil::<WasmOsCallback>::new();
        let database = files.export_db(SNAPSHOT).map_err(error)?;
        files.delete_db(SNAPSHOT);
        manifest.data_db_sha256 = Some(asset_hash::content_hash(&database));
        Ok(BackupFile {
            report: Report {
                manifest: serde_json::to_string_pretty(&manifest).map_err(error)?,
                filename: backup::suggested_filename(),
                counts: manifest.contents.counts,
                account_present: manifest.account_present_at_export,
            },
            database,
        })
    }
}

#[wasm_bindgen]
impl BackupFile {
    /// What goes into the zip besides the database, and what the page shows.
    pub fn report(&self) -> Result<JsValue, JsValue> {
        to_js_json(&self.report)
    }

    /// The database where it lies in Wasm memory, to save a copy of up to
    /// 1 GiB. Any later call into this module can move it.
    pub fn database(&self) -> Uint8Array {
        // SAFETY: the worker only reads the view, and calls nothing in this
        // module until it is done with it.
        unsafe { Uint8Array::view(&self.database) }
    }
}
