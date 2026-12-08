use mindstream_storage_core::{
    error::AppResult,
    notes::{self, CreateNote},
};
use rusqlite::Connection;

/// Only the isolated Pages demo receives these notes, on creation or reset.
pub fn seed(conn: &Connection) -> AppResult<()> {
    for (title, body) in [
        ("Welcome", include_str!("demo/welcome.md")),
        ("Plan your week", include_str!("demo/week.md")),
        ("Ideas", include_str!("demo/ideas.md")),
    ] {
        notes::create(
            conn,
            CreateNote {
                title: Some(title.into()),
                body: Some(body.into()),
                parent_collection_id: None,
                note_kind: None,
                tags: Vec::new(),
            },
        )?;
    }
    Ok(())
}
