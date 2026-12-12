//! Shared fixtures for the sync unit tests.

use super::*;

/// An RFC 3339 time as the integer milliseconds payloads carry.
pub(super) fn at(time: &str) -> i64 {
    mindstream_storage_core::time::from_rfc3339(time).unwrap()
}

pub(super) fn remote_note(id: &str, parent: Option<&str>, trashed_at: Option<&str>) -> NotePayload {
    NotePayload {
        id: id.into(),
        parent_folder_id: parent.map(str::to_string),
        title: "Remote Title".into(),
        position: 0,
        created: at("2026-05-01T12:00:00Z"),
        modified: at("2026-05-02T12:00:00Z"),
        tags_state: tags_crdt::init(&[]),
        plugin_data_state: Vec::new(),
        trashed_at: trashed_at.map(at),
        yrs_state: vec![],
        body: String::new(),
        crypto_key: vec![],
        note_kind: "markdown".into(),
        payload_schema: None,
        order: Default::default(),
        came_from: None,
        unknown: Default::default(),
    }
}

pub(super) fn remote_folder(id: &str, parent: Option<&str>, name: &str) -> FolderPayload {
    FolderPayload {
        id: id.into(),
        parent_folder_id: parent.map(str::to_string),
        name: name.into(),
        position: 0,
        created: at("2026-04-01T12:00:00Z"),
        modified: at("2026-04-02T12:00:00Z"),
        trashed_at: None,
        order: Default::default(),
        came_from: None,
        unknown: Default::default(),
    }
}
