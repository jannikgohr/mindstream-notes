//! Dedicated-worker binding for the SQLite compatibility proof.
#![cfg(target_arch = "wasm32")]

mod demo;
mod picked_files;
mod receipts;
mod remote;

use mindstream_storage_core::error::AppError;
use mindstream_storage_core::import::{self, ImportFiles, ImportSourceKind};
use mindstream_storage_core::{
    asset_hash, backup, demo_notes, migrations, old_vault, proof, vault_api,
};
use picked_files::{BrowserFiles, PickedFiles};
use rusqlite::backup::{Backup, StepResult};
use rusqlite::Connection;
use serde::Serialize;
use sqlite_wasm_vfs::sahpool::{install, OpfsSAHPoolCfg, OpfsSAHPoolUtil};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::MutexGuard;

use mindstream_storage_core::db::Db;
use wasm_bindgen::prelude::*;

#[derive(Serialize)]
struct StorageError {
    code: &'static str,
    message: String,
}

fn error(message: impl std::fmt::Display) -> JsValue {
    serde_wasm_bindgen::to_value(&StorageError {
        code: "database",
        message: message.to_string(),
    })
    .unwrap_or_else(|_| JsValue::from_str("Could not encode storage error"))
}

/// Where a backup's snapshot lives while it is prepared. It takes a pool file
/// of its own, separate from the vault.
const BACKUP_SNAPSHOT: &str = "/backup-snapshot.sqlite3";

/// Where a backup waits for the user's choice in the import dialog.
const STAGED_BACKUP: &str = "/staged-backup.sqlite3";

/// Delete a scratch database along with the rollback journal a write cut off
/// halfway leaves beside it. The pool deletes exactly the name it is given,
/// and a stray journal would hold one of its few files until the next backup.
fn delete_scratch(pool: &OpfsSAHPoolUtil, name: &str) {
    let _ = pool.delete_db(name);
    let _ = pool.delete_db(&format!("{name}-journal"));
}

/// Give a database from before the baseline another name, so that a fresh one
/// is started in its place, which imports its content on the first start
/// (`old_vault`). The fresh database is made first and names the old one, so
/// that a tab closed at any step leaves either the old database in place or
/// a fresh one that still knows what to import. A database of a newer app
/// stays, and opening it fails.
fn set_aside_obsolete(
    pool: &OpfsSAHPoolUtil,
    name: &str,
) -> Result<(), mindstream_storage_core::error::AppError> {
    let staged = format!("{name}.new");
    let failed = |err| AppError::InvalidArg(format!("set the old database aside: {err}"));
    if pool.exists(&staged).unwrap_or(false) {
        if pool.exists(name).unwrap_or(false) {
            delete_scratch(pool, &staged);
        } else {
            pool.rename_db(&staged, name).map_err(failed)?;
            return Ok(());
        }
    }
    if !pool.exists(name).unwrap_or(false) {
        return Ok(());
    }
    // Opening it rolls back a write that was interrupted, journal and all.
    let conn = Connection::open(name)?;
    if migrations::lineage(&conn)? != migrations::Lineage::Obsolete {
        return Ok(());
    }
    conn.close().map_err(|(_, err)| err)?;
    let aside = format!("obsolete-{}-{name}", chrono::Utc::now().timestamp_millis());
    let mut fresh = Connection::open(&staged)?;
    migrations::run(&mut fresh)?;
    old_vault::mark_pending(&fresh, &aside)?;
    fresh.close().map_err(|(_, err)| err)?;
    pool.rename_db(name, &aside).map_err(failed)?;
    pool.rename_db(&staged, name).map_err(failed)?;
    Ok(())
}

/// A restore holds the vault, a staged backup and a safety snapshot at once,
/// and each can need a journal, and a database set aside takes one more. The
/// pool's default of 6 would not be enough.
const POOL_CAPACITY: u32 = 8;

/// The snapshot is read into Wasm memory whole, and a failed allocation aborts
/// the worker, so a larger vault gets a clear refusal instead.
const MAX_BACKUP_BYTES: i64 = 1 << 30;

/// What this device calls itself to the server: the app, the browser and
/// the system, as the page reads them.
#[wasm_bindgen]
pub fn set_device_name(name: String) {
    mindstream_sync_core::device::set_name(name);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BrowserBackup {
    manifest: String,
    filename: String,
    counts: backup::Counts,
    account_present: bool,
}

/// Which pool a worker opens. Each has its own OPFS directory and lock.
#[derive(Clone, Copy)]
enum Store<'a> {
    Proof,
    /// The browser's first vault, from before there could be several.
    Vault,
    Named(&'a str),
    /// A test vault, and the app's language for its sample notes.
    Test(&'a str, Option<&'a str>),
}

/// Matches `isTestVaultId` in src/lib/browser/namespace.ts.
fn check_vault_id(id: &str) -> Result<(), JsValue> {
    let valid = !id.is_empty()
        && id.len() <= 48
        && (id.as_bytes()[0].is_ascii_lowercase() || id.as_bytes()[0].is_ascii_digit())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if valid {
        Ok(())
    } else {
        Err(command_error(AppError::InvalidArg(
            "Invalid browser vault identifier".into(),
        )))
    }
}

#[wasm_bindgen]
pub struct BrowserDatabase {
    /// Shared with the sync running beside the queue, see `remote`.
    conn: Option<Rc<Db>>,
    remote: Rc<remote::Remote>,
    pool: OpfsSAHPoolUtil,
    /// The token of the backup in `STAGED_BACKUP`, if one is waiting.
    staged: Option<String>,
}

#[wasm_bindgen]
impl BrowserDatabase {
    /// The worker must hold the origin's pool lock before calling this.
    pub async fn open() -> Result<BrowserDatabase, JsValue> {
        Self::open_database(Store::Proof).await
    }

    pub async fn open_vault() -> Result<BrowserDatabase, JsValue> {
        Self::open_database(Store::Vault).await
    }

    /// A vault the user created besides the first. The worker holds its lock.
    pub async fn open_named_vault(id: String) -> Result<BrowserDatabase, JsValue> {
        check_vault_id(&id)?;
        Self::open_database(Store::Named(&id)).await
    }

    pub async fn open_test_vault(
        id: String,
        language: Option<String>,
    ) -> Result<BrowserDatabase, JsValue> {
        check_vault_id(&id)?;
        Self::open_database(Store::Test(&id, language.as_deref())).await
    }

    pub fn invoke(
        &mut self,
        request: JsValue,
        recovery_token: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let request = serde_wasm_bindgen::from_value::<vault_api::VaultRequest>(request)
            .map_err(|e| command_error(AppError::InvalidArg(e.to_string())))?;
        let note_id = match &request {
            vault_api::VaultRequest::SaveNote { input } => Some(input.id.as_str()),
            vault_api::VaultRequest::DrawingSaveInkState { note_id, .. } => Some(note_id.as_str()),
            _ => None,
        };
        let write = match recovery_token.as_deref() {
            Some(token) if !token.is_empty() && token.len() <= 128 => Some((
                note_id.ok_or_else(|| {
                    command_error(AppError::InvalidArg(
                        "This operation cannot have a save receipt".into(),
                    ))
                })?,
                token,
            )),
            Some(_) => {
                return Err(command_error(AppError::InvalidArg(
                    "Invalid save receipt".into(),
                )))
            }
            None => None,
        };
        let mut conn = self.connection()?;
        receipts::context(&conn, write).map_err(error)?;
        let response = vault_api::dispatch(&mut conn, request);
        receipts::context(&conn, None).map_err(error)?;
        let response = response.map_err(command_error)?;
        // One string and JSON.parse: building the value field by field
        // crosses into JS for every key and string, which took a large
        // vault's tree listing hundreds of milliseconds.
        let text = serde_json::to_string(&response).map_err(error)?;
        js_sys::JSON::parse(&text).map_err(|_| error("Could not decode the storage response"))
    }

    /// Start a request that reaches the sync server, see `remote`. The
    /// promise settles when it is done; storage requests run meanwhile.
    pub fn remote(&self, request: JsValue) -> Result<js_sys::Promise, JsValue> {
        let request = serde_wasm_bindgen::from_value::<remote::RemoteRequest>(request)
            .map_err(|e| command_error(AppError::InvalidArg(e.to_string())))?;
        let db = self
            .conn
            .clone()
            .ok_or_else(|| error("Database is closed"))?;
        Ok(wasm_bindgen_futures::future_to_promise(remote::handle(
            db,
            self.remote.clone(),
            request,
        )))
    }

    pub fn receipt(&mut self, note_id: &str) -> Result<Option<String>, JsValue> {
        receipts::read(&*self.connection()?, note_id).map_err(error)
    }

    /// `search_notes`, calling `on_hits` with each batch as it is built.
    pub fn search(&mut self, query: &str, on_hits: &js_sys::Function) -> Result<(), JsValue> {
        mindstream_storage_core::search::search_in_batches(
            &*self.connection()?,
            query,
            &|| false,
            &mut |batch| {
                // One string and JSON.parse, as in `invoke`.
                if let Some(batch) = serde_json::to_string(&batch)
                    .ok()
                    .and_then(|text| js_sys::JSON::parse(&text).ok())
                {
                    let _ = on_hits.call1(&JsValue::NULL, &batch);
                }
            },
        )
        .map_err(command_error)
    }

    /// Proof-only interrupted-write probe. The worker must be terminated after
    /// this returns, so cache-spilled uncommitted pages require hot-journal undo.
    pub fn prepare_interrupted_write(&mut self) -> Result<(), JsValue> {
        let conn = self.connection()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS crash_probe (id INTEGER PRIMARY KEY, payload BLOB);
            DELETE FROM crash_probe;
            BEGIN;
            WITH RECURSIVE seq(id) AS (SELECT 1 UNION ALL SELECT id + 1 FROM seq WHERE id < 300)
            INSERT INTO crash_probe SELECT id, zeroblob(3000) FROM seq;
            COMMIT;
            PRAGMA cache_size = 10;
            BEGIN IMMEDIATE;
            UPDATE crash_probe SET payload = randomblob(3000);",
        )
        .map_err(error)
    }

    pub fn check_interrupted_write(&mut self) -> Result<u32, JsValue> {
        self.connection()?
            .query_row(
                "SELECT COUNT(*) FROM crash_probe WHERE payload = zeroblob(3000)",
                [],
                |r| r.get(0),
            )
            .map_err(error)
    }

    pub fn verify(&mut self) -> Result<JsValue, JsValue> {
        let report = proof::verify(&mut *self.connection()?).map_err(error)?;
        serde_wasm_bindgen::to_value(&report).map_err(error)
    }

    pub fn write(&mut self, body: &str) -> Result<(), JsValue> {
        proof::write_marker(&mut *self.connection()?, body).map_err(error)
    }

    pub fn read(&mut self) -> Result<Option<String>, JsValue> {
        proof::read_marker(&*self.connection()?).map_err(error)
    }

    pub fn old_vault_pending(&mut self) -> Result<bool, JsValue> {
        Ok(old_vault::pending(&*self.connection()?)
            .map_err(command_error)?
            .is_some())
    }

    /// Import the database a 0.4 build left, if this one waits for it. See
    /// `old_vault`; remove after 0.5.x.
    pub fn import_old_vault(&mut self) -> Result<JsValue, JsValue> {
        let pool = &self.pool;
        let mut conn = self.connection()?;
        let outcome = old_vault::run(&mut conn, |name| {
            if !pool.exists(name).unwrap_or(false) {
                return Err(AppError::NotFound(name.to_string()));
            }
            Ok(Connection::open_with_flags(
                name,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?)
        })
        .map_err(command_error)?;
        outcome
            .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
            .map_err(error)
    }

    /// A snapshot and manifest in the native backup format. A snapshot left
    /// by an interrupted backup is replaced, and nothing stays behind.
    pub fn backup(&mut self) -> Result<JsValue, JsValue> {
        delete_scratch(&self.pool, BACKUP_SNAPSHOT);
        let result = self.write_backup();
        delete_scratch(&self.pool, BACKUP_SNAPSHOT);
        result
    }

    /// Stage a backup and describe it. `entries` names everything in its zip.
    pub fn import_begin(
        &mut self,
        manifest: &str,
        entries: Vec<String>,
        database: &[u8],
    ) -> Result<JsValue, JsValue> {
        self.discard_staged();
        let preview = self.stage_backup(manifest, &entries, database);
        if preview.is_err() {
            self.discard_staged();
        }
        preview
    }

    /// Copy what the vault is missing out of the staged backup.
    pub fn import_merge(&mut self, token: &str) -> Result<JsValue, JsValue> {
        self.require_staged(token)?;
        let staged = Connection::open(STAGED_BACKUP).map_err(error)?;
        let report =
            backup::merge_into(&mut *self.connection()?, &staged).map_err(command_error)?;
        drop(staged);
        self.discard_staged();
        report
            .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
            .map_err(error)
    }

    /// Replace the vault with the staged backup and close it, so that the page
    /// reloads onto the restored data. Returns whether sync metadata was reset.
    pub fn import_restore(&mut self, token: &str, same_account: bool) -> Result<bool, JsValue> {
        self.require_staged(token)?;
        let mut staged = Connection::open(STAGED_BACKUP).map_err(error)?;
        let backup_identity =
            backup::read_account_identity(&staged, None, None).map_err(command_error)?;
        let mut live = self.connection()?;
        let live_identity =
            backup::read_account_identity(&live, None, None).map_err(command_error)?;
        let keep_sync = same_account
            && match (&backup_identity, &live_identity) {
                (Some(backup), Some(current)) => backup::same_identity(backup, current),
                _ => false,
            };
        if !keep_sync {
            backup::sanitize_for_foreign_account(&mut staged).map_err(command_error)?;
        }
        backup::sanitize_snapshot(&mut staged, &BTreeSet::new(), &BTreeMap::new())
            .map_err(command_error)?;

        // One step copies every page in one transaction on the vault, so a tab
        // that dies here rolls back through the journal to the old data. It
        // also avoids `run_to_completion`, whose sleep panics in Wasm.
        let copy = Backup::new(&staged, &mut live).map_err(error)?;
        if !matches!(copy.step(-1).map_err(error)?, StepResult::Done) {
            return Err(error("The backup could not replace the vault"));
        }
        drop(copy);
        drop(staged);
        drop(live);
        self.discard_staged();
        self.close()?;
        Ok(!keep_sync)
    }

    /// Drop the staged backup. Safe to call with a stale token.
    pub fn import_cleanup(&mut self, token: &str) {
        if self.staged.as_deref() == Some(token) {
            self.discard_staged();
        }
    }

    /// Work out which format the user picked. `name` is the folder's or the
    /// file's, and `single` says which of the two they chose.
    pub fn import_detect(
        &self,
        picked: PickedFiles,
        name: &str,
        single: bool,
    ) -> Result<JsValue, JsValue> {
        let (kind, suggested_name) = if single {
            let kind = import::detect::detect_file_kind(name).ok_or_else(|| {
                command_error(AppError::InvalidArg(
                    "pick a folder of notes, an Evernote .enex file, or a Joplin .jex export"
                        .into(),
                ))
            })?;
            let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
            (kind, stem)
        } else {
            let files = BrowserFiles::new(picked);
            (import::detect::detect_directory_kind(&files), name)
        };
        import::DetectedSource {
            kind,
            path: name.to_string(),
            suggested_name: suggested_name.to_string(),
        }
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(error)
    }

    /// Run an import as one transaction. A cancel terminates this worker, and
    /// opening the database again rolls the whole import back.
    pub fn import_notes(
        &mut self,
        picked: PickedFiles,
        name: &str,
        options: JsValue,
        on_progress: &js_sys::Function,
    ) -> Result<JsValue, JsValue> {
        let options: import::ImportOptions =
            serde_wasm_bindgen::from_value(options).map_err(error)?;
        let files = BrowserFiles::new(picked);
        let kind = match options.kind {
            Some(kind) => kind,
            None => import::detect::detect_file_kind(name)
                .unwrap_or_else(|| import::detect::detect_directory_kind(&files)),
        };
        let files = import::open_files(kind, Box::new(files), name).map_err(command_error)?;
        let mut source = import::build_source(kind, files, name);
        let report = import::run_import_in_one_transaction(
            &mut *self.connection()?,
            source.as_mut(),
            &options,
            &AtomicBool::new(false),
            |progress| {
                if let Ok(progress) =
                    progress.serialize(&serde_wasm_bindgen::Serializer::json_compatible())
                {
                    let _ = on_progress.call1(&JsValue::NULL, &progress);
                }
            },
        )
        .map_err(command_error)?;
        report
            .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
            .map_err(error)
    }

    /// The worker lets every remote call end first, so nothing else holds
    /// the connection.
    pub fn close(&mut self) -> Result<(), JsValue> {
        self.remote.sign_out_locally();
        if let Some(db) = self.conn.take() {
            let db = Rc::try_unwrap(db).map_err(|db| {
                self.conn = Some(db);
                error("A sync is still running")
            })?;
            if let Err((conn, err)) = db.into_inner().close() {
                self.conn = Some(Rc::new(Db::new(conn)));
                return Err(error(err));
            }
        }
        self.pool.pause_vfs().map_err(error)
    }
}

impl BrowserDatabase {
    async fn open_database(store: Store<'_>) -> Result<BrowserDatabase, JsValue> {
        let is_proof = matches!(store, Store::Proof);
        let (directory, vfs_name) = match store {
            Store::Proof => (".mindstream-sqlite-proof".into(), "mindstream-proof".into()),
            Store::Vault => (
                ".mindstream-browser-vault".into(),
                "mindstream-vault".into(),
            ),
            Store::Named(id) => (
                format!(".mindstream-browser-vault-{id}"),
                format!("mindstream-vault-{id}"),
            ),
            Store::Test(id, _) => (
                format!(".mindstream-browser-test-{id}"),
                format!("mindstream-test-{id}"),
            ),
        };
        let cfg = OpfsSAHPoolCfg {
            directory,
            vfs_name,
            ..Default::default()
        };
        let pool = install::<sqlite_wasm_rs::WasmOsCallback>(&cfg, true)
            .await
            .map_err(error)?;
        pool.reserve_minimum_capacity(POOL_CAPACITY)
            .await
            .map_err(error)?;
        let opened = (|| {
            let name = if is_proof {
                "proof.sqlite3"
            } else {
                "notes.sqlite3"
            };
            set_aside_obsolete(&pool, name)?;
            let mut conn = Connection::open(name)?;
            // First, so that a database of a newer app is refused before a
            // pragma writes to it.
            let before: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            let fresh = migrations::run(&mut conn)?;
            // SAH pools do not coordinate shared-memory WAL. Use durable
            // rollback journals, with all access serialized by one worker.
            conn.pragma_update(None, "journal_mode", "DELETE")?;
            conn.pragma_update(None, "synchronous", "FULL")?;
            // A vault the user creates starts empty, as in the released app.
            if fresh && !matches!(store, Store::Proof | Store::Named(_)) {
                let tx = conn.transaction()?;
                match store {
                    Store::Test("pages-demo", language) => demo::seed(&tx, language)?,
                    _ => demo_notes::seed(&tx)?,
                }
                tx.commit()?;
            }
            if !is_proof {
                receipts::install(&conn)?;
                let after: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
                // Migration content rewrites predate this connection's TEMP
                // trigger. They must not retain a previous editor's receipt.
                if before != after {
                    conn.execute("DELETE FROM browser_write_receipts", [])?;
                }
            }
            Ok::<_, mindstream_storage_core::error::AppError>(conn)
        })();
        match opened {
            Ok(conn) => {
                // A backup or import left here by a closed tab has no owner.
                delete_scratch(&pool, BACKUP_SNAPSHOT);
                delete_scratch(&pool, STAGED_BACKUP);
                Ok(Self {
                    conn: Some(Rc::new(Db::new(conn))),
                    remote: Rc::default(),
                    pool,
                    staged: None,
                })
            }
            Err(err) => {
                let _ = pool.pause_vfs();
                Err(error(err))
            }
        }
    }

    fn stage_backup(
        &mut self,
        manifest: &str,
        entries: &[String],
        database: &[u8],
    ) -> Result<JsValue, JsValue> {
        let invalid = |message: String| command_error(AppError::InvalidArg(message));
        let manifest: backup::Manifest = serde_json::from_str(manifest)
            .map_err(|err| invalid(format!("manifest parse: {err}")))?;
        backup::check_manifest(&manifest, entries).map_err(command_error)?;
        if let Some(hash) = &manifest.data_db_sha256 {
            if asset_hash::content_hash(database) != *hash {
                return Err(invalid("backup database checksum mismatch".into()));
            }
        }
        self.pool
            .import_db(STAGED_BACKUP, database)
            .map_err(|err| invalid(format!("backup database: {err}")))?;

        let mut staged = Connection::open(STAGED_BACKUP).map_err(error)?;
        let live = self.connection()?;
        backup::prepare_staged(&mut staged, &live).map_err(command_error)?;
        let identity = backup::read_account_identity(&live, None, None).map_err(command_error)?;
        let token = uuid::Uuid::new_v4().to_string();
        let mut preview = backup::preview_import(token.clone(), manifest, &staged, &live, identity)
            .map_err(command_error)?;
        // A browser restores the database only, so it offers no resource choices.
        preview.portable = false;
        preview.plugin_packages = 0;
        preview.plugin_data_bytes = 0;
        drop(staged);
        drop(live);
        self.staged = Some(token);
        preview
            .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
            .map_err(error)
    }

    fn require_staged(&self, token: &str) -> Result<(), JsValue> {
        if self.staged.as_deref() == Some(token) {
            return Ok(());
        }
        Err(command_error(AppError::InvalidArg(
            "This backup is no longer staged. Choose it again.".into(),
        )))
    }

    fn discard_staged(&mut self) {
        self.staged = None;
        delete_scratch(&self.pool, STAGED_BACKUP);
    }

    fn write_backup(&mut self) -> Result<JsValue, JsValue> {
        let conn = self.connection()?;
        let bytes: i64 = conn
            .query_row(
                "SELECT (page_count - freelist_count) * page_size
                 FROM pragma_page_count, pragma_freelist_count, pragma_page_size",
                [],
                |row| row.get(0),
            )
            .map_err(error)?;
        if bytes > MAX_BACKUP_BYTES {
            return Err(command_error(AppError::InvalidArg(
                "This vault is too large to back up in a browser. Use Export vault instead.".into(),
            )));
        }
        conn.execute(&format!("VACUUM INTO '{BACKUP_SNAPSHOT}'"), [])
            .map_err(error)?;

        let mut snapshot = Connection::open(BACKUP_SNAPSHOT).map_err(error)?;
        snapshot
            .execute("DROP TABLE IF EXISTS browser_write_receipts", [])
            .map_err(error)?;
        backup::leave_device_secrets_out(&snapshot).map_err(command_error)?;
        // A browser ships no plugins, so none of them count as built in here.
        backup::sanitize_snapshot(&mut snapshot, &BTreeSet::new(), &BTreeMap::new())
            .map_err(command_error)?;
        let mut manifest =
            backup::Manifest::for_snapshot(&snapshot, env!("CARGO_PKG_VERSION"), None, None, None)
                .map_err(command_error)?;
        snapshot.close().map_err(|(_, err)| error(err))?;

        let database = self.pool.export_db(BACKUP_SNAPSHOT).map_err(error)?;
        manifest.data_db_sha256 = Some(asset_hash::content_hash(&database));
        let report = BrowserBackup {
            manifest: serde_json::to_string_pretty(&manifest).map_err(error)?,
            filename: backup::suggested_filename(),
            counts: manifest.contents.counts,
            account_present: manifest.account_present_at_export,
        }
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(error)?;
        js_sys::Reflect::set(
            &report,
            &JsValue::from_str("database"),
            &js_sys::Uint8Array::from(database.as_slice()),
        )?;
        Ok(report)
    }

    fn connection(&self) -> Result<MutexGuard<'_, Connection>, JsValue> {
        Ok(self
            .conn
            .as_ref()
            .ok_or_else(|| error("Database is closed"))?
            .lock())
    }
}

fn command_error(error: AppError) -> JsValue {
    let code = match &error {
        AppError::Db(_) => "database",
        AppError::Io(_) => "io",
        AppError::NotFound(_) => "notFound",
        AppError::InvalidArg(_) => "invalidArgument",
        AppError::Refused { .. } | AppError::OverLimit { .. } | AppError::ServerRefused { .. } => {
            "refused"
        }
    };
    let mut payload = serde_json::json!({"code": code, "message": error.to_string()});
    match error {
        AppError::Refused { reason, .. } => payload["reason"] = reason.into(),
        AppError::OverLimit { reason, .. } | AppError::ServerRefused { reason, .. } => {
            payload["reason"] = reason.into()
        }
        _ => {}
    }
    payload
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .unwrap_or_else(|_| JsValue::from_str("Cannot encode storage error"))
}
