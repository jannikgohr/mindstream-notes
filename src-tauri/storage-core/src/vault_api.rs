//! Typed operations used by the browser worker. All writes use the same
//! repositories as native commands, including CRDT and attachment bookkeeping.
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{AppError, AppResult};
use crate::{
    assets, collections, content_stats, demo_notes, favourites, handwriting, history, note_events,
    note_links, notes, plugin_data, plugin_jobs, search, signatures, tree_batch, tree_change,
};

#[derive(Deserialize)]
#[serde(
    tag = "command",
    content = "args",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum VaultRequest {
    LoadTree {},
    ListNotes {
        #[serde(default)]
        include_trashed: bool,
    },
    LoadNote {
        id: String,
    },
    CreateNote {
        input: notes::CreateNote,
        /// The note this one is made from, see `notes::create_from`.
        #[serde(default)]
        source_note_id: Option<String>,
    },
    SaveNote {
        input: notes::UpdateNote,
    },
    /// The body of an unsaved Markdown document, for the browser's recovery.
    RenderMarkdownState {
        state: Vec<u8>,
    },
    ConvertNote {
        id: String,
        folio: bool,
    },
    TrashNote {
        id: String,
    },
    RestoreNote {
        id: String,
    },
    PurgeNote {
        id: String,
    },
    SetNoteFavourite {
        id: String,
        favourite: bool,
    },
    ListCollections {},
    CreateCollection {
        input: collections::CreateCollection,
    },
    UpdateCollection {
        input: collections::UpdateCollection,
    },
    DeleteCollection {
        id: String,
    },
    SearchNotes {
        query: String,
        #[serde(default)]
        filters: search::SearchFilters,
    },
    ListNoteLinks {
        #[serde(default)]
        around: Option<note_links::Around>,
    },
    DeletedNotesAmong {
        ids: Vec<String>,
    },
    NoteContentStats {
        note_id: String,
    },
    MoveMany {
        items: Vec<tree_batch::TreeItemRef>,
        target_collection_id: Option<String>,
    },
    TrashMany {
        items: Vec<tree_batch::TreeItemRef>,
    },
    RestoreMany {
        items: Vec<tree_batch::TreeItemRef>,
    },
    PurgeMany {
        items: Vec<tree_batch::TreeItemRef>,
    },
    UploadDrawingAsset {
        input: assets::UploadAsset,
    },
    FetchDrawingAsset {
        note_id: String,
        id: String,
    },
    BringInsertedAssets {
        note_id: String,
        source_note_id: String,
        text: String,
    },
    ImportPdfNote {
        input: assets::ImportPdfNote,
    },
    ImportInkPdfNote {
        input: assets::ImportInkPdfNote,
    },
    SweepUnreferencedMarkdownAssets {},
    CaptureNoteVersion {
        note_id: String,
        note_kind: notes::NoteKind,
        action: history::VersionAction,
        #[serde(default)]
        origin: history::VersionOrigin,
        ref_version_id: Option<String>,
        markdown: String,
    },
    CaptureCurrentNoteVersion {
        note_id: String,
        action: history::VersionAction,
        #[serde(default)]
        origin: history::VersionOrigin,
        ref_version_id: Option<String>,
    },
    ListNoteVersions {
        note_id: String,
    },
    LoadNoteVersion {
        version_id: String,
    },
    PruneNoteVersions {
        retention_days: Option<u32>,
    },
    ListSignatures {},
    SaveSignature {
        input: signatures::SaveSignature,
    },
    DeleteSignature {
        id: String,
    },
    InsertDemoNotes {
        notes: Vec<demo_notes::DemoNote>,
    },
    TrashCounts {
        #[serde(default)]
        older_than_days: Option<u32>,
    },
    EmptyTrash {},
    SweepTrashRetention {
        days: u32,
        #[serde(default)]
        signed_in: bool,
    },
    SettleTrashRetention {
        days: Option<u32>,
        signed_in: bool,
    },
    ChooseTrashRetention {
        days: u32,
        shown: Option<u32>,
    },
    PdfNotesMissingText {},
    PdfNoteNeedsText {
        note_id: String,
    },
    SetPdfText {
        note_id: String,
        text: String,
        expected_signature: Option<String>,
    },
    PdfPageText {
        note_id: String,
        asset_id: String,
        page_index: u32,
        text: Option<String>,
    },
    DrawingSaveInkState {
        note_id: String,
        yrs_state: Vec<u8>,
    },
    PluginEventsPending {
        plugin_id: String,
        export: String,
        settings: Value,
        note_kinds: Option<Vec<String>>,
        settle_ms: u32,
        limit: u32,
    },
    PluginEventsCommit {
        plugin_id: String,
        export: String,
        generation: String,
        revision: i64,
    },
    PluginEventsForget {
        plugin_id: String,
    },
    PluginJobsQueue {
        plugin_id: String,
        jobs: Vec<plugin_jobs::NewJob>,
    },
    PluginJobsReady {},
    PluginJobsClaim {
        plugin_id: String,
    },
    PluginJobsIsRunning {
        id: i64,
    },
    PluginJobsFinish {
        id: i64,
    },
    PluginJobsFail {
        id: i64,
        error: String,
    },
    PluginJobsRetryLater {
        id: i64,
    },
    PluginJobsRecover {},
    PluginJobsRelease {
        id: i64,
    },
    PluginJobsCheckRequest {
        output: Value,
        destination: Option<String>,
    },
    PluginJobsCounts {
        plugin_id: String,
    },
    PluginJobsFailures {
        plugin_id: String,
    },
    PluginJobsRetry {
        plugin_id: String,
        id: i64,
    },
    PluginJobsDismiss {
        plugin_id: String,
        id: i64,
    },
    PluginJobsCancelAll {
        plugin_id: String,
    },
    PluginJobsForget {
        plugin_id: String,
    },
    InkSubject {
        plugin_id: String,
        note_id: String,
        render: Option<String>,
    },
    InkSetRecognizedText {
        plugin_id: String,
        note_id: String,
        page_id: String,
        signature: String,
        text: String,
    },
    InkRecognizedText {
        note_id: String,
    },
    InkRemoveRecognizedText {
        apply: bool,
    },
    InkActiveRecognizer {},
    InkSetActiveRecognizer {
        plugin_id: Option<String>,
    },
    InkRecognizerEnabled {
        plugin_id: String,
    },
    InkRecognizerDisabled {
        plugin_id: String,
        others: Vec<String>,
    },
    NoteDataSubject {
        plugin_id: String,
        note_id: String,
    },
    NoteDataWrite {
        plugin_id: String,
        note_id: String,
        /// `[key, value]`, where a null value deletes the key.
        writes: Vec<(String, Option<String>)>,
    },
    NoteDataCarried {
        note_id: String,
    },
    NoteDataIndex {
        plugin_id: String,
    },
    NoteDataLookup {
        plugin_id: String,
        key: String,
        json: String,
    },
    NoteDataRemove {
        note_id: String,
        plugin_id: String,
    },
}

fn result<T: Serialize>(value: T) -> AppResult<String> {
    serde_json::to_string(&value)
        .map_err(|e| AppError::InvalidArg(format!("Cannot encode response: {e}")))
}

pub fn dispatch(conn: &mut Connection, request: VaultRequest) -> AppResult<Value> {
    let text = dispatch_json(conn, request)?;
    serde_json::from_str(&text)
        .map_err(|e| AppError::InvalidArg(format!("Cannot decode response: {e}")))
}

/// Reads collections and all note summaries in one transaction and serializes
/// them directly to a JSON object `{ "collections": [...], "notes": [...] }`.
pub fn load_tree_json(conn: &mut Connection) -> AppResult<String> {
    let tx = conn.transaction()?;
    let collections = collections::list(&tx)?;
    let mut out = Vec::with_capacity(4096);
    out.extend_from_slice(br#"{"collections":"#);
    serde_json::to_writer(&mut out, &collections)
        .map_err(|e| AppError::InvalidArg(format!("Cannot encode response: {e}")))?;
    out.extend_from_slice(br#","notes":"#);
    notes::write_all_summaries_compact_json(&tx, &mut out)?;
    out.push(b'}');
    tx.commit()?;
    String::from_utf8(out).map_err(|e| AppError::InvalidArg(format!("Cannot encode response: {e}")))
}

/// The requests that store a file, with its bytes in `file` instead of the
/// JSON. The answer leaves them out too.
pub fn dispatch_with_file(
    conn: &mut Connection,
    request: VaultRequest,
    file: Vec<u8>,
) -> AppResult<String> {
    match request {
        VaultRequest::UploadDrawingAsset { input } => {
            let note = input.owning_note_id;
            let stored = assets::store_deduped(conn, &note, &input.mime_type, &file)?;
            result(assets::load_summary_for_note(conn, &note, &stored.id)?)
        }
        VaultRequest::ImportPdfNote { mut input } => {
            input.bytes = file;
            result(assets::import_pdf_note_inner(conn, input)?)
        }
        _ => Err(AppError::InvalidArg(
            "This operation does not take a file".into(),
        )),
    }
}

/// Dispatch a vault command and serialize its response directly to JSON text
/// without allocating an intermediate `serde_json::Value` tree.
pub fn dispatch_json(conn: &mut Connection, request: VaultRequest) -> AppResult<String> {
    use VaultRequest::*;
    match request {
        LoadTree {} => load_tree_json(conn),
        ListNotes { include_trashed } => result(notes::list(conn, include_trashed)?),
        LoadNote { id } => result(notes::load(conn, &id)?),
        CreateNote {
            input,
            source_note_id,
        } => result(match source_note_id {
            Some(source) => notes::create_from(conn, input, &source)?,
            None => notes::create(conn, input)?,
        }),
        SaveNote { input } => result(notes::save(conn, input)?),
        RenderMarkdownState { state } => result(crate::yrs_doc::markdown_body(&state)),
        ConvertNote { id, folio } => result(notes::convert(conn, &id, folio)?),
        TrashNote { id } => result(notes::trash(conn, &id)?),
        RestoreNote { id } => result(notes::restore(conn, &id)?),
        PurgeNote { id } => result(notes::purge(conn, &id)?),
        SetNoteFavourite { id, favourite } => result(favourites::set(conn, &id, favourite)?),
        ListCollections {} => result(collections::list(conn)?),
        CreateCollection { input } => result(collections::create(conn, input)?),
        UpdateCollection { input } => {
            // One transaction, so a refused move also rolls back the rename in the same call.
            let tx = conn.transaction()?;
            let folder = collections::update(&tx, input)?;
            tx.commit()?;
            result(folder)
        }
        DeleteCollection { id } => result(collections::delete(conn, &id)?),
        SearchNotes { query, filters } => result(search::search(conn, &query, &filters)?),
        ListNoteLinks { around } => result(note_links::read(conn, around)?),
        DeletedNotesAmong { ids } => result(crate::deleted_notes::among(conn, &ids)?),
        NoteContentStats { note_id } => {
            result(content_stats::note_content_stats_inner(conn, &note_id)?)
        }
        MoveMany {
            items,
            target_collection_id,
        } => result(tree_change::move_many(conn, items, target_collection_id)?),
        TrashMany { items } => result(tree_change::trash_many(conn, items)?),
        RestoreMany { items } => result(tree_change::restore_many(conn, items)?),
        PurgeMany { items } => result(tree_change::purge_many(conn, items)?),
        UploadDrawingAsset { input } => result(assets::upload(conn, input)?),
        FetchDrawingAsset { note_id, id } => result(assets::load_for_note(conn, &note_id, &id)?),
        BringInsertedAssets {
            note_id,
            source_note_id,
            text,
        } => result(crate::sharing::bring_inserted_assets(
            conn,
            &note_id,
            &source_note_id,
            &text,
        )?),
        ImportPdfNote { input } => result(assets::import_pdf_note_inner(conn, input)?),
        ImportInkPdfNote { input } => result(assets::import_ink_pdf_note_inner(conn, input)?),
        SweepUnreferencedMarkdownAssets {} => {
            result(assets::sweep_unreferenced_markdown_assets_inner(conn)?)
        }
        CaptureNoteVersion {
            note_id,
            note_kind,
            action,
            origin,
            ref_version_id,
            markdown,
        } => result(history::capture_from(
            conn,
            &note_id,
            note_kind,
            action,
            origin,
            ref_version_id.as_deref(),
            &markdown,
        )?),
        CaptureCurrentNoteVersion {
            note_id,
            action,
            origin,
            ref_version_id,
        } => {
            let (kind, snapshot) = history::current_note_snapshot(conn, &note_id)?;
            result(history::capture_from(
                conn,
                &note_id,
                kind,
                action,
                origin,
                ref_version_id.as_deref(),
                &snapshot,
            )?)
        }
        ListNoteVersions { note_id } => result(history::list(conn, &note_id)?),
        LoadNoteVersion { version_id } => result(history::load(conn, &version_id)?),
        PruneNoteVersions { retention_days } => result(history::prune(conn, retention_days)?),
        ListSignatures {} => result(signatures::list(conn)?),
        SaveSignature { input } => result(signatures::upsert(conn, input)?),
        DeleteSignature { id } => result(signatures::delete(conn, &id)?),
        InsertDemoNotes { notes } => {
            let tx = conn.transaction()?;
            let ids = demo_notes::insert(&tx, notes)?;
            tx.commit()?;
            result(ids)
        }
        TrashCounts { older_than_days } => result(match older_than_days {
            Some(days) => crate::trash::expired_counts(conn, days)?,
            None => crate::trash::counts(conn)?,
        }),
        EmptyTrash {} => result(crate::trash::empty(conn)?),
        SweepTrashRetention { days, signed_in } => {
            result(crate::trash::sweep(conn, days, signed_in)?.unwrap_or(0))
        }
        SettleTrashRetention { days, signed_in } => {
            result(crate::trash_retention::settle(conn, days, signed_in)?)
        }
        ChooseTrashRetention { days, shown } => {
            result(crate::trash_retention::choose(conn, days, shown)?)
        }
        PdfNotesMissingText {} => result(crate::pdf_text::notes_missing_text(conn)?),
        PluginEventsPending {
            plugin_id,
            export,
            settings,
            note_kinds,
            settle_ms,
            limit,
        } => result(note_events::pending(
            conn,
            &plugin_id,
            &export,
            &settings,
            note_kinds.as_deref(),
            settle_ms,
            limit,
        )?),
        PluginEventsCommit {
            plugin_id,
            export,
            generation,
            revision,
        } => result(note_events::commit(
            conn,
            &plugin_id,
            &export,
            &generation,
            revision,
        )?),
        PluginEventsForget { plugin_id } => result(note_events::forget(conn, &plugin_id)?),
        PluginJobsQueue { plugin_id, jobs } => result(plugin_jobs::queue(
            conn,
            &plugin_id,
            &jobs,
            crate::time::now_ms(),
        )?),
        PluginJobsReady {} => result(plugin_jobs::ready_plugins(conn, crate::time::now_ms())?),
        PluginJobsClaim { plugin_id } => {
            result(plugin_jobs::claim(conn, &plugin_id, crate::time::now_ms())?)
        }
        PluginJobsIsRunning { id } => result(plugin_jobs::is_running(conn, id)?),
        PluginJobsFinish { id } => result(plugin_jobs::finish(conn, id)?),
        PluginJobsFail { id, error } => {
            result(plugin_jobs::fail(conn, id, &error, crate::time::now_ms())?)
        }
        PluginJobsRetryLater { id } => {
            result(plugin_jobs::retry_later(conn, id, crate::time::now_ms())?)
        }
        PluginJobsRecover {} => result(plugin_jobs::recover(conn)?),
        PluginJobsRelease { id } => result(plugin_jobs::release(conn, id)?),
        PluginJobsCheckRequest {
            output,
            destination,
        } => result(
            match plugin_jobs::request::check(&output, destination.as_deref()) {
                Ok(plugin_jobs::request::Prepared::Done) => json!({ "done": true }),
                Ok(plugin_jobs::request::Prepared::Send { request, context }) => {
                    json!({ "request": request, "context": context })
                }
                Err(error) => json!({ "error": error }),
            },
        ),
        PluginJobsCounts { plugin_id } => result(plugin_jobs::counts(conn, &plugin_id)?),
        PluginJobsFailures { plugin_id } => result(plugin_jobs::failures(conn, &plugin_id)?),
        PluginJobsRetry { plugin_id, id } => result(plugin_jobs::retry(
            conn,
            &plugin_id,
            id,
            crate::time::now_ms(),
        )?),
        PluginJobsDismiss { plugin_id, id } => result(plugin_jobs::dismiss(conn, &plugin_id, id)?),
        PluginJobsCancelAll { plugin_id } => result(plugin_jobs::cancel_all(conn, &plugin_id)?),
        PluginJobsForget { plugin_id } => result(plugin_jobs::forget(conn, &plugin_id)?),
        InkSubject {
            plugin_id,
            note_id,
            render,
        } => result(handwriting::subject(
            conn,
            &plugin_id,
            &note_id,
            render.as_deref(),
        )?),
        InkSetRecognizedText {
            plugin_id,
            note_id,
            page_id,
            signature,
            text,
        } => result(handwriting::set_recognized_text(
            conn, &plugin_id, &note_id, &page_id, &signature, &text,
        )?),
        InkRecognizedText { note_id } => result(handwriting::sheet(conn, &note_id)?),
        InkRemoveRecognizedText { apply } => result(handwriting::remove_all(conn, apply)?),
        InkActiveRecognizer {} => result(handwriting::active_recognizer(conn)?),
        InkSetActiveRecognizer { plugin_id } => result(handwriting::set_active_recognizer(
            conn,
            plugin_id.as_deref(),
        )?),
        InkRecognizerEnabled { plugin_id } => {
            result(handwriting::recognizer_enabled(conn, &plugin_id)?)
        }
        InkRecognizerDisabled { plugin_id, others } => {
            result(handwriting::recognizer_disabled(conn, &plugin_id, &others)?)
        }
        NoteDataSubject { plugin_id, note_id } => {
            result(plugin_data::subject(conn, &plugin_id, &note_id)?)
        }
        NoteDataWrite {
            plugin_id,
            note_id,
            writes,
        } => result(plugin_data::write(conn, &plugin_id, &note_id, &writes)?),
        NoteDataCarried { note_id } => result(plugin_data::carried(conn, &note_id)?),
        NoteDataIndex { plugin_id } => result(plugin_data::index(conn, &plugin_id)?),
        NoteDataLookup {
            plugin_id,
            key,
            json,
        } => result(plugin_data::lookup(conn, &plugin_id, &key, &json)?),
        NoteDataRemove { note_id, plugin_id } => {
            result(plugin_data::remove(conn, &note_id, &plugin_id)?)
        }
        PdfNoteNeedsText { note_id } => result(crate::pdf_text::note_needs_text(conn, &note_id)?),
        SetPdfText {
            note_id,
            text,
            expected_signature,
        } => {
            if let Some(signature) = expected_signature {
                crate::pdf_text::store_ink_text(conn, &note_id, &text, &signature)?;
            } else {
                crate::pdf_text::store_text(conn, &note_id, &text)?;
            }
            result(())
        }
        PdfPageText {
            note_id,
            asset_id,
            page_index,
            text,
        } => result(crate::pdf_text::page_text(
            conn,
            &note_id,
            &asset_id,
            page_index,
            text.as_deref(),
        )?),
        DrawingSaveInkState { note_id, yrs_state } => {
            // Same write path as the native `drawing_save_ink_state` command, which maps a
            // missing note to NotFound.
            if notes::save_yrs_state(conn, &note_id, &yrs_state)? {
                result(())
            } else {
                Err(AppError::NotFound(format!("note {note_id}")))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(conn: &mut Connection, command: &str, args: Value) -> AppResult<Value> {
        dispatch(
            conn,
            serde_json::from_value(json!({"command": command, "args": args})).unwrap(),
        )
    }

    #[test]
    fn protocol_updates_share_transactions_and_preserve_metadata() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let note = call(
            &mut conn,
            "create_note",
            json!({"input":{"title":"Original"}}),
        )
        .unwrap();
        let id = note["id"].as_str().unwrap();
        call(
            &mut conn,
            "save_note",
            json!({"input":{"id":id,"body":"committed document","tags":["durable"]}}),
        )
        .unwrap();
        assert!(call(&mut conn, "save_note", json!({"input":{"id":id,"title":"Must roll back","body":"Must roll back","parent_collection_id":"missing"}})).is_err());
        let loaded = call(&mut conn, "load_note", json!({"id":id})).unwrap();
        assert_eq!(loaded["title"], "Original");
        assert_eq!(loaded["body"], "committed document");
        assert_eq!(loaded["tags"], json!(["durable"]));
        assert_eq!(
            call(&mut conn, "search_notes", json!({"query":"committed"}))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    /// An editor that does not take the merged state in overwrites what a sync
    /// brought with its next save, so that answer has to hold it.
    #[test]
    fn a_save_answers_with_the_state_only_when_it_is_not_the_one_sent() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let note = call(&mut conn, "create_note", json!({"input":{"title":"T"}})).unwrap();
        let id = note["id"].as_str().unwrap().to_string();
        let mut save = |mut input: Value| {
            input["id"] = json!(id);
            call(&mut conn, "save_note", json!({ "input": input })).unwrap()
        };
        let base = crate::yrs_doc::editor_state_for_tests("Draft");
        let append = crate::yrs_doc::append_editor_block_for_tests;
        let theirs = append(&base, 7, "Their line", None);
        let mine = append(&base, 9, "My line", None);

        let opened = save(json!({"body":"Draft\n","yrs_state":base}));
        assert!(opened.get("yrs_state").is_none(), "{opened}");
        let revision = &opened["revision"];
        let pulled = save(json!({"body":"Draft\n\nTheir line\n","yrs_state":theirs}));
        assert!(pulled.get("yrs_state").is_none(), "{pulled}");

        let merged =
            save(json!({"body":"Draft\n\nMy line\n","yrs_state":mine,"base_revision":revision}));
        let state: Vec<u8> = serde_json::from_value(merged["yrs_state"].clone()).unwrap();
        for other in [&theirs, &mine] {
            assert!(crate::yrs_doc::contains_state(&state, other));
        }

        let renamed = save(json!({"title":"Renamed"}));
        assert_eq!(renamed["yrs_state"], merged["yrs_state"]);
    }

    /// A note made from a template in another space shows the template's
    /// images, and so does the template.
    #[test]
    fn a_note_made_from_one_in_another_space_brings_the_images_it_shows() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        crate::spaces::share_for_tests(&conn, "F", Some("read_write"), None, false).unwrap();
        conn.execute(
            "INSERT INTO collections (id, name, created, modified, space_id, anchor)
             VALUES ('F', 'F', 1, 1, 'F', 1)",
            [],
        )
        .unwrap();
        let template = call(&mut conn, "create_note", json!({"input":{}})).unwrap()["id"].clone();
        let mut image = |bytes: &[u8]| {
            let input = json!({"owning_note_id":template,"mime_type":"image/png","bytes":bytes});
            let asset = call(&mut conn, "upload_drawing_asset", json!({"input":input})).unwrap();
            asset["id"].as_str().unwrap().to_string()
        };
        let (shown, unused) = (image(&[1, 2, 3]), image(&[4]));
        let input = json!({
            "parent_collection_id":"F",
            "body":format!("![pic](asset:mindstream/{shown})")
        });
        let args = json!({"input":input,"sourceNoteId":template});
        let copy = call(&mut conn, "create_note", args).unwrap()["id"].clone();
        let mut fetch = |note: &Value, id: &str| {
            let args = json!({"noteId":note,"id":id});
            call(&mut conn, "fetch_drawing_asset", args)
        };
        for note in [&template, &copy] {
            assert_eq!(fetch(note, &shown).unwrap()["bytes"], json!([1, 2, 3]));
        }
        assert!(fetch(&copy, &unused).is_err());
    }

    #[test]
    fn a_file_sent_beside_its_request_is_stored_and_not_sent_back() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let mut send = |command: &str, input: Value, file: &[u8]| -> AppResult<Value> {
            let request = json!({"command":command,"args":{"input":input}});
            let answer = dispatch_with_file(
                &mut conn,
                serde_json::from_value(request).unwrap(),
                file.to_vec(),
            )?;
            Ok(serde_json::from_str(&answer).unwrap())
        };
        let pdf = [37, 80, 68, 70, 0, 255];
        let note = send("import_pdf_note", json!({"title":"Paper"}), &pdf).unwrap()["id"].clone();
        let image = json!({"owning_note_id":note,"mime_type":"image/png"});
        let uploaded = send("upload_drawing_asset", image, &[0, 255]).unwrap();
        assert_eq!(uploaded["size"], 2);
        assert!(uploaded.get("bytes").is_none());
        assert!(send("create_note", json!({}), &[1]).is_err());

        let body = call(&mut conn, "load_note", json!({"id":note})).unwrap()["body"].clone();
        let body: Value = serde_json::from_str(body.as_str().unwrap()).unwrap();
        for (id, bytes) in [
            (&body["pdfAssetId"], &pdf[..]),
            (&uploaded["id"], &[0, 255]),
        ] {
            let args = json!({"noteId":note,"id":id});
            let stored = call(&mut conn, "fetch_drawing_asset", args).unwrap();
            assert_eq!(stored["bytes"], json!(bytes));
        }
    }

    #[test]
    fn a_pdf_that_does_not_fit_leaves_no_note_behind() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let pages: i64 = conn
            .pragma_query_value(None, "page_count", |r| r.get(0))
            .unwrap();
        conn.pragma_update(None, "max_page_count", pages + 20)
            .unwrap();
        let args = json!({"input":{"title":"Large","bytes":vec![1; 1 << 20]}});
        assert!(call(&mut conn, "import_pdf_note", args).is_err());
        let notes = call(&mut conn, "list_notes", json!({})).unwrap();
        assert_eq!(notes, json!([]));
    }

    #[test]
    fn a_retention_sweep_purges_only_what_has_been_in_the_trash_that_long() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let mut trashed = |days: i64| {
            let note = call(&mut conn, "create_note", json!({"input":{}})).unwrap()["id"].clone();
            call(&mut conn, "trash_note", json!({"id":note})).unwrap();
            conn.execute(
                "UPDATE notes SET trashed_at = trashed_at - ?1 WHERE id = ?2",
                rusqlite::params![days * 86_400_000, note.as_str()],
            )
            .unwrap();
            note
        };
        let (old, recent) = (trashed(31), trashed(29));
        let counted = call(&mut conn, "trash_counts", json!({"olderThanDays":30}));
        assert_eq!(counted.unwrap(), json!({"notes":1,"folders":0}));
        let mut sweep = |days: u32| {
            let args = json!({"days":days});
            let purged = call(&mut conn, "sweep_trash_retention", args).unwrap();
            let left = call(&mut conn, "list_notes", json!({"includeTrashed":true})).unwrap();
            let ids = left.as_array().unwrap().iter().map(|n| n["id"].clone());
            (purged, ids.collect::<Vec<_>>())
        };
        let (purged, left) = sweep(0);
        assert_eq!(purged, 0);
        assert!(left.contains(&old) && left.contains(&recent));
        assert_eq!(sweep(30), (json!(1), vec![recent]));
    }

    #[test]
    fn note_links_come_from_markdown_notes_outside_the_trash() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let mut create = |title: &str| {
            let note = call(&mut conn, "create_note", json!({"input":{"title":title}})).unwrap();
            note["id"].as_str().unwrap().to_string()
        };
        let (a, b, gone) = (create("A"), create("B"), create("Gone"));
        for (id, body) in [
            (&a, format!("[B](mindstream://note/{b})")),
            (&gone, format!("[A](mindstream://note/{a})")),
        ] {
            call(
                &mut conn,
                "save_note",
                json!({"input":{"id":id,"body":body}}),
            )
            .unwrap();
        }
        call(&mut conn, "trash_note", json!({"id":gone})).unwrap();
        let links = call(&mut conn, "list_note_links", json!({})).unwrap();
        let mut links: Vec<(String, Vec<String>)> = links
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                (
                    l["id"].as_str().unwrap().into(),
                    serde_json::from_value(l["targets"].clone()).unwrap(),
                )
            })
            .collect();
        links.sort();
        let mut expected = vec![(a.clone(), vec![b.clone()]), (b.clone(), vec![])];
        expected.sort();
        assert_eq!(links, expected);

        let near = call(
            &mut conn,
            "list_note_links",
            json!({"around":{"of":[],"linkingTo":[b]}}),
        )
        .unwrap();
        assert_eq!(near.as_array().unwrap().len(), 1);
        assert_eq!(near[0]["id"], a.as_str());
    }

    #[test]
    fn load_tree_includes_trashed_notes_like_native_tree() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let note = call(&mut conn, "create_note", json!({"input":{"title":"Gone"}})).unwrap();
        let id = note["id"].as_str().unwrap().to_string();
        call(&mut conn, "trash_note", json!({"id":id})).unwrap();
        let tree = call(&mut conn, "load_tree", json!({})).unwrap();
        assert!(tree["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["id"] == id.as_str() && n["trashed"] == true));
    }

    #[test]
    fn load_tree_gives_each_row_its_own_space() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let folder = call(
            &mut conn,
            "create_collection",
            json!({"input":{"name":"Mine"}}),
        )
        .unwrap();
        let folder_id = folder["id"].as_str().unwrap().to_string();
        let note = call(
            &mut conn,
            "create_note",
            json!({"input":{"title":"Seen","parent_collection_id":folder_id}}),
        )
        .unwrap();
        let note_id = note["id"].as_str().unwrap().to_string();
        crate::spaces::share_for_tests(&conn, "shared", Some("read_only"), Some("o"), false)
            .unwrap();
        conn.execute(
            "UPDATE notes SET space_id = 'shared' WHERE id = ?1",
            rusqlite::params![note_id],
        )
        .unwrap();

        let tree = call(&mut conn, "load_tree", json!({})).unwrap();
        let space = |rows: &str, id: &str| {
            tree[rows]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == id)
                .unwrap()["space_id"]
                .clone()
        };
        assert_eq!(space("collections", &folder_id), "vault");
        assert_eq!(space("notes", &note_id), "shared");
        assert!(crate::sharing::ensure_note_writable(&conn, &note_id).is_err());
    }

    #[test]
    fn update_collection_rolls_back_rename_when_move_is_refused() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let parent = call(
            &mut conn,
            "create_collection",
            json!({"input":{"name":"Parent"}}),
        )
        .unwrap();
        let parent_id = parent["id"].as_str().unwrap().to_string();
        let child = call(
            &mut conn,
            "create_collection",
            json!({"input":{"name":"Child","parent_collection_id":parent_id}}),
        )
        .unwrap();
        let child_id = child["id"].as_str().unwrap().to_string();
        // Moving Parent under its own child is a cycle, so the update must fail
        // without keeping the rename that ran first.
        assert!(call(
            &mut conn,
            "update_collection",
            json!({"input":{"id":parent_id,"name":"Renamed","parent_collection_id":child_id}}),
        )
        .is_err());
        let folders = call(&mut conn, "list_collections", json!({})).unwrap();
        let parent_after = folders
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == parent_id.as_str())
            .unwrap();
        assert_eq!(parent_after["name"], "Parent");
        assert!(parent_after["parent_collection_id"].is_null());
    }

    #[test]
    fn drawing_save_ink_state_persists_bytes_and_reports_missing_notes() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let note = call(&mut conn, "create_note", json!({"input":{"title":"Ink"}})).unwrap();
        let id = note["id"].as_str().unwrap().to_string();
        let state = crate::yrs_doc::editor_state_for_tests("ink");
        call(
            &mut conn,
            "drawing_save_ink_state",
            json!({"noteId":id,"yrsState":state}),
        )
        .unwrap();
        assert_eq!(notes::load_yrs_state(&conn, &id).unwrap(), state);
        let missing = call(
            &mut conn,
            "drawing_save_ink_state",
            json!({"noteId":"missing","yrsState":state}),
        );
        assert!(matches!(missing, Err(AppError::NotFound(_))));
    }

    #[test]
    fn requests_reject_unknown_commands_and_invalid_inputs_before_writing() {
        assert!(serde_json::from_value::<VaultRequest>(
            json!({"command":"execute_sql","args":{"sql":"DELETE FROM notes"}})
        )
        .is_err());
        assert!(serde_json::from_value::<VaultRequest>(
            json!({"command":"save_note","args":{"input":{"id":"note","yrs_state":"invalid"}}})
        )
        .is_err());
    }
}
