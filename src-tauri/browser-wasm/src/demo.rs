use mindstream_storage_core::{
    error::AppResult,
    notes::{self, CreateNote},
};
use rusqlite::Connection;

const EN: [(&str, &str); 3] = [
    ("Welcome", include_str!("demo/en/welcome.md")),
    ("Plan your week", include_str!("demo/en/week.md")),
    ("Ideas", include_str!("demo/en/ideas.md")),
];

const DE: [(&str, &str); 3] = [
    ("Willkommen", include_str!("demo/de/welcome.md")),
    ("Plane deine Woche", include_str!("demo/de/week.md")),
    ("Ideen", include_str!("demo/de/ideas.md")),
];

/// Only the isolated Pages demo receives these notes, on creation or reset,
/// in the app's language when there is a translation.
pub fn seed(conn: &Connection, language: Option<&str>) -> AppResult<()> {
    let samples = match language {
        Some("de") => DE,
        _ => EN,
    };
    for (title, body) in samples {
        notes::create(
            conn,
            CreateNote {
                title: Some(title.into()),
                body: Some(body.into()),
                parent_collection_id: None,
                note_kind: None,
                tags: Vec::new(),
                plugin_data: None,
                folio: false,
            },
        )?;
    }
    Ok(())
}
