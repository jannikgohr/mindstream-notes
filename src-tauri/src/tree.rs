//! Folder and note summaries read from the same SQLite snapshot.
use crate::{
    collections,
    db::Db,
    error::{AppResult, CommandResult},
    notes,
};
use serde::Serialize;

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
pub fn load_tree(db: tauri::State<'_, Db>) -> CommandResult<tauri::ipc::Response> {
    let json = snapshot_json(&db)?;
    if json.len() >= LARGE_TREE_JSON_BYTES {
        db.shrink_memory();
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
        assert_eq!(
            snapshot_json(&db).unwrap(),
            serde_json::to_string(&result).unwrap()
        );
    }
}
