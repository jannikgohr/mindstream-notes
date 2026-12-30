//! Dedicated-worker binding for the SQLite compatibility proof and browser vault.
#![cfg(target_arch = "wasm32")]

mod backup_file;
mod demo;
mod files;
mod receipts;
#[cfg(feature = "sync")]
mod remote;

use mindstream_storage_core::error::AppError;
use mindstream_storage_core::search::{settle_when_quiet, RunningSearch};
use mindstream_storage_core::{
    asset_hash, backup, demo_notes, migrations, proof, unsent, vault_api,
};
use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use sqlite_wasm_vfs::sahpool::{install, OpfsSAHPoolCfg, OpfsSAHPoolUtil};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::MutexGuard;

use mindstream_storage_core::db::Db;
use wasm_bindgen::prelude::*;

#[derive(Serialize)]
struct StorageError<'a> {
    code: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
}

fn to_js_json<T: Serialize>(value: &T) -> Result<JsValue, JsValue> {
    let text = serde_json::to_string(value)
        .map_err(|_| JsValue::from_str("Could not encode storage value"))?;
    js_sys::JSON::parse(&text).map_err(|_| JsValue::from_str("Could not decode storage value"))
}

fn error(message: impl std::fmt::Display) -> JsValue {
    to_js_json(&StorageError {
        code: "database",
        message: message.to_string(),
        reason: None,
    })
    .unwrap_or_else(|_| JsValue::from_str("Could not encode storage error"))
}

/// Where a vault with much free space is copied to for a backup. It takes a
/// pool file of its own.
const BACKUP_SNAPSHOT: &str = "/backup-snapshot.sqlite3";

/// Where a backup waits for the user's choice in the import dialog.
const STAGED_BACKUP: &str = "/staged-backup.sqlite3";

/// Delete a scratch database along with the rollback journal a write cut off
/// halfway leaves beside it. The pool deletes exactly the name it is given,
/// and a stray journal would hold one of its few files until the next backup.
fn delete_scratch(pool: &OpfsSAHPoolUtil, name: &str) {
    if pool.exists(name).unwrap_or(false) {
        let _ = pool.delete_db(name);
    }
    let journal = format!("{name}-journal");
    if pool.exists(&journal).unwrap_or(false) {
        let _ = pool.delete_db(&journal);
    }
}

/// Open `name`, setting aside a database from before the baseline in one pass
/// so normal launches open SQLite only once. A database of a newer app stays,
/// and `migrations::run` refuses it.
fn open_current_connection(
    pool: &OpfsSAHPoolUtil,
    name: &str,
) -> Result<Connection, mindstream_storage_core::error::AppError> {
    let existed = pool.exists(name).unwrap_or(false);
    let conn = Connection::open(name)?;
    if existed && migrations::lineage(&conn)? == migrations::Lineage::Obsolete {
        conn.close().map_err(|(_, err)| err)?;
        let aside = format!("obsolete-{}-{name}", chrono::Utc::now().timestamp_millis());
        pool.rename_db(name, &aside)
            .map_err(|err| AppError::InvalidArg(format!("set the old database aside: {err}")))?;
        return Ok(Connection::open(name)?);
    }
    Ok(conn)
}

/// A restore holds the vault, a staged backup and a safety snapshot at once,
/// and each can need a journal, and a database set aside takes one more. The
/// pool's default of 6 would not be enough.
const POOL_CAPACITY: u32 = 8;

/// A backup is prepared in memory, so a larger vault gets a clear refusal.
const MAX_BACKUP_BYTES: i64 = 1 << 30;

/// A backup copies the vault's file as it is, unless its free space is over a
/// quarter of what is in use. Then a `VACUUM INTO` leaves that out first. It
/// takes seconds for a large vault, but the copy could outgrow the memory.
const FREE_SPACE_DIVISOR: i64 = 4;

/// How long the worker is away from its messages at a time while it searches.
const SEARCH_STEP_MS: f64 = 30.0;

/// A search still running after this ends with the hits it has. Requests wait
/// behind it, and the page ends a worker that leaves one waiting for 30 s
/// (`timeoutMs` in src/lib/browser/client.ts).
const SEARCH_LIMIT_MS: f64 = 15_000.0;

/// Whether the last request to [`BrowserDatabase`] left something to send.
static UNSENT_CHANGE: AtomicBool = AtomicBool::new(false);

fn watch_unsent(conn: &Connection) -> mindstream_storage_core::error::AppResult<()> {
    unsent::watch(conn, || UNSENT_CHANGE.store(true, Ordering::Relaxed))
}

/// What this device calls itself to the server: the app, the browser and
/// the system, as the page reads them.
#[wasm_bindgen]
pub fn set_device_name(name: String) {
    #[cfg(feature = "sync")]
    mindstream_sync_core::device::set_name(name);
    #[cfg(not(feature = "sync"))]
    let _ = name;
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

fn configure_connection(conn: &Connection) -> Result<(), rusqlite::Error> {
    // SAH pools do not coordinate shared-memory WAL. Use durable rollback
    // journals, with all access serialized by one worker.
    let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("delete") {
        conn.pragma_update(None, "journal_mode", "DELETE")?;
    }
    conn.pragma_update(None, "synchronous", "FULL")?;
    // Keep SQLite's page cache bounded inside Wasm linear memory (which cannot shrink).
    conn.pragma_update(None, "cache_size", -1024)?;
    Ok(())
}

#[wasm_bindgen]
pub struct BrowserDatabase {
    /// Shared with the sync running beside the queue, see `remote`.
    conn: Option<Rc<Db>>,
    #[cfg(feature = "sync")]
    remote: Rc<remote::Remote>,
    pool: OpfsSAHPoolUtil,
    db_name: &'static str,
    is_proof: bool,
    /// The token of the backup in `STAGED_BACKUP`, if one is waiting.
    staged: Option<String>,
    search: Option<RunningSearch>,
    search_until: f64,
    /// What the last [`settle_when_quiet`] returned.
    seen_changes: Option<u64>,
}

#[wasm_bindgen]
impl BrowserDatabase {
    /// The worker must hold the origin's pool lock before calling this.
    pub async fn open() -> Result<BrowserDatabase, JsValue> {
        Self::open_database(Store::Proof, None).await
    }

    pub async fn open_vault() -> Result<BrowserDatabase, JsValue> {
        Self::open_database(Store::Vault, None).await
    }

    /// A vault the user created besides the first. The worker holds its lock.
    pub async fn open_named_vault(id: String) -> Result<BrowserDatabase, JsValue> {
        check_vault_id(&id)?;
        Self::open_database(Store::Named(&id), None).await
    }

    pub async fn open_test_vault(
        id: String,
        language: Option<String>,
    ) -> Result<BrowserDatabase, JsValue> {
        check_vault_id(&id)?;
        Self::open_database(Store::Test(&id, language.as_deref()), None).await
    }

    /// Open the vault while preserving a backup staged by the slim Wasm module
    /// prior to upgrading to the sync-enabled module.
    pub async fn open_for_handoff(
        scope: &str,
        vault_id: Option<String>,
        test_id: Option<String>,
        language: Option<String>,
        staged_token: Option<String>,
    ) -> Result<BrowserDatabase, JsValue> {
        if scope != "vault" {
            return Self::open_database(Store::Proof, staged_token).await;
        }
        if let Some(id) = test_id {
            check_vault_id(&id)?;
            return Self::open_database(Store::Test(&id, language.as_deref()), staged_token).await;
        }
        if let Some(id) = vault_id {
            check_vault_id(&id)?;
            return Self::open_database(Store::Named(&id), staged_token).await;
        }
        Self::open_database(Store::Vault, staged_token).await
    }

    /// Active staged backup token, if a backup preview is currently open.
    pub fn staged_token(&self) -> Option<String> {
        self.staged.clone()
    }

    pub fn invoke(
        &mut self,
        request_json: &str,
        recovery_token: Option<String>,
    ) -> Result<String, JsValue> {
        let request = parse_request(request_json)?;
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
        // A sync beside the queue may have written since the last call.
        UNSENT_CHANGE.store(false, Ordering::Relaxed);
        let response = vault_api::dispatch_json(&mut conn, request);
        receipts::context(&conn, None).map_err(error)?;
        if response.as_ref().is_ok_and(|json| json.len() > 256 * 1024) {
            let _ = conn.execute_batch("PRAGMA shrink_memory");
        }
        // Return JSON text directly so the worker can postMessage a string
        // without parsing + structured-cloning large responses (e.g. 20k notes).
        response.map_err(command_error)
    }

    /// [`Self::invoke`] for a request that stores `file`.
    pub fn invoke_with_file(
        &mut self,
        request_json: &str,
        file: &files::Blob,
    ) -> Result<String, JsValue> {
        let request = parse_request(request_json)?;
        let bytes = files::read(file)?;
        let mut conn = self.connection()?;
        UNSENT_CHANGE.store(false, Ordering::Relaxed);
        let response = vault_api::dispatch_with_file(&mut conn, request, bytes);
        let _ = conn.execute_batch("PRAGMA shrink_memory");
        response.map_err(command_error)
    }

    /// `fetch_drawing_asset` as `{ json, bytes }`, with the bytes left out of
    /// the JSON.
    pub fn fetch_file(&mut self, note_id: &str, id: &str) -> Result<JsValue, JsValue> {
        files::fetch(&*self.connection()?, note_id, id)
    }

    /// Whether the last `invoke` or `invoke_with_file` left a change for a sync to send.
    pub fn changed(&self) -> bool {
        UNSENT_CHANGE.load(Ordering::Relaxed)
    }

    /// Start a request that reaches the sync server, see `remote`. The
    /// promise settles when it is done; storage requests run meanwhile. A
    /// sync calls `on_pulled` as folders and notes arrive, see
    /// `mindstream_sync_core::sync::run`.
    #[cfg(feature = "sync")]
    pub fn remote(
        &self,
        request_json: &str,
        on_pulled: js_sys::Function,
    ) -> Result<js_sys::Promise, JsValue> {
        let request = serde_json::from_str::<remote::RemoteRequest>(request_json)
            .map_err(|e| command_error(AppError::InvalidArg(e.to_string())))?;
        let db = self
            .conn
            .clone()
            .ok_or_else(|| error("Database is closed"))?;
        Ok(wasm_bindgen_futures::future_to_promise(remote::handle(
            db,
            self.remote.clone(),
            request,
            on_pulled,
        )))
    }

    pub fn receipt(&mut self, note_id: &str) -> Result<Option<String>, JsValue> {
        receipts::read(&*self.connection()?, note_id).map_err(error)
    }

    /// Starts `search_notes`, in place of a search still running.
    pub fn search_start(&mut self, query: &str, filters_json: &str) -> Result<(), JsValue> {
        self.search = None;
        self.search_until = js_sys::Date::now() + SEARCH_LIMIT_MS;
        let filters = serde_json::from_str(filters_json)
            .map_err(|e| command_error(AppError::InvalidArg(e.to_string())))?;
        let search = RunningSearch::start(&*self.connection()?, query, &filters);
        self.search = Some(search.map_err(command_error)?);
        Ok(())
    }

    /// Runs the search for about `SEARCH_STEP_MS`, calling `on_hits` with each
    /// batch as it is built. Returns whether the search is over.
    pub fn search_step(&mut self, on_hits: &js_sys::Function) -> Result<bool, JsValue> {
        let Some(mut search) = self.search.take() else {
            return Ok(true);
        };
        let now = js_sys::Date::now();
        if now >= self.search_until {
            search.cut_short();
        }
        let until = now + SEARCH_STEP_MS;
        let over = search
            .run(
                &*self.connection()?,
                &|| js_sys::Date::now() >= until,
                &mut |batch| {
                    if let Some(batch) = serde_json::to_string(&batch)
                        .ok()
                        .and_then(|text| js_sys::JSON::parse(&text).ok())
                    {
                        let _ = on_hits.call1(&JsValue::NULL, &batch);
                    }
                },
            )
            .map_err(command_error)?;
        if !over {
            self.search = Some(search);
        }
        Ok(over)
    }

    /// Drops the search and the memory SQLite kept for it.
    pub fn search_end(&mut self) -> Result<(), JsValue> {
        self.search = None;
        let _ = self.connection()?.execute_batch("PRAGMA shrink_memory");
        Ok(())
    }

    /// See [`settle_when_quiet`]. Returns whether a note still waits.
    pub fn settle_search(&mut self) -> Result<bool, JsValue> {
        let seen = self.seen_changes.take();
        let conn = self.connection()?;
        let waits = settle_when_quiet(&conn, seen).map_err(command_error)?;
        if seen.is_some() && waits.is_none() {
            let _ = conn.execute_batch("PRAGMA shrink_memory");
        }
        drop(conn);
        self.seen_changes = waits;
        Ok(waits.is_some())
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
        to_js_json(&report)
    }

    pub fn write(&mut self, body: &str) -> Result<(), JsValue> {
        proof::write_marker(&mut *self.connection()?, body).map_err(error)
    }

    pub fn read(&mut self) -> Result<Option<String>, JsValue> {
        proof::read_marker(&*self.connection()?).map_err(error)
    }

    /// The vault's database as it is now, for [`backup_file::VaultCopy`]. It
    /// still holds what a backup leaves out. A snapshot left by an interrupted
    /// backup is replaced, and nothing stays behind.
    pub fn backup(&mut self) -> Result<js_sys::Uint8Array, JsValue> {
        delete_scratch(&self.pool, BACKUP_SNAPSHOT);
        let result = self.copy_vault();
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
        to_js_json(&report)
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

    /// Temporarily release the SQLite connection and OPFS handles without
    /// dropping the signed-in session, so the lazy import module can write to
    /// the same pool.
    pub fn pause(&mut self) -> Result<(), JsValue> {
        // The next connection counts its changes from zero.
        self.seen_changes = None;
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

    /// Read and clear the durable receipt of an import that committed in the
    /// lazy importer module. Returns `null` if the import rolled back or never
    /// recorded a receipt for `token`.
    pub fn take_import_receipt(&self, token: &str) -> Result<JsValue, JsValue> {
        let conn = self.connection()?;
        if !conn
            .table_exists(None, "browser_import_receipts")
            .map_err(error)?
        {
            return Ok(JsValue::NULL);
        }
        let report: Option<String> = conn
            .query_row(
                "SELECT report FROM browser_import_receipts WHERE token = ?1",
                [token],
                |row| row.get(0),
            )
            .optional()
            .map_err(error)?;
        if report.is_some() {
            let _ = conn.execute(
                "DELETE FROM browser_import_receipts WHERE token = ?1",
                [token],
            );
        }
        match report {
            Some(text) => js_sys::JSON::parse(&text)
                .map_err(|_| JsValue::from_str("Could not decode import receipt")),
            None => Ok(JsValue::NULL),
        }
    }

    /// Reacquire the OPFS handles and reopen the SQLite connection after
    /// `pause`.
    pub async fn resume(&mut self) -> Result<(), JsValue> {
        self.pool.unpause_vfs().await.map_err(error)?;
        let opened = (|| {
            let mut conn = Connection::open(self.db_name).map_err(error)?;
            migrations::run(&mut conn).map_err(command_error)?;
            configure_connection(&conn).map_err(error)?;
            if !self.is_proof {
                receipts::install(&conn).map_err(error)?;
                watch_unsent(&conn).map_err(command_error)?;
            }
            Ok(conn)
        })();
        match opened {
            Ok(conn) => {
                self.conn = Some(Rc::new(Db::new(conn)));
                Ok(())
            }
            Err(err) => {
                let _ = self.pool.pause_vfs();
                Err(err)
            }
        }
    }

    /// The worker lets every remote call end first, so nothing else holds
    /// the connection.
    pub fn close(&mut self) -> Result<(), JsValue> {
        #[cfg(feature = "sync")]
        self.remote.sign_out_locally();
        self.pause()
    }
}

impl BrowserDatabase {
    async fn open_database(
        store: Store<'_>,
        staged_token: Option<String>,
    ) -> Result<BrowserDatabase, JsValue> {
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
        let db_name = if is_proof {
            "proof.sqlite3"
        } else {
            "notes.sqlite3"
        };
        let opened = (|| {
            let mut conn = open_current_connection(&pool, db_name)?;
            // First, so that a database of a newer app is refused before a
            // pragma writes to it.
            let fresh = if is_proof {
                migrations::run(&mut conn)?
            } else {
                receipts::migrate(&mut conn, |tx| match store {
                    // A vault the user creates starts empty, as in the
                    // released app.
                    Store::Named(_) => Ok(()),
                    Store::Test("pages-demo", language) => demo::seed(tx, language),
                    _ => demo_notes::seed(tx),
                })?
            };
            configure_connection(&conn)?;
            // The first sync of a run asks the server about everything, as
            // in the native app: it raises every space this account owns.
            if !is_proof && !fresh {
                let has_cursor: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM account WHERE stoken IS NOT NULL)",
                    [],
                    |r| r.get(0),
                )?;
                if has_cursor {
                    conn.execute(
                        "UPDATE account SET stoken = NULL WHERE stoken IS NOT NULL",
                        [],
                    )?;
                }
                mindstream_storage_core::trash_retention::forget_reading(&conn)?;
            }
            if !is_proof {
                receipts::install(&conn)?;
                watch_unsent(&conn)?;
            }
            Ok::<_, mindstream_storage_core::error::AppError>(conn)
        })();
        match opened {
            Ok(conn) => {
                // A backup or import left here by a closed tab has no owner,
                // unless this open is a same-tab sync upgrade preserving a
                // staged preview.
                delete_scratch(&pool, BACKUP_SNAPSHOT);
                if staged_token.is_none() {
                    delete_scratch(&pool, STAGED_BACKUP);
                }
                Ok(Self {
                    conn: Some(Rc::new(Db::new(conn))),
                    #[cfg(feature = "sync")]
                    remote: Rc::default(),
                    pool,
                    db_name,
                    is_proof,
                    staged: staged_token,
                    search: None,
                    search_until: 0.0,
                    seen_changes: None,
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
        to_js_json(&preview)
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

    fn copy_vault(&self) -> Result<js_sys::Uint8Array, JsValue> {
        let conn = self.connection()?;
        let (used, free): (i64, i64) = conn
            .query_row(
                "SELECT (page_count - freelist_count) * page_size, freelist_count * page_size
                 FROM pragma_page_count, pragma_freelist_count, pragma_page_size",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(error)?;
        if used > MAX_BACKUP_BYTES {
            return Err(command_error(AppError::InvalidArg(
                "This vault is too large to back up in a browser. Use Export vault instead.".into(),
            )));
        }
        // No request leaves a transaction open. One that did would have half
        // a change in the file.
        if !conn.is_autocommit() {
            return Err(error("A change is still being written"));
        }
        let file = if free > used / FREE_SPACE_DIVISOR {
            conn.execute(&format!("VACUUM INTO '{BACKUP_SNAPSHOT}'"), [])
                .map_err(error)?;
            let _ = conn.execute_batch("PRAGMA shrink_memory");
            BACKUP_SNAPSHOT
        } else {
            self.db_name
        };
        let size = self.pool.db_size(file).map_err(error)?;
        let bytes = files::buffer(size)?.ok_or_else(backup_file::no_memory)?;
        self.pool.read_db(file, &bytes).map_err(error)?;
        Ok(bytes)
    }

    fn connection(&self) -> Result<MutexGuard<'_, Connection>, JsValue> {
        Ok(self
            .conn
            .as_ref()
            .ok_or_else(|| error("Database is closed"))?
            .lock())
    }
}

fn parse_request(json: &str) -> Result<vault_api::VaultRequest, JsValue> {
    serde_json::from_str(json).map_err(|e| command_error(AppError::InvalidArg(e.to_string())))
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
    let reason = match &error {
        AppError::Refused { reason, .. } => Some(*reason),
        AppError::OverLimit { reason, .. } | AppError::ServerRefused { reason, .. } => {
            Some(reason.as_str())
        }
        _ => None,
    };
    to_js_json(&StorageError {
        code,
        message: error.to_string(),
        reason,
    })
    .unwrap_or_else(|_| JsValue::from_str("Cannot encode storage error"))
}
