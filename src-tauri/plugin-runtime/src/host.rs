//! The host services a plugin call can reach, shared by every runtime.
//!
//! The Wasm component's imports are a thin translation onto the methods of
//! [`HostContext`]. Permission checks, path containment, size limits and the
//! time budget all live here, once, apart from the component binding code.
//!
//! Note writes are deliberately absent. A plugin returns data and declarative
//! effects, and the app performs every write itself.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::Serialize;

use crate::cancel::CancelToken;
use crate::dates::{self, DateInput, TimeUnit};
use crate::error::{HostError, HostResult};
use crate::limits::{ExecutionBudget, Limits};
use crate::{markdown, paths, process};

pub const PERM_NOTES_READ: &str = "notes.read";
pub const PERM_STORAGE_READ: &str = "pluginStorage.read";
pub const PERM_STORAGE_WRITE: &str = "pluginStorage.write";
pub const PERM_NATIVE_TOOLS: &str = "nativeTools.runDeclared";
pub const PERM_INK_READ: &str = "ink.read";
pub const PERM_INK_WRITE: &str = "ink.writeRecognizedText";
pub const PERM_NOTE_DATA_READ: &str = "noteData.read";
pub const PERM_NOTE_DATA_WRITE: &str = "noteData.write";

/// Largest job payload, and the most jobs one call may queue.
pub const MAX_JOB_PAYLOAD_BYTES: usize = 16 * 1024;
pub const MAX_JOBS_PER_CALL: usize = 1000;
/// Longest text stored for one page.
pub const MAX_RECOGNIZED_TEXT_BYTES: usize = 64 * 1024;
const OTHER_NOTE: &str = "ink calls reach only the note this call is about";
/// `plugin_data::MAX_BYTES` and `MAX_KEY_BYTES` in storage-core.
pub const MAX_NOTE_DATA_BYTES: usize = 64 * 1024;
pub const MAX_NOTE_DATA_KEY_BYTES: usize = 512;
/// `plugin_data::MAX_INDEXED_STRING_BYTES` in storage-core.
pub const MAX_FINDABLE_STRING_BYTES: usize = 255;
const OTHER_NOTE_DATA: &str = "note data calls reach only the note this call is about";

/// Largest single file storage reads or writes. Plugin storage is for a
/// plugin's own state, not a corpus, and an unbounded read would pull an
/// arbitrary amount into guest memory in one call.
pub const MAX_STORAGE_FILE_BYTES: usize = 4 * 1024 * 1024;
/// Longest log line kept. The rest is cut off.
pub const MAX_LOG_LINE_BYTES: usize = 8 * 1024;
/// Log lines one call may write before the rest are dropped.
pub const MAX_LOG_LINES: u32 = 200;
pub const MAX_RANDOM_BYTES: u32 = 64 * 1024;

/// Read-only metadata for one note. Never the body: the snapshot is cheap to
/// build and copy. Field names are what plugins see in the JSON they read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NoteMeta {
    pub id: String,
    pub title: String,
    pub tags: Vec<String>,
    /// Editor kind (`markdown`, `kanban`, ...).
    pub kind: String,
    pub folder_id: Option<String>,
    /// Folder names from the root down, joined with ` / `.
    pub folder_path: String,
    pub created: String,
    pub modified: String,
}

/// Where a note query looks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderScope {
    /// Notes outside every folder.
    Root,
    /// Notes directly inside this folder.
    Folder(String),
}

/// A note a query matched, with its local created and modified days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatedNote<'a> {
    pub note: &'a NoteMeta,
    /// `YYYY-MM-DD` in local time; empty for an unparseable timestamp.
    pub created_day: String,
    pub modified_day: String,
}

/// Filters a note query applies together. An absent filter matches every note.
#[derive(Debug, Default)]
pub struct NoteQuery<'a> {
    pub folder: Option<&'a FolderScope>,
    /// Notes created or last modified on a local day in this inclusive
    /// `YYYY-MM-DD` range.
    pub days: Option<(&'a str, &'a str)>,
    pub titles: Option<&'a [String]>,
    /// At most this many notes.
    pub limit: Option<usize>,
}

#[derive(Debug)]
struct NoteDates {
    modified: Option<chrono::DateTime<chrono::Local>>,
    created_day: Option<chrono::NaiveDate>,
    modified_day: Option<chrono::NaiveDate>,
}

impl NoteDates {
    fn on_a_day_in(&self, (first, last): (chrono::NaiveDate, chrono::NaiveDate)) -> bool {
        [self.created_day, self.modified_day]
            .into_iter()
            .flatten()
            .any(|d| first <= d && d <= last)
    }
}

fn day_range((first, last): (&str, &str)) -> HostResult<(chrono::NaiveDate, chrono::NaiveDate)> {
    let day = |s: &str| {
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
            .map_err(|_| HostError::Invalid(format!("notes.query: '{s}' is not a YYYY-MM-DD day")))
    };
    Ok((day(first)?, day(last)?))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageEntry {
    pub name: String,
    pub is_dir: bool,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct ToolRunOptions {
    pub args: Vec<String>,
    pub stdin: Option<String>,
    pub timeout_ms: Option<u64>,
    pub output_base64: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRunOutput {
    pub status_code: Option<i32>,
    /// Empty when `output_base64` was set.
    pub stdout: String,
    pub stdout_base64: Option<String>,
    pub stderr: String,
    pub timed_out: bool,
}

/// A job a call asked to queue. Stored by the host after the call returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedJob {
    pub dedupe_key: String,
    pub payload: String,
    pub prepare: String,
    pub continuation: String,
    pub note_id: Option<String>,
    pub page_id: Option<String>,
}

/// Text a call asked to store. Written after the call returns, in a
/// transaction that checks the signature again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecognizedWrite {
    pub note_id: String,
    pub page_id: String,
    pub signature: String,
    pub text: String,
}

/// Note data a call asked to store, in the order it was set. Written after
/// the call returns, in a transaction that checks the size again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteDataWrite {
    pub note_id: String,
    pub key: String,
    /// JSON, or `None` to delete the key.
    pub value: Option<String>,
}

/// What a call asked the host to do once it returns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallEffects {
    pub jobs: Vec<QueuedJob>,
    pub texts: Vec<RecognizedWrite>,
    pub note_data: Vec<NoteDataWrite>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InkRecognized {
    pub text: String,
    pub signature: String,
    pub plugin: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InkPageInfo {
    pub id: String,
    pub signature: String,
    pub has_strokes: bool,
    pub recognized: Option<InkRecognized>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InkNote {
    pub editable: bool,
    pub pages: Vec<InkPageInfo>,
    /// The page's PNG and the signature of the strokes drawn, when the call
    /// may render a page and it has strokes.
    pub rendered: Option<(Vec<u8>, String)>,
}

/// The ink note a call is about: a note event's note, or a job's note and
/// page. `note` is `None` when it is not an ink note outside the trash.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InkSubject {
    pub note_id: String,
    pub page_id: Option<String>,
    pub note: Option<InkNote>,
}

/// The calling plugin's data on the note a call is about: a note event's
/// note, or a job's note. `note` is `None` when it is not a note outside the
/// trash.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteDataSubject {
    pub note_id: String,
    pub note: Option<NoteData>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteData {
    pub editable: bool,
    /// Key to JSON text.
    pub entries: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InkWriteError {
    Stale,
    NotActiveRecognizer,
    ReadOnly,
    Denied(&'static str),
    Invalid(String),
}

/// Everything the host needs to set up one call.
#[derive(Debug, Clone, Default)]
pub struct CallSetup {
    pub plugin_id: String,
    /// What the user granted, from the database record, never from the
    /// manifest on disk.
    pub permissions: Vec<String>,
    /// Snapshot behind `notes.*`. Empty unless `notes.read` was granted.
    pub notes: Vec<NoteMeta>,
    /// Every declared native tool by manifest id, resolved to its binary.
    /// `None` is declared but not found, which is always the case on mobile.
    pub native_tools: HashMap<String, Option<PathBuf>>,
    /// The plugin's own data directory: the root of storage and the working
    /// directory of native tools. `None` turns both off.
    pub data_root: Option<PathBuf>,
    pub cancel: CancelToken,
    /// Snapshot behind `ink.*`. `None` when the call is about no note.
    pub ink: Option<InkSubject>,
    /// Whether the plugin is this device's active recognizer.
    pub active_recognizer: bool,
    /// Snapshot behind `note-data.*`. `None` when the call is about no note.
    pub note_data: Option<NoteDataSubject>,
    /// Snapshot behind `note-data.find`, ordered by key, value and note.
    /// Empty unless `noteData.read` was granted.
    pub note_index: Vec<IndexedNoteData>,
}

/// One value `note-data.find` can find: `plugin_data::Indexed` in
/// storage-core.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexedNoteData {
    pub note_id: String,
    pub key: String,
    /// A JSON string or number.
    pub json: String,
}

/// A value `note-data.find` orders by: numbers before strings, numbers by
/// value and strings by their UTF-8 bytes, as SQLite orders the index.
#[derive(Debug, Clone, PartialEq)]
enum Findable {
    Number(f64),
    Text(String),
}

impl Findable {
    fn parse(json: &str) -> Option<Self> {
        match serde_json::from_str(json).ok()? {
            serde_json::Value::Number(n) => Some(Self::Number(n.as_f64()?)),
            serde_json::Value::String(s) if s.len() <= MAX_FINDABLE_STRING_BYTES => {
                Some(Self::Text(s))
            }
            _ => None,
        }
    }
}

impl PartialOrd for Findable {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        use std::cmp::Ordering::*;
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a.partial_cmp(b),
            (Self::Number(_), Self::Text(_)) => Some(Less),
            (Self::Text(_), Self::Number(_)) => Some(Greater),
            (Self::Text(a), Self::Text(b)) => Some(a.as_bytes().cmp(b.as_bytes())),
        }
    }
}

/// The host side of one plugin call.
#[derive(Debug)]
pub struct HostContext {
    plugin_id: String,
    permissions: BTreeSet<String>,
    notes: Arc<Vec<NoteMeta>>,
    native_tools: Arc<HashMap<String, Option<PathBuf>>>,
    data_root: Option<PathBuf>,
    budget: ExecutionBudget,
    cancel: CancelToken,
    log_lines: Cell<u32>,
    dated: std::cell::OnceCell<Vec<NoteDates>>,
    ink: Option<InkSubject>,
    active_recognizer: bool,
    note_data: std::cell::RefCell<Option<NoteDataSubject>>,
    note_index: Vec<IndexedNoteData>,
    effects: std::cell::RefCell<CallEffects>,
}

impl HostContext {
    /// Start the call's clock and wrap up what it may reach.
    pub fn new(setup: CallSetup, limits: Limits, native_allowance: Duration) -> Self {
        Self {
            plugin_id: setup.plugin_id,
            permissions: setup.permissions.into_iter().collect(),
            notes: Arc::new(setup.notes),
            native_tools: Arc::new(setup.native_tools),
            data_root: setup.data_root,
            budget: ExecutionBudget::start(limits.timeout, native_allowance),
            cancel: setup.cancel,
            log_lines: Cell::new(0),
            dated: std::cell::OnceCell::new(),
            ink: setup.ink,
            active_recognizer: setup.active_recognizer,
            note_data: std::cell::RefCell::new(setup.note_data),
            note_index: setup.note_index,
            effects: Default::default(),
        }
    }

    /// What the call asked the host to do once it returns.
    pub fn take_effects(&self) -> CallEffects {
        self.effects.take()
    }

    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    pub fn granted(&self, permission: &str) -> bool {
        self.permissions.contains(permission)
    }

    fn require(&self, permission: &'static str) -> HostResult<()> {
        if self.granted(permission) {
            Ok(())
        } else {
            Err(HostError::Denied(permission))
        }
    }

    pub fn cancel_token(&self) -> &CancelToken {
        &self.cancel
    }

    /// [`HostError::Cancelled`] or [`HostError::Budget`] once the call has to
    /// stop. Runtimes call this from their interrupt hooks.
    pub fn check(&self) -> HostResult<()> {
        if self.cancel.is_cancelled() {
            return Err(HostError::Cancelled);
        }
        self.budget.check()
    }

    // ---- Always available -------------------------------------------------

    /// One line in the app log, tagged with the plugin id.
    pub fn log(&self, level: LogLevel, message: &str) {
        let count = self.log_lines.get();
        if count > MAX_LOG_LINES {
            return;
        }
        self.log_lines.set(count + 1);
        if count == MAX_LOG_LINES {
            log::warn!(
                "[plugin {}] more than {MAX_LOG_LINES} log lines in one call; dropping the rest",
                self.plugin_id
            );
            return;
        }
        let mut line = message;
        if line.len() > MAX_LOG_LINE_BYTES {
            let mut end = MAX_LOG_LINE_BYTES;
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            line = &line[..end];
        }
        let level = match level {
            LogLevel::Debug => log::Level::Debug,
            LogLevel::Info => log::Level::Info,
            LogLevel::Warn => log::Level::Warn,
            LogLevel::Error => log::Level::Error,
        };
        log::log!(level, "[plugin {}] {line}", self.plugin_id);
    }

    pub fn uuid(&self) -> String {
        uuid::Uuid::new_v4().to_string()
    }

    pub fn random_bytes(&self, len: u32) -> HostResult<Vec<u8>> {
        if len > MAX_RANDOM_BYTES {
            return Err(HostError::Invalid(format!(
                "random-bytes: at most {MAX_RANDOM_BYTES} bytes per call"
            )));
        }
        let mut buf = vec![0; len as usize];
        getrandom::fill(&mut buf)
            .map_err(|e| HostError::Io(std::io::Error::other(e.to_string())))?;
        Ok(buf)
    }

    pub fn now_millis(&self) -> u64 {
        u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or(0)
    }

    pub fn now_rfc3339(&self) -> String {
        dates::now().to_rfc3339()
    }

    /// The current local time, shifted by whole days, then formatted.
    pub fn date_now(&self, pattern: &str, offset_days: i64, locale: &str) -> HostResult<String> {
        let shifted = dates::add(dates::now(), offset_days, TimeUnit::Day)
            .ok_or_else(|| HostError::Invalid("date offset is out of range".into()))?;
        Ok(dates::format(&shifted, pattern, locale))
    }

    pub fn date_format(
        &self,
        input: &DateInput,
        pattern: &str,
        locale: &str,
    ) -> HostResult<String> {
        let dt = input.to_local().ok_or_else(|| {
            HostError::Invalid("date input must be an RFC3339 string or epoch seconds".into())
        })?;
        Ok(dates::format(&dt, pattern, locale))
    }

    pub fn date_add(&self, input: &DateInput, amount: i64, unit: TimeUnit) -> HostResult<String> {
        let dt = input.to_local().ok_or_else(|| {
            HostError::Invalid("date input must be an RFC3339 string or epoch seconds".into())
        })?;
        dates::add(dt, amount, unit)
            .map(|shifted| shifted.to_rfc3339())
            .ok_or_else(|| HostError::Invalid("date shift is out of range".into()))
    }

    pub fn frontmatter(&self, fields: &serde_json::Value) -> HostResult<String> {
        markdown::frontmatter(fields)
    }

    // ---- notes.read --------------------------------------------------------

    pub fn notes_all(&self) -> HostResult<&[NoteMeta]> {
        self.require(PERM_NOTES_READ)?;
        Ok(&self.notes)
    }

    pub fn notes_get(&self, id: &str) -> HostResult<Option<&NoteMeta>> {
        self.require(PERM_NOTES_READ)?;
        Ok(self.notes.iter().find(|n| n.id == id))
    }

    /// Each note's last-modified time and local created and modified days,
    /// worked out once per call however many queries ask.
    fn dated(&self) -> &[NoteDates] {
        self.dated.get_or_init(|| {
            let local = |timestamp: &str| DateInput::Rfc3339(timestamp.into()).to_local();
            self.notes
                .iter()
                .map(|note| {
                    let modified = local(&note.modified);
                    NoteDates {
                        created_day: local(&note.created).map(|dt| dt.date_naive()),
                        modified_day: modified.map(|dt| dt.date_naive()),
                        modified,
                    }
                })
                .collect()
        })
    }

    /// The notes matching every filter in `query`, most recently modified
    /// first, with their local created and modified days.
    pub fn notes_query(&self, query: &NoteQuery<'_>) -> HostResult<Vec<DatedNote<'_>>> {
        self.require(PERM_NOTES_READ)?;
        let range = query.days.map(day_range).transpose()?;
        let titles: Option<std::collections::HashSet<&str>> =
            query.titles.map(|t| t.iter().map(String::as_str).collect());
        let mut matches: Vec<(&NoteMeta, &NoteDates)> = self
            .notes
            .iter()
            .zip(self.dated())
            .filter(|(note, dates)| {
                titles
                    .as_ref()
                    .is_none_or(|t| t.contains(note.title.as_str()))
                    && match query.folder {
                        None => true,
                        Some(FolderScope::Root) => note.folder_id.is_none(),
                        Some(FolderScope::Folder(id)) => {
                            note.folder_id.as_deref() == Some(id.as_str())
                        }
                    }
                    && range.is_none_or(|range| dates.on_a_day_in(range))
            })
            .collect();
        // Unparseable times sort last.
        matches.sort_by_key(|(_, dates)| std::cmp::Reverse(dates.modified));
        matches.truncate(query.limit.unwrap_or(usize::MAX));
        let text = |d: Option<chrono::NaiveDate>| d.map(|d| d.to_string()).unwrap_or_default();
        Ok(matches
            .into_iter()
            .map(|(note, dates)| DatedNote {
                note,
                created_day: text(dates.created_day),
                modified_day: text(dates.modified_day),
            })
            .collect())
    }

    /// For each local day `first` through `last` with any, how many notes
    /// were created or last modified on it, a note counted once per day.
    pub fn notes_count_by_day(&self, first: &str, last: &str) -> HostResult<Vec<(String, u32)>> {
        self.require(PERM_NOTES_READ)?;
        let range = day_range((first, last))?;
        let mut counts = std::collections::BTreeMap::<chrono::NaiveDate, u32>::new();
        for dates in self.dated() {
            let inside = |d: &chrono::NaiveDate| range.0 <= *d && *d <= range.1;
            let created = dates.created_day.filter(inside);
            let modified = dates.modified_day.filter(inside);
            for day in created
                .into_iter()
                .chain(modified.filter(|m| Some(*m) != created))
            {
                *counts.entry(day).or_default() += 1;
            }
        }
        Ok(counts
            .into_iter()
            .map(|(day, count)| (day.to_string(), count))
            .collect())
    }

    // ---- jobs ---------------------------------------------------------------

    pub fn jobs_queue(&self, job: QueuedJob) -> HostResult<()> {
        if job.payload.len() > MAX_JOB_PAYLOAD_BYTES {
            return Err(HostError::Invalid(format!(
                "jobs.queue: the payload is {} bytes, more than the {MAX_JOB_PAYLOAD_BYTES} allowed",
                job.payload.len()
            )));
        }
        if serde_json::from_str::<serde_json::Value>(&job.payload).is_err() {
            return Err(HostError::Invalid(
                "jobs.queue: the payload is not JSON".into(),
            ));
        }
        if job.dedupe_key.is_empty() || job.dedupe_key.len() > 512 {
            return Err(HostError::Invalid(
                "jobs.queue: the dedupe key must be 1 to 512 bytes".into(),
            ));
        }
        if job.prepare.is_empty() || job.continuation.is_empty() {
            return Err(HostError::Invalid(
                "jobs.queue: a job needs a prepare and a continuation export".into(),
            ));
        }
        if job.page_id.is_some() && job.note_id.is_none() {
            return Err(HostError::Invalid(
                "jobs.queue: a page needs its note".into(),
            ));
        }
        let mut effects = self.effects.borrow_mut();
        if effects.jobs.len() >= MAX_JOBS_PER_CALL {
            return Err(HostError::Invalid(format!(
                "jobs.queue: at most {MAX_JOBS_PER_CALL} jobs per call"
            )));
        }
        effects.jobs.push(job);
        Ok(())
    }

    // ---- ink.read / ink.writeRecognizedText --------------------------------

    fn ink_note(&self, note: &str) -> HostResult<&InkNote> {
        self.require(PERM_INK_READ)?;
        let subject = self
            .ink
            .as_ref()
            .filter(|s| s.note_id == note)
            .ok_or_else(|| HostError::Invalid(OTHER_NOTE.into()))?;
        subject
            .note
            .as_ref()
            .ok_or_else(|| HostError::Unavailable(format!("{note} is not an ink note")))
    }

    pub fn ink_pages(&self, note: &str) -> HostResult<&InkNote> {
        self.ink_note(note)
    }

    pub fn ink_render_page(&self, note: &str, page: &str) -> HostResult<Option<(Vec<u8>, String)>> {
        let ink = self.ink_note(note)?;
        if self.ink.as_ref().and_then(|s| s.page_id.as_deref()) != Some(page) {
            return Err(HostError::Invalid(
                "ink.render-page: only the job's own page can be rendered".into(),
            ));
        }
        Ok(ink.rendered.clone())
    }

    pub fn ink_is_active_recognizer(&self) -> bool {
        self.active_recognizer
    }

    /// Checked against the snapshot now and against the vault when written.
    pub fn ink_set_recognized_text(&self, write: RecognizedWrite) -> Result<(), InkWriteError> {
        if !self.granted(PERM_INK_WRITE) {
            return Err(InkWriteError::Denied(PERM_INK_WRITE));
        }
        let ink = self.ink_note(&write.note_id).map_err(|e| match e {
            HostError::Denied(p) => InkWriteError::Denied(p),
            other => InkWriteError::Invalid(other.to_string()),
        })?;
        if write.text.len() > MAX_RECOGNIZED_TEXT_BYTES {
            return Err(InkWriteError::Invalid(format!(
                "ink.set-recognized-text: the text is {} bytes, more than the {MAX_RECOGNIZED_TEXT_BYTES} allowed",
                write.text.len()
            )));
        }
        if !self.active_recognizer {
            return Err(InkWriteError::NotActiveRecognizer);
        }
        if !ink.editable {
            return Err(InkWriteError::ReadOnly);
        }
        if !ink
            .pages
            .iter()
            .any(|p| p.id == write.page_id && p.has_strokes && p.signature == write.signature)
        {
            return Err(InkWriteError::Stale);
        }
        let mut effects = self.effects.borrow_mut();
        effects
            .texts
            .retain(|w| !(w.note_id == write.note_id && w.page_id == write.page_id));
        effects.texts.push(write);
        Ok(())
    }

    // ---- noteData.read / .write ---------------------------------------------

    /// The note's data as this call left it so far, after checking the
    /// permission and that the call is about `note`.
    fn note_data<T>(
        &self,
        permission: &'static str,
        note: &str,
        f: impl FnOnce(&mut NoteData) -> HostResult<T>,
    ) -> HostResult<T> {
        self.require(permission)?;
        let mut subject = self.note_data.borrow_mut();
        let subject = subject
            .as_mut()
            .filter(|s| s.note_id == note)
            .ok_or_else(|| HostError::Invalid(OTHER_NOTE_DATA.into()))?;
        let data = subject.note.as_mut().ok_or_else(|| {
            HostError::Unavailable(format!("{note} is not a note outside the trash"))
        })?;
        f(data)
    }

    pub fn note_data_get(&self, note: &str, key: &str) -> HostResult<Option<String>> {
        self.note_data(PERM_NOTE_DATA_READ, note, |data| {
            Ok(data.entries.get(key).cloned())
        })
    }

    pub fn note_data_keys(&self, note: &str) -> HostResult<Vec<String>> {
        self.note_data(PERM_NOTE_DATA_READ, note, |data| {
            Ok(data.entries.keys().cloned().collect())
        })
    }

    /// Checked against the snapshot now and against the vault when written.
    /// `None` deletes the key.
    pub fn note_data_set(&self, note: &str, key: &str, value: Option<&str>) -> HostResult<()> {
        let call = if value.is_some() {
            "note-data.set"
        } else {
            "note-data.delete"
        };
        self.note_data(PERM_NOTE_DATA_WRITE, note, |data| {
            if key.is_empty() || key.len() > MAX_NOTE_DATA_KEY_BYTES {
                return Err(HostError::Invalid(format!(
                    "{call}: a key must be 1 to {MAX_NOTE_DATA_KEY_BYTES} bytes"
                )));
            }
            if let Some(value) = value {
                if serde_json::from_str::<serde_json::Value>(value).is_err() {
                    return Err(HostError::Invalid(format!("{call}: the value is not JSON")));
                }
            }
            if value.is_none() && !data.entries.contains_key(key) {
                return Ok(());
            }
            if !data.editable {
                return Err(HostError::Unavailable(format!(
                    "{note} is in a shared folder this account may not edit"
                )));
            }
            let size = |entries: &std::collections::BTreeMap<String, String>| -> usize {
                entries.iter().map(|(k, v)| k.len() + v.len()).sum()
            };
            let before = size(&data.entries);
            let mut entries = data.entries.clone();
            match value {
                Some(value) => entries.insert(key.into(), value.into()),
                None => entries.remove(key),
            };
            let size = size(&entries);
            // Data a merge took past the cap may still shrink.
            if size > MAX_NOTE_DATA_BYTES && size > before {
                return Err(HostError::Invalid(format!(
                    "{call}: the plugin's data on this note would be {size} bytes, more than the {MAX_NOTE_DATA_BYTES} allowed"
                )));
            }
            data.entries = entries;
            self.effects.borrow_mut().note_data.push(NoteDataWrite {
                note_id: note.into(),
                key: key.into(),
                value: value.map(str::to_string),
            });
            Ok(())
        })
    }

    /// The notes whose value under `key` lies in `first..=last`, as
    /// `(note, value JSON)`, ordered by value and note.
    pub fn note_data_find(
        &self,
        key: &str,
        first: &str,
        last: &str,
    ) -> HostResult<Vec<(String, String)>> {
        self.require(PERM_NOTE_DATA_READ)?;
        let bound = |json: &str, name: &str| {
            Findable::parse(json).ok_or_else(|| {
                HostError::Invalid(format!(
                    "note-data.find: {name} must be a JSON number or a string of at most {MAX_FINDABLE_STRING_BYTES} bytes"
                ))
            })
        };
        let (first, last) = (bound(first, "first")?, bound(last, "last")?);
        Ok(self
            .note_index
            .iter()
            .filter(|entry| entry.key == key)
            .filter(|entry| {
                Findable::parse(&entry.json).is_some_and(|value| first <= value && value <= last)
            })
            .map(|entry| (entry.note_id.clone(), entry.json.clone()))
            .collect())
    }

    // ---- pluginStorage.read / .write --------------------------------------

    fn storage_root(&self) -> HostResult<&PathBuf> {
        self.data_root
            .as_ref()
            .ok_or_else(|| HostError::Unavailable("this plugin has no data directory".into()))
    }

    /// A stored file as text, or `None` when it does not exist. "Have I stored
    /// this yet?" is the common first call and should not need error handling.
    pub fn storage_read(&self, rel: &str) -> HostResult<Option<String>> {
        self.require(PERM_STORAGE_READ)?;
        let root = self.storage_root()?;
        let path = paths::join_rel(root, rel, false)?;
        if !path.exists() {
            return Ok(None);
        }
        // Containment first, then size, then read. Canonicalizing is what
        // stops a symlink that points out of the data root before its target
        // is opened.
        paths::ensure_inside_root(root, &path)?;
        if !path.is_file() {
            return Ok(None);
        }
        let len = std::fs::metadata(&path)?.len();
        if len > MAX_STORAGE_FILE_BYTES as u64 {
            return Err(HostError::Invalid(format!(
                "storage.read: '{rel}' is larger than {MAX_STORAGE_FILE_BYTES} bytes"
            )));
        }
        let bytes = std::fs::read(&path)?;
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }

    /// The entries of a directory, sorted by name. Missing lists as empty.
    pub fn storage_list(&self, rel: &str) -> HostResult<Vec<StorageEntry>> {
        self.require(PERM_STORAGE_READ)?;
        let root = self.storage_root()?;
        let dir = paths::join_rel(root, rel, true)?;
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Ok(Vec::new());
        };
        paths::ensure_inside_root(root, &dir)?;
        let mut out: Vec<StorageEntry> = entries
            .flatten()
            .filter_map(|entry| {
                let meta = entry.metadata().ok()?;
                Some(StorageEntry {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    is_dir: meta.is_dir(),
                    size_bytes: meta.len(),
                })
            })
            .collect();
        // A plugin that renders the list should not see it reshuffle between
        // calls because the filesystem felt like it.
        out.sort_by(|a, b| {
            (&a.name, a.is_dir, a.size_bytes).cmp(&(&b.name, b.is_dir, b.size_bytes))
        });
        Ok(out)
    }

    pub fn storage_write(&self, rel: &str, contents: &str) -> HostResult<()> {
        self.require(PERM_STORAGE_WRITE)?;
        if contents.len() > MAX_STORAGE_FILE_BYTES {
            return Err(HostError::Invalid(format!(
                "storage.write: '{rel}' exceeds {MAX_STORAGE_FILE_BYTES} bytes"
            )));
        }
        let root = self.storage_root()?;
        let path = paths::join_rel(root, rel, false)?;
        if let Some(parent) = path.parent() {
            paths::create_dir_inside(root, parent)?;
        }
        // A symlink at the target itself would be followed by the write.
        paths::ensure_write_target_safe(root, &path)?;
        std::fs::write(&path, contents)?;
        Ok(())
    }

    /// Remove a file or a tree. Removing what is not there succeeds.
    pub fn storage_delete(&self, rel: &str) -> HostResult<()> {
        self.require(PERM_STORAGE_WRITE)?;
        let root = self.storage_root()?;
        let path = paths::join_rel(root, rel, false)?;
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok(());
        }
        if std::fs::symlink_metadata(&path)?.file_type().is_symlink() {
            // Check the parent without following the final link. A symlinked
            // ancestor could otherwise make us unlink a file outside the root.
            paths::ensure_inside_root(root, path.parent().expect("storage path has a parent"))?;
            std::fs::remove_file(&path)?;
            return Ok(());
        }
        paths::ensure_inside_root(root, &path)?;
        if path.is_dir() {
            std::fs::remove_dir_all(&path)?;
        } else {
            std::fs::remove_file(&path)?;
        }
        Ok(())
    }

    // ---- nativeTools.runDeclared ------------------------------------------

    pub fn tool_available(&self, tool_id: &str) -> HostResult<bool> {
        self.require(PERM_NATIVE_TOOLS)?;
        Ok(self
            .native_tools
            .get(tool_id)
            .is_some_and(|path| path.is_some()))
    }

    /// Run a declared tool and wait for it. Its wall time is credited back to
    /// the script budget, within the call's fixed ceiling.
    pub fn tool_run(&self, tool_id: &str, options: ToolRunOptions) -> HostResult<ToolRunOutput> {
        self.require(PERM_NATIVE_TOOLS)?;
        let binary = match self.native_tools.get(tool_id) {
            None => {
                return Err(HostError::Invalid(format!(
                    "tool '{tool_id}' is not declared in the manifest"
                )))
            }
            Some(None) => {
                return Err(HostError::Unavailable(format!(
                    "tool '{tool_id}' is not available"
                )))
            }
            Some(Some(path)) => path.clone(),
        };
        let cwd = self
            .data_root
            .clone()
            .ok_or_else(|| HostError::Unavailable("no working directory available".into()))?;
        self.check()?;
        let timeout_ms = self.budget.native_timeout_ms(options.timeout_ms)?;
        let started = Instant::now();
        let output = process::run(
            binary,
            cwd,
            options.args,
            options.stdin,
            Some(timeout_ms),
            Some(&self.cancel),
        );
        self.budget.credit(started.elapsed());
        self.check()?;
        let output = output?;
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let (stdout, stdout_base64) = if options.output_base64 {
            // Binary output is not valid UTF-8, so it travels as base64.
            (
                String::new(),
                Some(base64::engine::general_purpose::STANDARD.encode(&output.stdout)),
            )
        } else {
            (String::from_utf8_lossy(&output.stdout).into_owned(), None)
        };
        Ok(ToolRunOutput {
            status_code: output.status_code,
            stdout,
            stdout_base64,
            stderr,
            timed_out: output.timed_out,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits;

    fn ctx(permissions: &[&str], data_root: Option<PathBuf>) -> HostContext {
        HostContext::new(
            CallSetup {
                plugin_id: "com.test.plugin".into(),
                permissions: permissions.iter().map(|p| p.to_string()).collect(),
                data_root,
                ..CallSetup::default()
            },
            limits::WASM.resolve(None, None),
            limits::NATIVE_ALLOWANCE,
        )
    }

    fn ink_ctx(permissions: &[&str], active: bool, editable: bool) -> HostContext {
        HostContext::new(
            CallSetup {
                plugin_id: "com.test.plugin".into(),
                permissions: permissions.iter().map(|p| p.to_string()).collect(),
                ink: Some(InkSubject {
                    note_id: "n".into(),
                    page_id: Some("a".into()),
                    note: Some(InkNote {
                        editable,
                        pages: vec![
                            InkPageInfo {
                                id: "a".into(),
                                signature: "1:a".into(),
                                has_strokes: true,
                                recognized: None,
                            },
                            InkPageInfo {
                                id: "b".into(),
                                signature: "0:0".into(),
                                has_strokes: false,
                                recognized: None,
                            },
                        ],
                        rendered: Some((vec![1, 2], "1:a".into())),
                    }),
                }),
                active_recognizer: active,
                ..CallSetup::default()
            },
            limits::WASM.resolve(None, None),
            limits::NATIVE_ALLOWANCE,
        )
    }

    fn text(page: &str, signature: &str) -> RecognizedWrite {
        RecognizedWrite {
            note_id: "n".into(),
            page_id: page.into(),
            signature: signature.into(),
            text: "hi".into(),
        }
    }

    #[test]
    fn ink_calls_reach_only_the_subject_and_its_page() {
        let host = ink_ctx(&[PERM_INK_READ], false, true);
        assert_eq!(host.ink_pages("n").unwrap().pages.len(), 2);
        assert!(matches!(
            host.ink_pages("other"),
            Err(HostError::Invalid(_))
        ));
        assert_eq!(host.ink_render_page("n", "a").unwrap().unwrap().1, "1:a");
        assert!(matches!(
            host.ink_render_page("n", "b"),
            Err(HostError::Invalid(_))
        ));
        let denied = ink_ctx(&[], false, true);
        assert!(matches!(
            denied.ink_pages("n"),
            Err(HostError::Denied(PERM_INK_READ))
        ));
    }

    #[test]
    fn recognized_text_is_checked_against_the_snapshot_and_kept_for_later() {
        let both = [PERM_INK_READ, PERM_INK_WRITE];
        assert_eq!(
            ink_ctx(&[PERM_INK_READ], true, true).ink_set_recognized_text(text("a", "1:a")),
            Err(InkWriteError::Denied(PERM_INK_WRITE))
        );
        assert_eq!(
            ink_ctx(&both, false, true).ink_set_recognized_text(text("a", "1:a")),
            Err(InkWriteError::NotActiveRecognizer)
        );
        assert_eq!(
            ink_ctx(&both, true, false).ink_set_recognized_text(text("a", "1:a")),
            Err(InkWriteError::ReadOnly)
        );
        let host = ink_ctx(&both, true, true);
        for (page, signature) in [("a", "1:old"), ("b", "0:0"), ("gone", "1:a")] {
            assert_eq!(
                host.ink_set_recognized_text(text(page, signature)),
                Err(InkWriteError::Stale),
                "{page}"
            );
        }
        host.ink_set_recognized_text(text("a", "1:a")).unwrap();
        host.ink_set_recognized_text(text("a", "1:a")).unwrap();
        assert_eq!(host.take_effects().texts, vec![text("a", "1:a")]);
    }

    fn data_ctx(permissions: &[&str], data: Option<NoteData>) -> HostContext {
        HostContext::new(
            CallSetup {
                plugin_id: "com.test.plugin".into(),
                permissions: permissions.iter().map(|p| p.to_string()).collect(),
                note_data: Some(NoteDataSubject {
                    note_id: "n".into(),
                    note: data,
                }),
                ..CallSetup::default()
            },
            limits::WASM.resolve(None, None),
            limits::NATIVE_ALLOWANCE,
        )
    }

    fn data(editable: bool) -> Option<NoteData> {
        Some(NoteData {
            editable,
            entries: [("kept".to_string(), "1".to_string())].into(),
        })
    }

    fn written(key: &str, value: Option<&str>) -> NoteDataWrite {
        NoteDataWrite {
            note_id: "n".into(),
            key: key.into(),
            value: value.map(str::to_string),
        }
    }

    #[test]
    fn note_data_reads_its_own_writes_and_collects_them() {
        let host = data_ctx(&[PERM_NOTE_DATA_READ, PERM_NOTE_DATA_WRITE], data(true));
        assert_eq!(
            host.note_data_get("n", "kept").unwrap().as_deref(),
            Some("1")
        );
        host.note_data_set("n", "a", Some(r#"{"x":1}"#)).unwrap();
        host.note_data_set("n", "kept", None).unwrap();
        host.note_data_set("n", "missing", None).unwrap();
        assert_eq!(host.note_data_keys("n").unwrap(), ["a"]);
        assert_eq!(
            host.note_data_get("n", "a").unwrap().as_deref(),
            Some(r#"{"x":1}"#)
        );
        assert_eq!(host.note_data_get("n", "kept").unwrap(), None);
        assert_eq!(
            host.take_effects().note_data,
            [written("a", Some(r#"{"x":1}"#)), written("kept", None)]
        );
    }

    #[test]
    fn note_data_reaches_only_the_subject_and_needs_its_grants() {
        let host = data_ctx(&[PERM_NOTE_DATA_READ, PERM_NOTE_DATA_WRITE], data(true));
        assert!(matches!(
            host.note_data_get("other", "kept"),
            Err(HostError::Invalid(_))
        ));
        assert!(matches!(
            host.note_data_set("other", "a", Some("1")),
            Err(HostError::Invalid(_))
        ));
        let read = data_ctx(&[PERM_NOTE_DATA_READ], data(true));
        assert!(matches!(
            read.note_data_set("n", "a", Some("1")),
            Err(HostError::Denied(PERM_NOTE_DATA_WRITE))
        ));
        let write = data_ctx(&[PERM_NOTE_DATA_WRITE], data(true));
        assert!(matches!(
            write.note_data_keys("n"),
            Err(HostError::Denied(PERM_NOTE_DATA_READ))
        ));
        let none = ctx(&[PERM_NOTE_DATA_READ], None);
        assert!(matches!(
            none.note_data_keys("n"),
            Err(HostError::Invalid(_))
        ));
        let trashed = data_ctx(&[PERM_NOTE_DATA_READ], None);
        assert!(matches!(
            trashed.note_data_keys("n"),
            Err(HostError::Unavailable(_))
        ));
    }

    #[test]
    fn note_data_find_orders_numbers_before_strings_by_value() {
        let indexed = |note: &str, json: &str| IndexedNoteData {
            note_id: note.into(),
            key: "k".into(),
            json: json.into(),
        };
        let host = HostContext::new(
            CallSetup {
                permissions: vec![PERM_NOTE_DATA_READ.into()],
                note_index: vec![
                    indexed("a", "1"),
                    indexed("b", "2.5"),
                    indexed("c", "3"),
                    indexed("d", "\"10\""),
                    indexed("e", "\"9\""),
                    indexed("f", "\"é\""),
                ],
                ..CallSetup::default()
            },
            limits::WASM.resolve(None, None),
            limits::NATIVE_ALLOWANCE,
        );
        let notes = |first: &str, last: &str| -> Vec<String> {
            host.note_data_find("k", first, last)
                .unwrap()
                .into_iter()
                .map(|(note, _)| note)
                .collect()
        };
        assert_eq!(notes("1", "2.5"), ["a", "b"]);
        assert_eq!(notes("3.0", "3"), ["c"]);
        assert_eq!(notes("0", "\"\""), ["a", "b", "c"]);
        assert_eq!(notes("\"1\"", "\"9\""), ["d", "e"]);
        assert_eq!(notes("\"z\"", "\"ÿ\""), ["f"]);
        assert!(notes("4", "2").is_empty());
        assert!(host.note_data_find("other", "0", "9").unwrap().is_empty());
        for bad in ["{}", "[1]", "true", "null", "nope"] {
            assert!(matches!(
                host.note_data_find("k", bad, "1"),
                Err(HostError::Invalid(_))
            ));
        }
        let denied = HostContext::new(
            CallSetup::default(),
            limits::WASM.resolve(None, None),
            limits::NATIVE_ALLOWANCE,
        );
        assert!(matches!(
            denied.note_data_find("k", "1", "2"),
            Err(HostError::Denied(_))
        ));
    }

    #[test]
    fn note_data_refuses_what_could_not_be_stored() {
        let both = [PERM_NOTE_DATA_READ, PERM_NOTE_DATA_WRITE];
        let host = data_ctx(&both, data(true));
        for key in ["", &"k".repeat(MAX_NOTE_DATA_KEY_BYTES + 1)] {
            assert!(matches!(
                host.note_data_set("n", key, Some("1")),
                Err(HostError::Invalid(_))
            ));
        }
        assert!(matches!(
            host.note_data_set("n", "a", Some("{nope")),
            Err(HostError::Invalid(_))
        ));
        let fits = format!("\"{}\"", "x".repeat(MAX_NOTE_DATA_BYTES - 5 - 3));
        host.note_data_set("n", "a", Some(&fits)).unwrap();
        let Err(HostError::Invalid(message)) = host.note_data_set("n", "b", Some("1")) else {
            panic!("a write past the cap was taken");
        };
        assert!(message.contains("65536"), "{message}");
        assert_eq!(
            host.note_data_get("n", "a").unwrap().as_deref(),
            Some(fits.as_str())
        );
        assert_eq!(host.take_effects().note_data.len(), 1);

        let host = data_ctx(&both, data(false));
        assert!(matches!(
            host.note_data_set("n", "a", Some("1")),
            Err(HostError::Unavailable(_))
        ));
        assert!(host.take_effects().note_data.is_empty());

        // Data a merge took past the cap may still shrink.
        let half = format!("\"{}\"", "x".repeat(MAX_NOTE_DATA_BYTES / 2));
        let host = data_ctx(
            &both,
            Some(NoteData {
                editable: true,
                entries: [("a", &half), ("b", &half), ("c", &"1".to_string())]
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .into(),
            }),
        );
        assert!(matches!(
            host.note_data_set("n", "d", Some("1")),
            Err(HostError::Invalid(_))
        ));
        host.note_data_set("n", "c", None).unwrap();
        host.note_data_set("n", "a", Some("1")).unwrap();
    }

    #[test]
    fn queued_jobs_are_checked_and_collected() {
        let host = ctx(&[], None);
        let job = |payload: &str| QueuedJob {
            dedupe_key: "k".into(),
            payload: payload.into(),
            prepare: "prepare".into(),
            continuation: "done".into(),
            note_id: Some("n".into()),
            page_id: None,
        };
        host.jobs_queue(job("{}")).unwrap();
        assert!(host.jobs_queue(job("not json")).is_err());
        let big = format!("\"{}\"", "x".repeat(MAX_JOB_PAYLOAD_BYTES));
        assert!(host.jobs_queue(job(&big)).is_err());
        let mut orphan = job("{}");
        orphan.note_id = None;
        orphan.page_id = Some("a".into());
        assert!(host.jobs_queue(orphan).is_err());
        assert_eq!(host.take_effects().jobs, vec![job("{}")]);
    }

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ms-host-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn note(id: &str, title: &str) -> NoteMeta {
        NoteMeta {
            id: id.into(),
            title: title.into(),
            tags: vec![],
            kind: "markdown".into(),
            folder_id: None,
            folder_path: String::new(),
            created: "2026-07-26T00:00:00Z".into(),
            modified: "2026-07-26T00:00:00Z".into(),
        }
    }

    #[test]
    fn every_capability_is_denied_without_its_permission() {
        let root = scratch();
        let host = ctx(&[], Some(root.clone()));
        let denied = |r: HostResult<()>, p: &str| match r {
            Err(HostError::Denied(name)) => assert_eq!(name, p),
            other => panic!("expected denial of {p}, got {other:?}"),
        };
        denied(host.notes_all().map(drop), PERM_NOTES_READ);
        denied(host.notes_get("a").map(drop), PERM_NOTES_READ);
        denied(
            host.notes_query(&NoteQuery::default()).map(drop),
            PERM_NOTES_READ,
        );
        denied(
            host.notes_count_by_day("2026-11-01", "2026-11-30")
                .map(drop),
            PERM_NOTES_READ,
        );
        denied(host.storage_read("a").map(drop), PERM_STORAGE_READ);
        denied(host.storage_list("").map(drop), PERM_STORAGE_READ);
        denied(host.storage_write("a", "b"), PERM_STORAGE_WRITE);
        denied(host.storage_delete("a"), PERM_STORAGE_WRITE);
        denied(host.tool_available("t").map(drop), PERM_NATIVE_TOOLS);
        denied(
            host.tool_run("t", ToolRunOptions::default()).map(drop),
            PERM_NATIVE_TOOLS,
        );
        // Read alone does not unlock write, or the other way round.
        let reader = ctx(&[PERM_STORAGE_READ], Some(root.clone()));
        denied(reader.storage_write("a", "b"), PERM_STORAGE_WRITE);
        let writer = ctx(&[PERM_STORAGE_WRITE], Some(root.clone()));
        denied(writer.storage_read("a").map(drop), PERM_STORAGE_READ);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn notes_come_from_the_snapshot() {
        let host = HostContext::new(
            CallSetup {
                permissions: vec![PERM_NOTES_READ.into()],
                notes: vec![note("a", "Alpha"), note("b", "Beta")],
                ..CallSetup::default()
            },
            limits::WASM.resolve(None, None),
            limits::NATIVE_ALLOWANCE,
        );
        assert_eq!(host.notes_all().unwrap().len(), 2);
        assert_eq!(host.notes_get("b").unwrap().unwrap().title, "Beta");
        assert!(host.notes_get("zzz").unwrap().is_none());
    }

    #[test]
    fn note_queries_filter_by_folder_and_local_day() {
        // Noon UTC is the same calendar day in every time zone CI runs in.
        let dated = |id: &str, folder: Option<&str>, created: &str, modified: &str| NoteMeta {
            folder_id: folder.map(Into::into),
            created: format!("{created}T12:00:00Z"),
            modified: format!("{modified}T12:00:00Z"),
            ..note(id, id)
        };
        let host = HostContext::new(
            CallSetup {
                permissions: vec![PERM_NOTES_READ.into()],
                notes: vec![
                    dated("old", None, "2026-10-01", "2026-10-02"),
                    dated("edited", None, "2026-10-01", "2026-11-20"),
                    dated("daily", Some("journal"), "2026-11-19", "2026-11-19"),
                    dated("bad", None, "yesterday", "2026-11-19"),
                ],
                ..CallSetup::default()
            },
            limits::WASM.resolve(None, None),
            limits::NATIVE_ALLOWANCE,
        );
        let ids = |r: HostResult<Vec<DatedNote<'_>>>| {
            r.unwrap()
                .iter()
                .map(|d| d.note.id.clone())
                .collect::<Vec<_>>()
        };

        let november = Some(("2026-11-01", "2026-11-30"));

        // Either day inside the range counts, the newest edit first.
        assert_eq!(
            ids(host.notes_query(&NoteQuery {
                days: november,
                ..NoteQuery::default()
            })),
            ["edited", "daily", "bad"]
        );
        let all = host.notes_query(&NoteQuery::default()).unwrap();
        assert_eq!(all[0].created_day, "2026-10-01");
        assert_eq!(all[0].modified_day, "2026-11-20");
        assert_eq!(all[2].created_day, "");
        assert_eq!(all[3].note.id, "old");
        assert_eq!(
            ids(host.notes_query(&NoteQuery {
                limit: Some(2),
                ..NoteQuery::default()
            })),
            ["edited", "daily"]
        );

        let journal = FolderScope::Folder("journal".into());
        assert_eq!(
            ids(host.notes_query(&NoteQuery {
                folder: Some(&journal),
                ..NoteQuery::default()
            })),
            ["daily"]
        );
        assert_eq!(
            ids(host.notes_query(&NoteQuery {
                folder: Some(&FolderScope::Root),
                days: Some(("2026-10-02", "2026-10-02")),
                ..NoteQuery::default()
            })),
            ["old"]
        );
        let titled = ["daily".to_string(), "missing".to_string()];
        assert_eq!(
            ids(host.notes_query(&NoteQuery {
                titles: Some(&titled),
                ..NoteQuery::default()
            })),
            ["daily"]
        );
        assert!(matches!(
            host.notes_query(&NoteQuery {
                days: Some(("2026-11-01", "soon")),
                ..NoteQuery::default()
            }),
            Err(HostError::Invalid(_))
        ));

        // A note created and edited on one day counts once there.
        let counts = |first, last| host.notes_count_by_day(first, last).unwrap();
        assert_eq!(
            counts("2026-11-01", "2026-11-30"),
            [("2026-11-19".to_string(), 2), ("2026-11-20".to_string(), 1)]
        );
        assert_eq!(
            counts("2026-10-01", "2026-10-02"),
            [("2026-10-01".to_string(), 2), ("2026-10-02".to_string(), 1)]
        );
    }

    #[test]
    fn storage_round_trips_lists_and_deletes() {
        let root = scratch();
        let host = ctx(&[PERM_STORAGE_READ, PERM_STORAGE_WRITE], Some(root.clone()));
        assert_eq!(host.storage_read("state.json").unwrap(), None);
        host.storage_write("b.txt", "second").unwrap();
        host.storage_write("a.txt", "first").unwrap();
        host.storage_write("dir/nested.txt", "deep").unwrap();
        assert_eq!(
            host.storage_read("a.txt").unwrap().as_deref(),
            Some("first")
        );
        assert_eq!(
            host.storage_read("dir").unwrap(),
            None,
            "a directory is not a file"
        );

        let names: Vec<_> = host
            .storage_list("")
            .unwrap()
            .into_iter()
            .map(|e| (e.name, e.is_dir))
            .collect();
        assert_eq!(
            names,
            [
                ("a.txt".to_string(), false),
                ("b.txt".to_string(), false),
                ("dir".to_string(), true)
            ]
        );
        assert_eq!(host.storage_list("dir").unwrap()[0].size_bytes, 4);
        assert!(host.storage_list("missing").unwrap().is_empty());

        host.storage_delete("a.txt").unwrap();
        host.storage_delete("dir").unwrap();
        host.storage_delete("never-was").unwrap();
        assert_eq!(host.storage_read("a.txt").unwrap(), None);
        assert!(!root.join("dir").exists());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn storage_refuses_escapes_and_oversized_files() {
        let root = scratch();
        let host = ctx(&[PERM_STORAGE_READ, PERM_STORAGE_WRITE], Some(root.clone()));
        for path in ["../escape.txt", "/etc/passwd", "a/../../b.txt"] {
            let err = host.storage_write(path, "x").unwrap_err();
            assert!(
                err.to_string().contains("unsafe plugin storage path"),
                "{path}: {err}"
            );
        }
        assert!(!root.parent().unwrap().join("escape.txt").exists());

        let big = "x".repeat(MAX_STORAGE_FILE_BYTES + 1);
        assert!(host
            .storage_write("big.txt", &big)
            .unwrap_err()
            .to_string()
            .contains("exceeds"));
        std::fs::write(root.join("big.txt"), &big).unwrap();
        assert!(host
            .storage_read("big.txt")
            .unwrap_err()
            .to_string()
            .contains("is larger than"));
        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn storage_never_follows_a_symlink_out() {
        let root = scratch();
        let outside = scratch();
        let victim = outside.join("victim.txt");
        std::fs::write(&victim, "original").unwrap();
        std::os::unix::fs::symlink(&victim, root.join("escape.txt")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("out")).unwrap();
        let host = ctx(&[PERM_STORAGE_READ, PERM_STORAGE_WRITE], Some(root.clone()));

        assert!(host
            .storage_write("escape.txt", "pwned")
            .unwrap_err()
            .to_string()
            .contains("symlink"));
        assert!(host.storage_read("escape.txt").is_err());
        assert!(host.storage_write("out/new.txt", "x").is_err());
        assert!(host.storage_list("out").is_err());
        // Deleting the link removes the link, not what it points at.
        host.storage_delete("out").unwrap();
        host.storage_delete("escape.txt").unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "original");
        assert!(outside.exists());
        std::fs::remove_dir_all(root).ok();
        std::fs::remove_dir_all(outside).ok();
    }

    #[test]
    fn storage_without_a_data_dir_fails_loudly() {
        let host = ctx(&[PERM_STORAGE_READ, PERM_STORAGE_WRITE], None);
        let err = host.storage_write("x", "y").unwrap_err();
        assert!(matches!(err, HostError::Unavailable(_)));
        assert!(err.to_string().contains("no data directory"));
        assert!(host.storage_read("x").is_err());
        assert!(host.storage_list("").is_err());
        assert!(host.storage_delete("x").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn storage_delete_refuses_a_symlink_beneath_an_escaping_parent() {
        let root = scratch();
        let outside = scratch();
        let victim = outside.join("victim.txt");
        let link = outside.join("link.txt");
        std::fs::write(&victim, "original").unwrap();
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("out")).unwrap();
        let host = ctx(&[PERM_STORAGE_WRITE], Some(root.clone()));

        assert!(host.storage_delete("out/link.txt").is_err());
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "original");
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn helpers_need_no_permission() {
        let host = ctx(&[], None);
        assert_eq!(host.uuid().len(), 36);
        assert_eq!(host.random_bytes(16).unwrap().len(), 16);
        assert!(host.random_bytes(MAX_RANDOM_BYTES + 1).is_err());
        assert!(host.now_millis() > 1_700_000_000_000);
        assert!(host.now_rfc3339().contains('T'));
        assert_eq!(host.date_now("YYYY", 0, "en").unwrap().len(), 4);
        assert!(host.date_now("YYYY", i64::MAX, "en").is_err());
        let plus = host
            .date_add(
                &DateInput::Rfc3339("2026-07-25T00:00:00Z".into()),
                1,
                TimeUnit::Month,
            )
            .unwrap();
        assert_eq!(
            host.date_format(&DateInput::Rfc3339(plus), "YYYY-MM", "en")
                .unwrap(),
            "2026-08"
        );
        assert!(host
            .date_format(&DateInput::Rfc3339("nope".into()), "YYYY", "en")
            .is_err());
        assert!(host
            .date_add(&DateInput::Rfc3339("nope".into()), 1, TimeUnit::Day)
            .is_err());
        assert!(host
            .date_add(&DateInput::EpochSeconds(0), i64::MAX, TimeUnit::Year)
            .is_err());
        assert!(host
            .frontmatter(&serde_json::json!({ "a": 1 }))
            .unwrap()
            .contains("a: 1"));
    }

    #[test]
    fn logging_is_capped_per_call() {
        let host = ctx(&[], None);
        let long = "é".repeat(MAX_LOG_LINE_BYTES);
        for _ in 0..(MAX_LOG_LINES + 10) {
            host.log(LogLevel::Info, &long);
        }
        host.log(LogLevel::Debug, "after the cap");
        host.log(LogLevel::Warn, "after the cap");
        host.log(LogLevel::Error, "after the cap");
        assert_eq!(host.log_lines.get(), MAX_LOG_LINES + 1);
    }

    #[test]
    fn tools_report_declared_resolved_and_missing() {
        let mut tools = HashMap::new();
        tools.insert("typst".to_string(), Some(PathBuf::from("/usr/bin/typst")));
        tools.insert("ghost".to_string(), None);
        let host = HostContext::new(
            CallSetup {
                permissions: vec![PERM_NATIVE_TOOLS.into()],
                native_tools: tools,
                ..CallSetup::default()
            },
            limits::WASM.resolve(None, None),
            limits::NATIVE_ALLOWANCE,
        );
        assert!(host.tool_available("typst").unwrap());
        assert!(!host.tool_available("ghost").unwrap());
        assert!(!host.tool_available("undeclared").unwrap());
        assert!(matches!(
            host.tool_run("ghost", ToolRunOptions::default()),
            Err(HostError::Unavailable(_))
        ));
        assert!(matches!(
            host.tool_run("undeclared", ToolRunOptions::default()),
            Err(HostError::Invalid(_))
        ));
        // Declared and found, but there is nowhere to run it.
        assert!(matches!(
            host.tool_run("typst", ToolRunOptions::default()),
            Err(HostError::Unavailable(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_run_returns_text_or_base64() {
        let cat = PathBuf::from(if cfg!(target_os = "android") {
            "/system/bin/cat"
        } else {
            "/bin/cat"
        });
        if !cat.exists() {
            return;
        }
        let root = scratch();
        let host = HostContext::new(
            CallSetup {
                permissions: vec![PERM_NATIVE_TOOLS.into()],
                native_tools: HashMap::from([("cat".to_string(), Some(cat))]),
                data_root: Some(root.clone()),
                ..CallSetup::default()
            },
            limits::WASM.resolve(None, None),
            limits::NATIVE_ALLOWANCE,
        );
        let text = host
            .tool_run(
                "cat",
                ToolRunOptions {
                    stdin: Some("hello".into()),
                    ..ToolRunOptions::default()
                },
            )
            .unwrap();
        assert_eq!(text.stdout, "hello");
        assert_eq!(text.status_code, Some(0));
        assert!(text.stdout_base64.is_none());
        let binary = host
            .tool_run(
                "cat",
                ToolRunOptions {
                    stdin: Some("hi".into()),
                    output_base64: true,
                    ..ToolRunOptions::default()
                },
            )
            .unwrap();
        assert_eq!(binary.stdout, "");
        assert_eq!(binary.stdout_base64.as_deref(), Some("aGk="));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_cancelled_call_stops_at_its_next_check() {
        let host = ctx(&[], None);
        assert!(host.check().is_ok());
        host.cancel_token().cancel();
        assert!(matches!(host.check(), Err(HostError::Cancelled)));
    }

    #[test]
    fn an_expired_budget_stops_the_call() {
        let host = HostContext::new(
            CallSetup::default(),
            Limits {
                memory_bytes: 1,
                timeout: Duration::ZERO,
            },
            Duration::ZERO,
        );
        assert!(matches!(host.check(), Err(HostError::Budget)));
        assert_eq!(host.plugin_id(), "");
    }
}
