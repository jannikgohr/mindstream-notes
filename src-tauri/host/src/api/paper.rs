//! Notes that are pages and not text: handwritten ones and PDFs. Loading one
//! takes the vault, and reading its files, which can take long, does not.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use mindstream_storage_core::handwriting::{self, PageStatus, SheetPage};
use mindstream_storage_core::notes::{self, NoteKind};
use mindstream_storage_core::yrs_doc::{self, InkBackground, InkPage};
use mindstream_storage_core::{assets, pdf_text};
use rusqlite::Connection;
use serde_json::{json, Value};
use tiny_skia::{IntSize, Pixmap, Transform};

use super::files::{self, Size};
use super::notes::invalid;
use super::pdf::{self, Marks, Pdf};
use crate::db::Db;
use crate::error::{AppError, AppResult};

/// How much text an answer has before the pages go on in the next one.
const TEXT_AT_ONCE: usize = 40_000;
/// The longer side of a page if nobody says how large it should be.
const PICTURE_SIDE: u32 = 1600;
/// How long a search waits for the text of PDFs that nobody read before.
const INDEXING: Duration = Duration::from_secs(15);

pub(super) struct Paper {
    /// Those that are on this device, by attachment.
    files: HashMap<String, Vec<u8>>,
    kind: Kind,
}

enum Kind {
    Pdf {
        file: String,
        marks: Marks,
        /// What was written over it, by page.
        ink: Vec<InkPage>,
    },
    Ink(Vec<Sheet>),
}

struct Sheet {
    drawn: InkPage,
    read: SheetPage,
    background: Option<InkBackground>,
}

/// As many pages as one answer holds.
pub(super) struct Text {
    pub text: String,
    pub pages: usize,
    pub next_page: Option<usize>,
}

pub(super) fn is_paper(kind: NoteKind) -> bool {
    matches!(kind, NoteKind::Ink | NoteKind::Pdf)
}

impl Paper {
    pub fn load(conn: &Connection, id: &str) -> AppResult<Self> {
        let note = notes::load(conn, id)?;
        let state = &note.yrs_state;
        let (kind, wanted) = if note.summary.note_kind == NoteKind::Ink {
            let mut backgrounds = yrs_doc::ink_backgrounds(state);
            let sheets: Vec<_> = yrs_doc::ink_pages(state)
                .into_iter()
                .zip(handwriting::sheet(conn, id)?)
                .map(|(drawn, read)| Sheet {
                    background: backgrounds.remove(&drawn.id),
                    drawn,
                    read,
                })
                .collect();
            let of = |sheet: &Sheet| sheet.background.as_ref().map(InkBackground::files);
            let wanted = sheets.iter().filter_map(of).flatten().collect();
            (Kind::Ink(sheets), wanted)
        } else {
            let body: Value = serde_json::from_str(&note.body).unwrap_or_default();
            let file = body["pdfAssetId"].as_str().unwrap_or_default().to_string();
            let marks = Marks::new(
                yrs_doc::map_as_json(state, "pdf_annotations"),
                yrs_doc::map_as_json(state, "pdf_form_values"),
            );
            let ink = yrs_doc::ink_pages(state);
            (
                Kind::Pdf {
                    file: file.clone(),
                    marks,
                    ink,
                },
                vec![file],
            )
        };
        let mut files = HashMap::new();
        for file in wanted {
            match assets::load_for_note(conn, id, &file) {
                Ok(found) => files.insert(file, found.bytes),
                Err(AppError::NotFound(_)) => None,
                Err(err) => return Err(err),
            };
        }
        Ok(Self { files, kind })
    }

    fn open(&self, file: &str) -> AppResult<Pdf> {
        match self.files.get(file) {
            Some(file) => pdf::open(file.clone()),
            None => invalid("the note's file has not come to this device yet"),
        }
    }

    /// The text from page `from` on, counted from 1.
    pub fn text(&self, from: usize) -> AppResult<Text> {
        let first = from.max(1) - 1;
        let mut parts: Vec<String> = Vec::new();
        let (mut length, mut next_page) = (0, None);
        let pages = self.each_text(|at, page| {
            if at < first {
                return true;
            }
            if length > 0 && length + page.len() > TEXT_AT_ONCE {
                next_page = Some(at + 1);
                return false;
            }
            length += page.len();
            parts.push(page);
            true
        })?;
        if first >= pages {
            return Err(AppError::NotFound(format!(
                "there is no page {from}; the note has {pages}"
            )));
        }
        Ok(Text {
            text: parts.join("\n\n"),
            pages,
            next_page,
        })
    }

    /// Hand each page's text to `take` until it returns false. Gives the
    /// number of pages.
    fn each_text(&self, mut take: impl FnMut(usize, String) -> bool) -> AppResult<usize> {
        match &self.kind {
            Kind::Pdf { file, marks, ink } => {
                let pdf = self.open(file)?;
                for at in 0..pdf.len() {
                    let (mut text, mut told) = pdf.text(at, marks);
                    if text.is_empty() {
                        text = "(no text; look at its picture)".into();
                    }
                    if ink.get(at).is_some_and(|page| !page.strokes.is_empty()) {
                        told += "\n- Handwriting; see the picture of the page";
                    }
                    if !told.is_empty() {
                        text += &format!("\n\nMarked on this page:\n{}", told.trim_start());
                    }
                    if !take(at, format!("Page {}\n\n{text}", at + 1)) {
                        break;
                    }
                }
                Ok(pdf.len())
            }
            Kind::Ink(sheets) => {
                let mut printed = Printed::new(self);
                for (at, sheet) in sheets.iter().enumerate() {
                    let below = printed.on(sheet);
                    let (about, text) = sheet.handwriting();
                    let text = match below {
                        None => format!("Page {}{about}\n\n{text}", at + 1),
                        Some(below) => {
                            let about = if about == BLANK { " (none)" } else { about };
                            format!("Page {}\n\n{below}\n\nHandwriting{about}\n\n{text}", at + 1)
                        }
                    };
                    if !take(at, text.trim_end().into()) {
                        break;
                    }
                }
                Ok(sheets.len())
            }
        }
    }

    /// Page `number`, counted from 1, with what is on it.
    pub fn picture(&self, number: &str, size: &Size) -> AppResult<Value> {
        let side = size.max_size.unwrap_or(PICTURE_SIDE);
        let at = number.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
        let missing = |pages: usize| {
            AppError::NotFound(format!("there is no page {number}; the note has {pages}"))
        };
        let (drawn, told) = match &self.kind {
            Kind::Pdf { file, marks, ink } => {
                let pdf = self.open(file)?;
                let missing = || missing(pdf.len());
                let at = at.filter(|at| *at < pdf.len()).ok_or_else(missing)?;
                let mut drawn = pdf.picture(at, side, marks).ok_or_else(missing)?;
                if let Some(page) = ink.get(at) {
                    write_on(&mut drawn, page);
                }
                (drawn, pdf.text(at, marks).1)
            }
            Kind::Ink(sheets) => {
                let missing = || missing(sheets.len());
                let sheet = at.and_then(|at| sheets.get(at)).ok_or_else(missing)?;
                let page = &sheet.drawn;
                let Some(below) = &sheet.background else {
                    return match mindstream_ink::render_png(&page.strokes) {
                        Some(png) => files::picture(&png, "image/png", size),
                        None => invalid(format!("page {number} is blank")),
                    };
                };
                let mut drawn = self.background(below, page, side)?;
                write_on(&mut drawn, page);
                (drawn, String::new())
            }
        };
        let png = drawn
            .encode_png()
            .map_err(|err| AppError::InvalidArg(format!("the page cannot be drawn: {err}")))?;
        let mut answer = files::picture(&png, "image/png", size)?;
        if !told.is_empty() {
            answer["marked"] = json!(told);
        }
        Ok(answer)
    }

    fn background(&self, below: &InkBackground, page: &InkPage, side: u32) -> AppResult<Pixmap> {
        let broken = || AppError::InvalidArg("the page's background cannot be shown".into());
        if below.kind.as_deref() != Some("image") {
            let pdf = self.open(&below.asset_id)?;
            return pdf
                .picture(below.page_index, side, &Marks::default())
                .ok_or_else(broken);
        }
        let file = self.files.get(&below.asset_id);
        let (_, image) = file
            .and_then(|file| files::decoded(file))
            .ok_or_else(broken)?;
        // As large as the page, whose shape the picture of it may not have.
        let scale = f64::from(side) / page.width.max(page.height);
        let pixels = |side: f64| ((side * scale).round() as u32).max(1);
        let (width, height) = (pixels(page.width), pixels(page.height));
        let image = image
            .resize_exact(width, height, image::imageops::FilterType::Triangle)
            .into_rgb8();
        let rgba = image::DynamicImage::from(image).into_rgba8().into_raw();
        IntSize::from_wh(width, height)
            .and_then(|size| Pixmap::from_vec(rgba, size))
            .ok_or_else(broken)
    }

    /// What a search looks through, as the app's own index has it.
    fn search_text(&self) -> AppResult<String> {
        let mut pages = Vec::new();
        match &self.kind {
            Kind::Pdf { file, .. } => {
                let pdf = self.open(file)?;
                pages.extend((0..pdf.len()).map(|at| pdf.text(at, &Marks::default()).0));
            }
            Kind::Ink(sheets) => {
                let mut printed = Printed::new(self);
                for sheet in sheets {
                    let read = sheet.read.text.clone().unwrap_or_default();
                    let below = printed.on(sheet).unwrap_or_default();
                    pages.push(format!("{below}\n{read}").trim().into());
                }
            }
        }
        pages.retain(|page| !page.is_empty());
        Ok(pages.join("\n\n"))
    }
}

const BLANK: &str = " (blank)";

impl Sheet {
    fn handwriting(&self) -> (&'static str, &str) {
        let about = match self.read.status {
            PageStatus::Current => "",
            PageStatus::Outdated => " (written on since this text was read from it)",
            PageStatus::NotRead => " (not turned into text; look at the picture of the page)",
            PageStatus::Blank => BLANK,
        };
        let text = self.read.text.as_deref().unwrap_or_default();
        (about, text.trim())
    }
}

/// The text that handwritten pages have under the writing.
struct Printed<'a> {
    paper: &'a Paper,
    open: HashMap<&'a str, Option<Pdf>>,
}

impl<'a> Printed<'a> {
    fn new(paper: &'a Paper) -> Self {
        Self {
            paper,
            open: HashMap::new(),
        }
    }

    fn on(&mut self, sheet: &'a Sheet) -> Option<String> {
        let below = sheet.background.as_ref()?;
        if let Some(text) = &below.text {
            return Some(text.clone());
        }
        let file = below.text_asset_id.as_ref().unwrap_or(&below.asset_id);
        let open = || self.paper.open(file).ok();
        let pdf = self.open.entry(file).or_insert_with(open).as_ref()?;
        Some(pdf.text(below.page_index, &Marks::default()).0)
    }
}

fn write_on(picture: &mut Pixmap, page: &InkPage) {
    let scale = picture.width() as f32 / page.width as f32;
    let to_pixels = Transform::from_scale(scale, scale);
    mindstream_ink::draw(picture, &page.strokes, scale, to_pixels);
}

/// Read the text of `notes` that no search finds yet. The app does it while
/// its window is open, and nothing else does. Gives how many are left.
pub(super) fn index(db: &Db, notes: &[String]) -> AppResult<usize> {
    let started = Instant::now();
    for (at, id) in notes.iter().enumerate() {
        if started.elapsed() > INDEXING {
            return Ok(notes.len() - at);
        }
        let (paper, signature) = db.with_conn(|conn| -> AppResult<_> {
            let state = notes::load(conn, id)?.yrs_state;
            let signature = yrs_doc::ink_background_signature(&state);
            Ok((Paper::load(conn, id)?, signature))
        })?;
        match paper.search_text() {
            Ok(text) if matches!(paper.kind, Kind::Pdf { .. }) => {
                db.with_conn(|conn| pdf_text::store_text(conn, id, &text))?;
            }
            Ok(text) => {
                db.with_conn(|conn| pdf_text::store_ink_text(conn, id, &text, &signature))?;
            }
            Err(err) => log::info!("[api] no text for the search in the note {id}: {err}"),
        }
    }
    Ok(0)
}
