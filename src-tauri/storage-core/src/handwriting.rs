//! Recognized handwriting: what `ink.*` host calls read and write, the
//! "Recognized text" sheet, "Remove recognized text" and this device's
//! active recognizer. Both hosts run these, so they agree on signatures,
//! staleness and who may write.
//!
//! Text lives in the note's `ink:handwriting` map and syncs. The active
//! recognizer is per vault and device and does not.

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::error::AppResult;
use crate::yrs_doc::{self, InkRecognized};

/// Longest text stored for one page.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInfo {
    pub id: String,
    pub signature: String,
    pub has_strokes: bool,
    pub recognized: Option<InkRecognized>,
}

#[cfg(not(feature = "ink-render"))]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderPoint {
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
}

#[cfg(not(feature = "ink-render"))]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderStroke {
    pub color: u32,
    pub width: f32,
    pub points: Vec<RenderPoint>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rendered {
    pub page_id: String,
    pub signature: String,
    pub png: Vec<u8>,
    /// Populated when the host renders strokes on the JS side (browser Wasm
    /// omits `tiny-skia` to keep the startup Wasm small).
    #[cfg(not(feature = "ink-render"))]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<RenderStroke>,
}

/// What a plugin call may read about the one ink note it is about.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subject {
    pub note_id: String,
    /// Whether this account may edit the note.
    pub editable: bool,
    /// Whether the calling plugin is this device's active recognizer.
    pub active: bool,
    pub pages: Vec<PageInfo>,
    /// The page the call may render, when it has strokes.
    pub render: Option<Rendered>,
}

fn ink_state(conn: &Connection, note_id: &str) -> AppResult<Option<Vec<u8>>> {
    Ok(conn
        .query_row(
            "SELECT yrs_state FROM active_notes WHERE id = ?1 AND note_kind = 'ink'",
            params![note_id],
            |row| row.get::<_, Option<Vec<u8>>>(0),
        )
        .optional()?
        .map(Option::unwrap_or_default))
}

fn page_infos(state: &[u8]) -> (Vec<yrs_doc::InkPage>, Vec<PageInfo>) {
    let pages = yrs_doc::ink_pages(state);
    let mut recognized = yrs_doc::ink_recognized(state);
    let infos = pages
        .iter()
        .map(|page| PageInfo {
            id: page.id.clone(),
            signature: mindstream_ink::signature(&page.strokes),
            has_strokes: !page.strokes.is_empty(),
            recognized: recognized.remove(&page.id),
        })
        .collect();
    (pages, infos)
}

/// The snapshot behind `ink.*` for one call, or `None` when the note is not
/// an ink note outside the trash. `render` names the page whose image the
/// call may ask for.
pub fn subject(
    conn: &Connection,
    plugin_id: &str,
    note_id: &str,
    render: Option<&str>,
) -> AppResult<Option<Subject>> {
    let Some(state) = ink_state(conn, note_id)? else {
        return Ok(None);
    };
    let (pages, infos) = page_infos(&state);
    let render = render
        .and_then(|id| pages.iter().find(|page| page.id == id))
        .and_then(|page| {
            #[cfg(feature = "ink-render")]
            {
                Some(Rendered {
                    page_id: page.id.clone(),
                    signature: mindstream_ink::signature(&page.strokes),
                    png: mindstream_ink::render_png(&page.strokes)?,
                })
            }
            #[cfg(not(feature = "ink-render"))]
            {
                let has_finite = page
                    .strokes
                    .iter()
                    .any(|s| s.points.iter().any(|p| p.x.is_finite() && p.y.is_finite()));
                if !has_finite {
                    return None;
                }
                Some(Rendered {
                    page_id: page.id.clone(),
                    signature: mindstream_ink::signature(&page.strokes),
                    png: Vec::new(),
                    strokes: page
                        .strokes
                        .iter()
                        .map(|s| RenderStroke {
                            color: s.color,
                            width: s.width,
                            points: s
                                .points
                                .iter()
                                .filter(|p| p.x.is_finite() && p.y.is_finite())
                                .map(|p| RenderPoint {
                                    x: p.x,
                                    y: p.y,
                                    pressure: p.pressure,
                                })
                                .collect(),
                        })
                        .collect(),
                })
            }
        });
    Ok(Some(Subject {
        note_id: note_id.into(),
        editable: crate::plugin_data::editable(conn, note_id),
        active: active_recognizer(conn)?.as_deref() == Some(plugin_id),
        pages: infos,
        render,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WriteOutcome {
    Written,
    /// The page's strokes no longer match the signature, or it is gone.
    Stale,
    NotActiveRecognizer,
    ReadOnly,
}

/// Stores `text` for a page in one transaction that checks the signature
/// against the strokes as they are now. Prunes entries for pages that are
/// gone or blank, and clears the note's cached search text.
pub fn set_recognized_text(
    conn: &mut Connection,
    plugin_id: &str,
    note_id: &str,
    page_id: &str,
    signature: &str,
    text: &str,
) -> AppResult<WriteOutcome> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(crate::error::AppError::InvalidArg(format!(
            "recognized text is {} bytes, more than the {MAX_TEXT_BYTES} allowed",
            text.len()
        )));
    }
    let tx = conn.transaction()?;
    if active_recognizer(&tx)?.as_deref() != Some(plugin_id) {
        return Ok(WriteOutcome::NotActiveRecognizer);
    }
    let Some(state) = ink_state(&tx, note_id)? else {
        return Ok(WriteOutcome::Stale);
    };
    if !crate::plugin_data::editable(&tx, note_id) {
        return Ok(WriteOutcome::ReadOnly);
    }
    let (_, pages) = page_infos(&state);
    if !pages
        .iter()
        .any(|p| p.id == page_id && p.has_strokes && p.signature == signature)
    {
        return Ok(WriteOutcome::Stale);
    }
    let mut entries = vec![(
        page_id.to_string(),
        Some(InkRecognized {
            text: text.into(),
            signature: signature.into(),
            plugin: plugin_id.into(),
        }),
    )];
    for page in yrs_doc::ink_recognized(&state).keys() {
        if !pages.iter().any(|p| &p.id == page && p.has_strokes) {
            entries.push((page.clone(), None));
        }
    }
    if let Some(next) = yrs_doc::write_ink_recognized(&state, &entries) {
        save(&tx, note_id, &next)?;
    }
    tx.commit()?;
    Ok(WriteOutcome::Written)
}

/// A synced change that is no edit by the user, so it leaves `modified` alone
/// and marks `data_rev` as a plugin data write does. The note's cached search
/// text is rebuilt.
fn save(conn: &Connection, note_id: &str, state: &[u8]) -> AppResult<()> {
    conn.execute(
        "UPDATE notes SET yrs_state = ?2, rev = rev + 1,
                data_rev = CASE WHEN rev = pushed_rev OR rev = data_rev
                                THEN rev + 1 ELSE data_rev END,
                pdf_text = NULL, pdf_text_signature = NULL
         WHERE id = ?1",
        params![note_id, state],
    )?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PageStatus {
    /// The text was read from the page as it is.
    Current,
    /// The strokes changed since.
    Outdated,
    /// Strokes without text.
    NotRead,
    /// Nothing to read.
    Blank,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetPage {
    pub id: String,
    pub status: PageStatus,
    pub text: Option<String>,
}

/// Each visible page's text and status, for the "Recognized text" sheet.
pub fn sheet(conn: &Connection, note_id: &str) -> AppResult<Vec<SheetPage>> {
    let state: Option<Vec<u8>> = conn
        .query_row(
            "SELECT yrs_state FROM notes WHERE id = ?1 AND note_kind = 'ink'",
            params![note_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let (_, pages) = page_infos(&state.unwrap_or_default());
    Ok(pages
        .into_iter()
        .map(|page| {
            let status = match &page.recognized {
                Some(r) if page.has_strokes && r.signature == page.signature => PageStatus::Current,
                Some(_) => PageStatus::Outdated,
                None if page.has_strokes => PageStatus::NotRead,
                None => PageStatus::Blank,
            };
            SheetPage {
                id: page.id,
                status,
                text: page.recognized.map(|r| r.text),
            }
        })
        .collect())
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Removal {
    /// Notes whose text was or would be removed.
    pub notes: u32,
    /// Notes with text this account may not edit, which keep it.
    pub read_only: u32,
}

/// Counts, or with `apply` removes, `ink:handwriting` from every ink note in
/// the vault, trash included, and clears this device's active recognizer.
pub fn remove_all(conn: &mut Connection, apply: bool) -> AppResult<Removal> {
    let tx = conn.transaction()?;
    let rows: Vec<(String, Vec<u8>)> = {
        let mut stmt = tx.prepare(
            "SELECT id, yrs_state FROM notes WHERE note_kind = 'ink' AND yrs_state IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut removal = Removal::default();
    for (id, state) in rows {
        let pages: Vec<_> = yrs_doc::ink_recognized(&state)
            .into_keys()
            .map(|page| (page, None))
            .collect();
        if pages.is_empty() {
            continue;
        }
        if !crate::plugin_data::editable(&tx, &id) {
            removal.read_only += 1;
            continue;
        }
        removal.notes += 1;
        if apply {
            if let Some(next) = yrs_doc::write_ink_recognized(&state, &pages) {
                save(&tx, &id, &next)?;
            }
        }
    }
    if apply {
        tx.execute("DELETE FROM ink_recognizer", [])?;
        tx.commit()?;
    }
    Ok(removal)
}

pub fn active_recognizer(conn: &Connection) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT plugin_id FROM ink_recognizer WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()?)
}

/// `None` clears the choice.
pub fn set_active_recognizer(conn: &Connection, plugin_id: Option<&str>) -> AppResult<()> {
    match plugin_id {
        Some(id) => conn.execute(
            "INSERT OR REPLACE INTO ink_recognizer(id, plugin_id) VALUES (1, ?1)",
            params![id],
        )?,
        None => conn.execute("DELETE FROM ink_recognizer", [])?,
    };
    Ok(())
}

/// A recognizer was enabled: it becomes active when none is.
pub fn recognizer_enabled(conn: &Connection, plugin_id: &str) -> AppResult<()> {
    if active_recognizer(conn)?.is_none() {
        set_active_recognizer(conn, Some(plugin_id))?;
    }
    Ok(())
}

/// A recognizer was disabled or removed. If it was active, the choice is
/// cleared, and passes to `others`, the recognizers still enabled, when there
/// is exactly one.
pub fn recognizer_disabled(conn: &Connection, plugin_id: &str, others: &[String]) -> AppResult<()> {
    if active_recognizer(conn)?.as_deref() == Some(plugin_id) {
        let next = match others {
            [only] if only != plugin_id => Some(only.as_str()),
            _ => None,
        };
        set_active_recognizer(conn, next)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
