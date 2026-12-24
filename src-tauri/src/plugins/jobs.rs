//! Runs plugin background jobs in the backend. Mirror of
//! `src/lib/plugins/jobs.ts`; the queue rules and the request check are
//! shared in `storage-core`'s `plugin_jobs`.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mindstream_plugin_runtime as runtime;
use mindstream_storage_core::plugin_jobs::{self, request};
use mindstream_storage_core::{handwriting, plugin_data};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use super::{discovery, load_runnable, run_export_about, settings};
use crate::app_events::AppEvent;
use crate::db::Db;
use crate::error::{AppError, AppResult};

/// `TICK_MS` in jobs.ts.
const TICK: Duration = Duration::from_secs(1);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Whether a phone shows another app, and how often it went to one. Android
/// blocks a hidden app's requests, and cuts one in flight.
pub(crate) struct Background {
    now: AtomicBool,
    times: AtomicU32,
}

pub(crate) static BACKGROUND: Background = Background::new();

impl Background {
    pub(crate) const fn new() -> Self {
        Self {
            now: AtomicBool::new(false),
            times: AtomicU32::new(0),
        }
    }

    #[cfg_attr(not(mobile), allow(dead_code))]
    pub(crate) fn set(&self, hidden: bool) {
        self.now.store(hidden, Ordering::SeqCst);
        // After `now`: a request that starts in between sees one of the two.
        if hidden {
            self.times.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Runs `request` and says whether it failed with the app hidden for some
    /// of its time, which tells nothing about the server.
    async fn cut_off<T, E>(
        &self,
        request: impl std::future::Future<Output = Result<T, E>>,
    ) -> (Result<T, E>, bool) {
        let before = self.times.load(Ordering::SeqCst);
        let started_hidden = self.now.load(Ordering::SeqCst);
        let result = request.await;
        let hidden = started_hidden || self.times.load(Ordering::SeqCst) != before;
        let cut_off = hidden && result.is_err();
        (result, cut_off)
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let running = Arc::new(Mutex::new(HashSet::<String>::new()));
        let mut recovered = false;
        loop {
            tokio::time::sleep(TICK).await;
            if BACKGROUND.now.load(Ordering::SeqCst) {
                continue;
            }
            let Ok(_job) = app.state::<crate::vault_jobs::Jobs>().enter() else {
                continue;
            };
            let db = app.state::<Db>();
            if !recovered {
                recovered = db.with_conn(|c| Ok(plugin_jobs::recover(c)?)).is_ok();
            }
            let Ok(ready) = db.with_conn(|c| Ok(plugin_jobs::ready_plugins(c, now())?)) else {
                continue;
            };
            for plugin_id in ready {
                if !running.lock().unwrap().insert(plugin_id.clone()) {
                    continue;
                }
                let (app, running) = (app.clone(), running.clone());
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = run_next(&app, &plugin_id).await {
                        log::debug!("[plugins] jobs of {plugin_id} paused: {err}");
                    }
                    running.lock().unwrap().remove(&plugin_id);
                });
            }
        }
    });
}

fn changed(app: &AppHandle, plugin_id: &str) {
    let _ = app.emit(AppEvent::PluginJobsChanged.as_str(), plugin_id);
}

/// Stores what a call asked for. Texts are written whatever happens to the
/// jobs; returns false when the jobs did not fit in the queue.
pub(crate) fn apply_effects(
    app: &AppHandle,
    plugin_id: &str,
    effects: runtime::host::CallEffects,
) -> AppResult<bool> {
    let db = app.state::<Db>();
    let mut stale_notes = Vec::new();
    for write in effects.texts {
        let outcome = db.with_conn_mut(|c| {
            Ok(handwriting::set_recognized_text(
                c,
                plugin_id,
                &write.note_id,
                &write.page_id,
                &write.signature,
                &write.text,
            )?)
        })?;
        if outcome == handwriting::WriteOutcome::Written {
            stale_notes.push(write.note_id);
        } else {
            log::debug!(
                "[plugins] {plugin_id}: text for {} {} not stored: {outcome:?}",
                write.note_id,
                write.page_id
            );
        }
    }
    if !stale_notes.is_empty() {
        let _ = app.emit(AppEvent::IndexStale.as_str(), &stale_notes);
    }
    let mut data_notes = Vec::new();
    let stored = write_note_data(&db, plugin_id, effects.note_data, &mut data_notes);
    if !data_notes.is_empty() {
        let _ = app.emit(AppEvent::NoteDataChanged.as_str(), &data_notes);
    }
    stored?;
    if effects.jobs.is_empty() {
        return Ok(true);
    }
    let jobs: Vec<_> = effects
        .jobs
        .into_iter()
        .map(|j| plugin_jobs::NewJob {
            dedupe_key: j.dedupe_key,
            payload: j.payload,
            prepare: j.prepare,
            continuation: j.continuation,
            note_id: j.note_id,
            page_id: j.page_id,
        })
        .collect();
    let fit = db.with_conn_mut(|c| Ok(plugin_jobs::queue(c, plugin_id, &jobs, now())?))?;
    changed(app, plugin_id);
    Ok(fit)
}

/// Stores a call's note data, one transaction per note, in the order the
/// call set it. Adds the notes it stored data for to `written`, also when a
/// later one fails.
pub(crate) fn write_note_data(
    db: &Db,
    plugin_id: &str,
    mut writes: Vec<runtime::host::NoteDataWrite>,
    written: &mut Vec<String>,
) -> AppResult<()> {
    writes.sort_by(|a, b| a.note_id.cmp(&b.note_id));
    for note in writes.chunk_by(|a, b| a.note_id == b.note_id) {
        let note_id = &note[0].note_id;
        let entries: Vec<_> = note
            .iter()
            .map(|w| (w.key.clone(), w.value.clone()))
            .collect();
        let outcome =
            db.with_conn_mut(|c| Ok(plugin_data::write(c, plugin_id, note_id, &entries)?))?;
        if outcome == plugin_data::WriteOutcome::Written {
            written.push(note_id.clone());
        } else {
            log::debug!("[plugins] {plugin_id}: data for {note_id} not stored: {outcome:?}");
        }
    }
    Ok(())
}

/// Whether a job call failed because the plugin can no longer run, rather
/// than in the plugin. Its jobs are kept for later or were already dropped.
fn stopped(app: &AppHandle, plugin_id: &str) -> bool {
    let Ok(dir) = discovery::third_party_plugins_dir(app) else {
        return true;
    };
    app.state::<crate::vault_jobs::Jobs>().enter().is_err()
        || app
            .state::<Db>()
            .with_conn(|c| load_runnable(c, &dir, plugin_id, None))
            .is_err()
}

/// One job of the plugin, from `prepare` to its continuation.
async fn run_next(app: &AppHandle, plugin_id: &str) -> AppResult<()> {
    if stopped(app, plugin_id) {
        return Ok(());
    }
    let db = app.state::<Db>();
    // Registered before the claim, so Cancel all or disabling the plugin
    // cannot fall between the two.
    let registration = runtime::cancel::CALLS.register(plugin_id);
    let Some(job) = db.with_conn(|c| Ok(plugin_jobs::claim(c, plugin_id, now())?))? else {
        return Ok(());
    };
    if registration.token().is_cancelled() {
        let _ = db.with_conn(|c| Ok(plugin_jobs::release(c, job.id)?));
        return Ok(());
    }
    changed(app, plugin_id);
    let mut secrets = Vec::new();
    let outcome = run_job(app, &job, registration.token(), &mut secrets).await;
    match outcome {
        Ok(()) => {}
        Err(_) if stopped(app, plugin_id) => {
            // Gone already if the plugin was turned off.
            let _ = db.with_conn(|c| Ok(plugin_jobs::release(c, job.id)?));
        }
        Err(err) => {
            let message = redact(&err.to_string(), &secrets);
            db.with_conn(|c| Ok(plugin_jobs::fail(c, job.id, &message, now())?))?;
        }
    }
    changed(app, plugin_id);
    Ok(())
}

fn subject(job: &plugin_jobs::Job) -> super::Subject {
    job.note_id.clone().map(|note| (note, job.page_id.clone()))
}

async fn run_job(
    app: &AppHandle,
    job: &plugin_jobs::Job,
    cancel: &runtime::cancel::CancelToken,
    secrets: &mut Vec<String>,
) -> AppResult<()> {
    let db = app.state::<Db>();
    let payload: Value = serde_json::from_str(&job.payload).unwrap_or(Value::Null);
    let (output, effects) = run_export_about(
        app,
        job.plugin_id.clone(),
        job.prepare.clone(),
        json!({ "payload": payload }),
        subject(job),
    )
    .await?;
    if !apply_effects(app, &job.plugin_id, effects)? {
        return Err(AppError::InvalidArg(plugin_jobs::QUEUE_FULL.into()));
    }
    let (plugin, values) = plugin_settings(app, &job.plugin_id)?;
    let destination = plugin
        .manifest
        .destination_setting()
        .and_then(|key| values.get(key))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let (request, context) = match request::check(&output, destination.as_deref()) {
        Ok(request::Prepared::Done) => {
            db.with_conn(|c| Ok(plugin_jobs::finish(c, job.id)?))?;
            return Ok(());
        }
        Ok(request::Prepared::Send { request, context }) => (request, context),
        Err(message) => return Err(AppError::InvalidArg(message)),
    };
    if !plugin
        .manifest
        .declares(super::manifest::PluginPermission::NetworkSettingOrigin)
        || !granted(app, &job.plugin_id, "network.settingOrigin")?
    {
        return Err(AppError::InvalidArg(
            "sending a request needs the network.settingOrigin permission".into(),
        ));
    }
    let (headers, used) = setting_headers(app, &plugin, &values, &request)?;
    *secrets = used;
    if cancel.is_cancelled() {
        return Ok(());
    }
    let (result, cut_off) = tokio::select! {
        sent = BACKGROUND.cut_off(send(&request, headers)) => sent,
        _ = cancelled(cancel) => return Ok(()),
    };
    if cut_off {
        db.with_conn(|c| Ok(plugin_jobs::release(c, job.id)?))?;
        return Ok(());
    }
    let retryable = match &result {
        Ok(response) => request::retryable_status(response.status),
        Err(error) => error.kind == "transport" || error.kind == "timeout",
    };
    if retryable && db.with_conn(|c| Ok(plugin_jobs::retry_later(c, job.id, now())?))? {
        return Ok(());
    }
    if !db.with_conn(|c| Ok(plugin_jobs::is_running(c, job.id)?))? {
        return Ok(());
    }
    let mut input = json!({ "payload": payload, "context": context });
    match result {
        Ok(response) => input["response"] = response.to_json(),
        Err(error) => input["error"] = json!({ "kind": error.kind, "message": error.message }),
    }
    let (_, effects) = run_export_about(
        app,
        job.plugin_id.clone(),
        job.continuation.clone(),
        input,
        subject(job),
    )
    .await?;
    // A job cancelled during its continuation leaves no trace.
    if !db.with_conn(|c| Ok(plugin_jobs::is_running(c, job.id)?))? {
        return Ok(());
    }
    if !apply_effects(app, &job.plugin_id, effects)? {
        return Err(AppError::InvalidArg(plugin_jobs::QUEUE_FULL.into()));
    }
    db.with_conn(|c| Ok(plugin_jobs::finish(c, job.id)?))?;
    Ok(())
}

fn granted(app: &AppHandle, plugin_id: &str, permission: &str) -> AppResult<bool> {
    Ok(app
        .state::<Db>()
        .with_conn(|c| super::get(c, plugin_id))?
        .is_some_and(|r| r.granted_permissions.iter().any(|p| p == permission)))
}

fn plugin_settings(
    app: &AppHandle,
    plugin_id: &str,
) -> AppResult<(discovery::DiscoveredPlugin, settings::PluginSettings)> {
    let dir = discovery::third_party_plugins_dir(app)?;
    let plugin = discovery::find(&dir, plugin_id)
        .ok_or_else(|| AppError::NotFound(format!("plugin {plugin_id}")))?;
    let values = app.state::<Db>().with_conn(|c| {
        settings::effective(
            &crate::paths::app_data_root(app)?,
            &crate::paths::app_data_dir(app)?,
            c,
            &plugin,
        )
    })?;
    Ok((plugin, values))
}

type Headers = Vec<(String, String)>;

/// Headers filled from the plugin's own settings, and the secret values among
/// them. A setting that is not set leaves its header out, so a server without
/// a key still works.
fn setting_headers(
    app: &AppHandle,
    plugin: &discovery::DiscoveredPlugin,
    values: &settings::PluginSettings,
    request: &request::Request,
) -> AppResult<(Headers, Vec<String>)> {
    let root = crate::paths::app_data_root(app)?;
    let mut keystore = None;
    let mut secrets = Vec::new();
    let headers = fill_headers(request, |key| {
        if !plugin.manifest.setting_decls.iter().any(|s| s.id == key) {
            return Err(AppError::InvalidArg(format!(
                "a header names '{key}', which is not a setting of this plugin"
            )));
        }
        if plugin.manifest.secret_settings().any(|id| id == key) {
            let entry = keystore.get_or_insert_with(|| settings::secrets_key(app));
            let value = settings::secret(&root, entry.as_ref(), &plugin.id, key)?;
            secrets.extend(value.clone());
            Ok(value)
        } else {
            Ok(values.get(key).and_then(Value::as_str).map(str::to_owned))
        }
    })?;
    Ok((headers, secrets))
}

/// A server may echo a key back in an error, and the plugin may repeat it in
/// the error the job keeps.
pub(crate) fn redact(message: &str, secrets: &[String]) -> String {
    secrets
        .iter()
        .filter(|s| !s.is_empty())
        .fold(message.to_owned(), |message, secret| {
            message.replace(secret.as_str(), "[redacted]")
        })
}

pub(crate) fn fill_headers(
    request: &request::Request,
    mut setting: impl FnMut(&str) -> AppResult<Option<String>>,
) -> AppResult<Vec<(String, String)>> {
    let mut out = Vec::new();
    for header in &request.headers {
        if let Some(value) = setting(&header.from_setting)?.filter(|v| !v.is_empty()) {
            out.push((header.header.clone(), format!("{}{value}", header.prefix)));
        }
    }
    Ok(out)
}

async fn cancelled(token: &runtime::cancel::CancelToken) {
    while !token.is_cancelled() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[derive(Debug)]
pub(crate) struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Response {
    fn to_json(&self) -> Value {
        let headers: serde_json::Map<_, _> = self
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        json!({ "status": self.status, "headers": headers, "body": self.body })
    }
}

#[derive(Debug)]
pub(crate) struct SendError {
    /// `timeout`, `size` or `transport`.
    pub kind: &'static str,
    pub message: String,
}

/// Sends a checked request: no redirects, cookies, proxy or app
/// credentials, and a capped response.
pub(crate) async fn send(
    request: &request::Request,
    headers: Vec<(String, String)>,
) -> Result<Response, SendError> {
    let transport = |message: String| SendError {
        kind: "transport",
        message,
    };
    let timeout = Duration::from_millis(request.timeout_ms.unwrap_or(request::DEFAULT_TIMEOUT_MS));
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(timeout)
        .build()
        .map_err(|e| transport(e.to_string()))?;
    let method = if request.method == "GET" {
        reqwest::Method::GET
    } else {
        reqwest::Method::POST
    };
    let mut builder = client.request(method, &request.url);
    if let Some(value) = &request.content_type {
        builder = builder.header(reqwest::header::CONTENT_TYPE, value);
    }
    if let Some(value) = &request.accept {
        builder = builder.header(reqwest::header::ACCEPT, value);
    }
    for (name, value) in headers {
        builder = builder.header(name, value);
    }
    if let Some(body) = &request.body {
        builder = builder.body(body.clone());
    }
    let classify = |e: reqwest::Error| {
        if e.is_timeout() {
            SendError {
                kind: "timeout",
                message: format!("no response within {} s", timeout.as_secs()),
            }
        } else {
            // Without the URL: it is the user's, but errors should not
            // grow with whatever a plugin put in it.
            transport(e.without_url().to_string())
        }
    };
    let mut response = builder.send().await.map_err(classify)?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .take(64)
        .filter_map(|(k, v)| {
            Some((
                k.as_str().to_string(),
                v.to_str().ok()?.chars().take(1024).collect(),
            ))
        })
        .collect();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(classify)? {
        if body.len() + chunk.len() > request::MAX_RESPONSE_BYTES {
            return Err(SendError {
                kind: "size",
                message: format!(
                    "the response is more than the {} bytes allowed",
                    request::MAX_RESPONSE_BYTES
                ),
            });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Response {
        status,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

#[cfg(test)]
mod tests;

// ---------- Tauri commands for Background work and recognized text ----------

use crate::error::CommandResult;

#[tauri::command]
pub fn plugin_jobs_counts(
    db: tauri::State<'_, Db>,
    plugin_id: String,
) -> CommandResult<plugin_jobs::Counts> {
    Ok(db.with_conn(|c| Ok(plugin_jobs::counts(c, &plugin_id)?))?)
}

#[tauri::command]
pub fn plugin_jobs_failures(
    db: tauri::State<'_, Db>,
    plugin_id: String,
) -> CommandResult<Vec<plugin_jobs::Failure>> {
    Ok(db.with_conn(|c| Ok(plugin_jobs::failures(c, &plugin_id)?))?)
}

#[tauri::command]
pub fn plugin_jobs_retry(
    app: AppHandle,
    db: tauri::State<'_, Db>,
    plugin_id: String,
    id: i64,
) -> CommandResult<()> {
    db.with_conn(|c| Ok(plugin_jobs::retry(c, &plugin_id, id, now())?))?;
    changed(&app, &plugin_id);
    Ok(())
}

#[tauri::command]
pub fn plugin_jobs_dismiss(
    app: AppHandle,
    db: tauri::State<'_, Db>,
    plugin_id: String,
    id: i64,
) -> CommandResult<()> {
    db.with_conn(|c| Ok(plugin_jobs::dismiss(c, &plugin_id, id)?))?;
    changed(&app, &plugin_id);
    Ok(())
}

/// Drops queued and running jobs and aborts the request in flight.
#[tauri::command]
pub fn plugin_jobs_cancel_all(
    app: AppHandle,
    db: tauri::State<'_, Db>,
    plugin_id: String,
) -> CommandResult<()> {
    db.with_conn(|c| Ok(plugin_jobs::cancel_all(c, &plugin_id)?))?;
    runtime::cancel::CALLS.cancel_plugin(&plugin_id);
    changed(&app, &plugin_id);
    Ok(())
}

#[tauri::command]
pub fn ink_recognized_text(
    db: tauri::State<'_, Db>,
    note_id: String,
) -> CommandResult<Vec<handwriting::SheetPage>> {
    Ok(db.with_conn(|c| Ok(handwriting::sheet(c, &note_id)?))?)
}

/// Counts, or with `apply` removes, recognized text in every note this
/// account can edit, and clears this device's active recognizer.
#[tauri::command]
pub fn ink_remove_recognized_text(
    app: AppHandle,
    db: tauri::State<'_, Db>,
    apply: bool,
) -> CommandResult<handwriting::Removal> {
    let _save = app.state::<crate::vault_jobs::Saves>().enter()?;
    let removal = db.with_conn_mut(|c| Ok(handwriting::remove_all(c, apply)?))?;
    if apply {
        let _ = app.emit(AppEvent::IndexStale.as_str(), Vec::<String>::new());
        let _ = app.emit(AppEvent::PluginsChanged.as_str(), ());
    }
    Ok(removal)
}

#[tauri::command]
pub fn ink_active_recognizer(db: tauri::State<'_, Db>) -> CommandResult<Option<String>> {
    Ok(db.with_conn(|c| Ok(handwriting::active_recognizer(c)?))?)
}

#[tauri::command]
pub fn ink_set_active_recognizer(
    app: AppHandle,
    db: tauri::State<'_, Db>,
    plugin_id: Option<String>,
) -> CommandResult<()> {
    db.with_conn(|c| Ok(handwriting::set_active_recognizer(c, plugin_id.as_deref())?))?;
    let _ = app.emit(AppEvent::PluginsChanged.as_str(), ());
    Ok(())
}

/// Each plugin's data on the note, for the note details.
#[tauri::command]
pub fn note_data_carried(
    db: tauri::State<'_, Db>,
    note_id: String,
) -> CommandResult<Vec<plugin_data::Carried>> {
    Ok(db.with_conn(|c| Ok(plugin_data::carried(c, &note_id)?))?)
}

/// The note `openOrCreateNote` with `match` opens: the plugin's oldest note
/// outside the trash whose value under `key` is `json`.
#[tauri::command]
pub fn note_data_lookup(
    db: tauri::State<'_, Db>,
    plugin_id: String,
    key: String,
    json: String,
) -> CommandResult<Option<String>> {
    Ok(db.with_conn(|c| Ok(plugin_data::lookup(c, &plugin_id, &key, &json)?))?)
}

/// Deletes one plugin's data from the note, as a synced edit.
#[tauri::command]
pub fn note_data_remove(
    app: AppHandle,
    db: tauri::State<'_, Db>,
    note_id: String,
    plugin_id: String,
) -> CommandResult<()> {
    let _save = app.state::<crate::vault_jobs::Saves>().enter()?;
    db.with_conn_mut(|c| Ok(plugin_data::remove(c, &note_id, &plugin_id)?))?;
    Ok(())
}
