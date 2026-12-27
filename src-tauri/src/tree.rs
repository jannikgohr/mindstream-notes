//! Folder and note summaries read from the same SQLite snapshot.
use crate::{
    collections,
    db::Db,
    error::{AppResult, CommandError, CommandResult},
    notes,
};
use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime};

#[derive(Serialize)]
pub struct TreeSnapshot {
    collections: Vec<collections::Collection>,
    notes: Vec<notes::NoteSummary>,
}

pub fn snapshot(db: &Db) -> AppResult<TreeSnapshot> {
    db.with_conn_mut(|conn| {
        let tx = conn.transaction()?;
        let result = TreeSnapshot {
            collections: collections::list(&tx)?,
            notes: notes::list(&tx, true)?,
        };
        tx.commit()?;
        Ok(result)
    })
}

pub fn snapshot_json(db: &Db) -> AppResult<String> {
    db.with_conn_mut(|conn| Ok(mindstream_storage_core::vault_api::load_tree_json(conn)?))
}

const LARGE_TREE_JSON_BYTES: usize = 512 * 1024;

#[tauri::command]
pub async fn load_tree<R: Runtime>(app: AppHandle<R>) -> CommandResult<tauri::ipc::Response> {
    tauri::async_runtime::spawn_blocking(move || response(&app.state::<Db>()))
        .await
        .map_err(|e| CommandError::task(format!("tree task: {e}")))?
}

fn response(db: &Db) -> CommandResult<tauri::ipc::Response> {
    let json = snapshot_json(db)?;
    if json.len() >= LARGE_TREE_JSON_BYTES {
        db.shrink_memory();
        #[cfg(desktop)]
        crate::webview_memory::trim_allocator_soon(std::time::Duration::from_secs(1));
    }
    Ok(tauri::ipc::Response::new(
        tauri::ipc::InvokeResponseBody::Json(json),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_includes_nested_and_trashed_notes_without_bodies() {
        let db = crate::db::open_memory_for_tests();
        db.with_conn(|conn| {
            conn.execute("INSERT INTO collections (id, name, position, created, modified) VALUES ('folder', 'Folder', 0, 1, 1)", [])?;
            conn.execute("INSERT INTO notes (id, title, body, parent_collection_id, position, created, modified, trashed_at) VALUES ('nested', 'Nested', 'private body', 'folder', 0, 1, 1, NULL), ('deleted', 'Deleted', '', NULL, 0, 1, 1, 1)", [])?;
            Ok(())
        }).unwrap();
        let result = snapshot(&db).unwrap();
        assert!(result
            .collections
            .iter()
            .any(|folder| folder.id == "folder"));
        assert!(result
            .notes
            .iter()
            .any(|note| note.id == "nested"
                && note.parent_collection_id.as_deref() == Some("folder")));
        assert!(result.notes.iter().any(|note| note.id == "deleted"));
        let json = serde_json::to_value(&result).unwrap();
        assert!(json["notes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|note| note.get("body").is_none()));
        let parsed: serde_json::Value = serde_json::from_str(&snapshot_json(&db).unwrap()).unwrap();
        assert_eq!(parsed["collections"], json["collections"]);
        let compact_notes = parsed["notes"].as_array().unwrap();
        assert_eq!(compact_notes.len(), 2);
        // Default fields are omitted in the compact wire format and restored by the parser.
        let nested = compact_notes.iter().find(|n| n["id"] == "nested").unwrap();
        assert_eq!(nested["parent_collection_id"], "folder");
        assert!(nested.get("trashed").is_none());
        assert!(nested.get("tags").is_none());
        assert!(nested.get("note_kind").is_none());
        assert!(nested.get("body").is_none());
        let deleted = compact_notes.iter().find(|n| n["id"] == "deleted").unwrap();
        assert_eq!(deleted["trashed"], true);
        assert!(deleted.get("parent_collection_id").is_none());
    }
}
