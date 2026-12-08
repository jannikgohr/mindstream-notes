//! The `mindstream:plugin` world as Rust, and the host side of every import.
//!
//! Each import is a direct call into [`HostContext`]. The one decision made
//! here is how a [`HostError`] reaches the guest: as a WIT `error` value it
//! can handle, or, for running out of time and cancellation, as a trap that
//! ends the call (see `convert_error`).

use crate::dates::{DateInput, TimeUnit};
use crate::error::HostError;
use crate::host::{
    FolderScope, HostContext, InkWriteError, LogLevel, NoteMeta, NoteQuery, QueuedJob,
    RecognizedWrite, ToolRunOptions,
};

use super::limiter::CallLimiter;

wasmtime::component::bindgen!({
    path: "../../plugin-sdk/wit",
    world: "mindstream:plugin/plugin",
    imports: { default: trappable },
    trappable_error_type: {
        "mindstream:plugin/types.error" => HostError,
    },
});

use mindstream::plugin::{
    batch, clock, ink, jobs, markdown, native_tools, note_data, notes, runtime, storage, types,
};

/// What a store holds for one call.
pub struct CallState {
    pub host: HostContext,
    pub limiter: CallLimiter,
}

impl types::Host for CallState {
    fn convert_error(&mut self, err: HostError) -> wasmtime::Result<types::Error> {
        Ok(match err {
            HostError::Denied(permission) => types::Error::Denied(permission.to_string()),
            HostError::Invalid(message) => types::Error::Invalid(message),
            HostError::Unavailable(message) => types::Error::Unavailable(message),
            HostError::Io(io) => types::Error::Failed(io.to_string()),
            // Not something a guest gets to catch.
            fatal @ (HostError::Budget | HostError::Cancelled) => {
                return Err(wasmtime::Error::new(fatal))
            }
        })
    }
}

/// A host refusal that has no WIT error slot (a function without `result`)
/// becomes a trap carrying the error.
fn trap(err: HostError) -> wasmtime::Error {
    wasmtime::Error::new(err)
}

impl runtime::Host for CallState {
    fn log(&mut self, level: runtime::LogLevel, message: String) -> wasmtime::Result<()> {
        let level = match level {
            runtime::LogLevel::Debug => LogLevel::Debug,
            runtime::LogLevel::Info => LogLevel::Info,
            runtime::LogLevel::Warn => LogLevel::Warn,
            runtime::LogLevel::Error => LogLevel::Error,
        };
        self.host.log(level, &message);
        Ok(())
    }

    fn uuid(&mut self) -> wasmtime::Result<String> {
        Ok(self.host.uuid())
    }

    fn random_bytes(&mut self, len: u32) -> wasmtime::Result<Vec<u8>> {
        self.host.random_bytes(len).map_err(trap)
    }

    fn has_permission(&mut self, permission: String) -> wasmtime::Result<bool> {
        Ok(self.host.granted(&permission))
    }
}

pub(super) fn time_unit(unit: clock::TimeUnit) -> TimeUnit {
    match unit {
        clock::TimeUnit::Second => TimeUnit::Second,
        clock::TimeUnit::Minute => TimeUnit::Minute,
        clock::TimeUnit::Hour => TimeUnit::Hour,
        clock::TimeUnit::Day => TimeUnit::Day,
        clock::TimeUnit::Week => TimeUnit::Week,
        clock::TimeUnit::Month => TimeUnit::Month,
        clock::TimeUnit::Year => TimeUnit::Year,
    }
}

impl clock::Host for CallState {
    fn now_millis(&mut self) -> wasmtime::Result<u64> {
        Ok(self.host.now_millis())
    }

    fn now(&mut self) -> wasmtime::Result<String> {
        Ok(self.host.now_rfc3339())
    }

    fn format(
        &mut self,
        timestamp: String,
        pattern: String,
        locale: Option<String>,
    ) -> Result<String, HostError> {
        self.host.date_format(
            &DateInput::Rfc3339(timestamp),
            &pattern,
            locale.as_deref().unwrap_or("en"),
        )
    }

    fn add(
        &mut self,
        timestamp: String,
        amount: i64,
        unit: clock::TimeUnit,
    ) -> Result<String, HostError> {
        self.host
            .date_add(&DateInput::Rfc3339(timestamp), amount, time_unit(unit))
    }
}

impl markdown::Host for CallState {
    fn frontmatter(&mut self, fields_json: String) -> Result<String, HostError> {
        let fields: serde_json::Value = serde_json::from_str(&fields_json)
            .map_err(|e| HostError::Invalid(format!("frontmatter: invalid JSON: {e}")))?;
        self.host.frontmatter(&fields)
    }
}

pub(super) fn note(meta: &NoteMeta) -> types::NoteMeta {
    types::NoteMeta {
        id: meta.id.clone(),
        title: meta.title.clone(),
        tags: meta.tags.clone(),
        kind: meta.kind.clone(),
        folder_id: meta.folder_id.clone(),
        folder_path: meta.folder_path.clone(),
        created: meta.created.clone(),
        modified: meta.modified.clone(),
    }
}

impl notes::Host for CallState {
    fn all(&mut self) -> Result<Vec<types::NoteMeta>, HostError> {
        Ok(self.host.notes_all()?.iter().map(note).collect())
    }

    fn get(&mut self, id: String) -> Result<Option<types::NoteMeta>, HostError> {
        Ok(self.host.notes_get(&id)?.map(note))
    }

    fn query(&mut self, filter: notes::NoteQuery) -> Result<Vec<notes::DatedNote>, HostError> {
        let folder = filter.folder.map(|scope| match scope {
            notes::FolderScope::Root => FolderScope::Root,
            notes::FolderScope::Folder(id) => FolderScope::Folder(id),
        });
        let days = filter
            .days
            .as_ref()
            .map(|r| (r.first.as_str(), r.last.as_str()));
        Ok(self
            .host
            .notes_query(&NoteQuery {
                folder: folder.as_ref(),
                days,
                titles: filter.titles.as_deref(),
                limit: filter.limit.map(|limit| limit as usize),
            })?
            .into_iter()
            .map(|d| notes::DatedNote {
                note: note(d.note),
                created_day: d.created_day,
                modified_day: d.modified_day,
            })
            .collect())
    }

    fn count_by_day(&mut self, days: notes::DayRange) -> Result<Vec<notes::DayCount>, HostError> {
        Ok(self
            .host
            .notes_count_by_day(&days.first, &days.last)?
            .into_iter()
            .map(|(day, notes)| notes::DayCount { day, notes })
            .collect())
    }
}

impl storage::Host for CallState {
    fn read(&mut self, path: String) -> Result<Option<String>, HostError> {
        self.host.storage_read(&path)
    }

    fn list(&mut self, path: String) -> Result<Vec<storage::Entry>, HostError> {
        Ok(self
            .host
            .storage_list(&path)?
            .into_iter()
            .map(|e| storage::Entry {
                name: e.name,
                is_dir: e.is_dir,
                size_bytes: e.size_bytes,
            })
            .collect())
    }

    fn write(&mut self, path: String, contents: String) -> Result<(), HostError> {
        self.host.storage_write(&path, &contents)
    }

    fn delete(&mut self, path: String) -> Result<(), HostError> {
        self.host.storage_delete(&path)
    }
}

impl native_tools::Host for CallState {
    fn available(&mut self, tool_id: String) -> Result<bool, HostError> {
        self.host.tool_available(&tool_id)
    }

    fn run(
        &mut self,
        tool_id: String,
        options: native_tools::RunOptions,
    ) -> Result<native_tools::RunOutput, HostError> {
        let output = self.host.tool_run(
            &tool_id,
            ToolRunOptions {
                args: options.args,
                stdin: options.stdin,
                timeout_ms: options.timeout_ms.map(u64::from),
                output_base64: options.output_base64,
            },
        )?;
        Ok(native_tools::RunOutput {
            status_code: output.status_code,
            stdout: output.stdout,
            stdout_base64: output.stdout_base64,
            stderr: output.stderr,
            timed_out: output.timed_out,
        })
    }
}

impl batch::Host for CallState {
    fn execute(
        &mut self,
        commands: Vec<batch::Command>,
    ) -> wasmtime::Result<Result<Vec<batch::Reply>, batch::Failure>> {
        super::batch::execute(&self.host, commands).map_err(trap)
    }
}

impl jobs::Host for CallState {
    fn queue(&mut self, job: jobs::Job) -> Result<(), HostError> {
        self.host.jobs_queue(QueuedJob {
            dedupe_key: job.dedupe_key,
            payload: job.payload,
            prepare: job.prepare,
            continuation: job.continuation,
            note_id: job.note,
            page_id: job.page,
        })
    }
}

impl ink::Host for CallState {
    fn pages(&mut self, note: String) -> Result<ink::NotePages, HostError> {
        let ink = self.host.ink_pages(&note)?;
        Ok(ink::NotePages {
            editable: ink.editable,
            pages: ink
                .pages
                .iter()
                .map(|page| ink::Page {
                    id: page.id.clone(),
                    signature: page.signature.clone(),
                    has_strokes: page.has_strokes,
                    recognized: page.recognized.as_ref().map(|r| ink::Recognized {
                        text: r.text.clone(),
                        signature: r.signature.clone(),
                        plugin: r.plugin.clone(),
                    }),
                })
                .collect(),
        })
    }

    fn render_page(
        &mut self,
        note: String,
        page: String,
    ) -> Result<Option<ink::Rendered>, HostError> {
        Ok(self
            .host
            .ink_render_page(&note, &page)?
            .map(|(png, signature)| ink::Rendered { png, signature }))
    }

    fn set_recognized_text(
        &mut self,
        note: String,
        page: String,
        signature: String,
        text: String,
    ) -> wasmtime::Result<Result<(), ink::WriteError>> {
        Ok(self
            .host
            .ink_set_recognized_text(RecognizedWrite {
                note_id: note,
                page_id: page,
                signature,
                text,
            })
            .map_err(|e| match e {
                InkWriteError::Stale => ink::WriteError::Stale,
                InkWriteError::NotActiveRecognizer => ink::WriteError::NotActiveRecognizer,
                InkWriteError::ReadOnly => ink::WriteError::ReadOnly,
                InkWriteError::Denied(p) => ink::WriteError::Denied(p.to_string()),
                InkWriteError::Invalid(m) => ink::WriteError::Invalid(m),
            }))
    }

    fn is_active_recognizer(&mut self) -> wasmtime::Result<bool> {
        Ok(self.host.ink_is_active_recognizer())
    }
}

impl note_data::Host for CallState {
    fn get(&mut self, note: String, key: String) -> Result<Option<String>, HostError> {
        self.host.note_data_get(&note, &key)
    }

    fn keys(&mut self, note: String) -> Result<Vec<String>, HostError> {
        self.host.note_data_keys(&note)
    }

    fn set(&mut self, note: String, key: String, value: String) -> Result<(), HostError> {
        self.host.note_data_set(&note, &key, Some(&value))
    }

    fn delete(&mut self, note: String, key: String) -> Result<(), HostError> {
        self.host.note_data_set(&note, &key, None)
    }

    fn find(
        &mut self,
        key: String,
        first: String,
        last: String,
    ) -> Result<Vec<note_data::Found>, HostError> {
        Ok(self
            .host
            .note_data_find(&key, &first, &last)?
            .into_iter()
            .map(|(note, value)| note_data::Found { note, value })
            .collect())
    }
}
