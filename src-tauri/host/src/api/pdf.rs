//! A PDF as an agent reads it: the text of a page, and a picture of it with
//! the marks that its readers made in the app. The app draws the same with
//! PDF.js, see `PdfNoteViewer.svelte`.

use hayro::hayro_interpret::font::Glyph;
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache,
    InterpreterSettings, Paint, PathDrawMode, RectExt, SoftMask, TransformExt,
};
use hayro::hayro_syntax::object::{Array, Dict, MaybeRef, Object};
use hayro::hayro_syntax::page::Page;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{RenderCache, RenderSettings};
use kurbo::{Affine, BezPath, Point, Vec2};
use mindstream_ink::Stroke;
use serde::Deserialize;
use serde_json::{Map, Value};
use tiny_skia::{IntSize, Pixmap, Transform};

use super::notes::invalid;
use crate::error::AppResult;

/// Nobody reads a page that is larger, and it would take much memory.
const MAX_SIDE: u32 = 4000;
/// `COMMENT_BORDER_WIDTH` in `export-annotated-pdf.ts`.
const COMMENT_BORDER: f32 = 1.5;

pub(super) struct Pdf(hayro::hayro_syntax::Pdf);

pub(super) fn open(file: Vec<u8>) -> AppResult<Pdf> {
    use hayro::hayro_syntax::LoadPdfError;
    match hayro::hayro_syntax::Pdf::new(file) {
        Ok(pdf) if !pdf.pages().is_empty() => Ok(Pdf(pdf)),
        Err(LoadPdfError::Decryption(_)) => invalid("the PDF is locked with a password"),
        _ => invalid("the file is not a PDF that can be read"),
    }
}

/// `PdfAnnotation` in `types.ts`. Coordinates are those of the PDF, whose
/// zero is at the bottom.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Annotation {
    #[serde(rename = "type")]
    kind: String,
    page_index: usize,
    #[serde(default)]
    rects: Vec<Area>,
    #[serde(default)]
    color: String,
    #[serde(default = "opaque")]
    opacity: f32,
    body: Option<String>,
    resolved: Option<bool>,
    deleted_at: Option<String>,
    strokes: Option<Vec<Line>>,
    signature: Option<Signature>,
}

fn opaque() -> f32 {
    1.0
}

#[derive(Clone, Copy, Deserialize)]
struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Deserialize)]
struct Line {
    points: Vec<LinePoint>,
    #[serde(default)]
    color: String,
    width: f32,
}

#[derive(Deserialize)]
struct LinePoint {
    x: f64,
    y: f64,
    pressure: Option<f32>,
}

/// Drawn on a pad of its own, whose zero is at the top.
#[derive(Deserialize)]
struct Signature {
    width: f64,
    height: f64,
    #[serde(default)]
    strokes: Vec<Line>,
    image: Option<SignatureImage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SignatureImage {
    data_url: String,
}

/// What its readers put onto a PDF.
#[derive(Default)]
pub(super) struct Marks {
    annotations: Vec<Annotation>,
    /// What was filled in, by the name PDF.js has for a field.
    form: Map<String, Value>,
}

impl Marks {
    pub fn new(annotations: Map<String, Value>, form: Map<String, Value>) -> Self {
        let mut annotations: Vec<Annotation> = annotations
            .into_iter()
            .filter_map(|(_, value)| serde_json::from_value(value).ok())
            .filter(|mark: &Annotation| mark.deleted_at.is_none())
            .collect();
        let top = |mark: &Annotation| mark.rects.first().map_or(0.0, |area| area.y + area.height);
        annotations.sort_by(|a, b| top(b).total_cmp(&top(a)));
        Self { annotations, form }
    }

    fn on(&self, page: usize) -> impl Iterator<Item = &Annotation> {
        let here = move |mark: &&Annotation| mark.page_index == page;
        self.annotations.iter().filter(here)
    }
}

impl Pdf {
    pub fn len(&self) -> usize {
        self.0.pages().len()
    }

    fn page(&self, at: usize) -> Option<&Page<'_>> {
        self.0.pages().get(at)
    }

    /// The words on page `at`, and then what the readers marked there.
    pub fn text(&self, at: usize, marks: &Marks) -> (String, String) {
        let Some(page) = self.page(at) else {
            return Default::default();
        };
        let glyphs = glyphs(page);
        let text = words(&glyphs, |_| true);
        let mut told: Vec<String> = Vec::new();
        let mut drawn = 0;
        for mark in marks.on(at) {
            let below = words(&glyphs, |at| mark.rects.iter().any(|area| area.holds(at)));
            let below = below.split_whitespace().collect::<Vec<_>>().join(" ");
            let on = if below.is_empty() {
                String::new()
            } else {
                format!(" on {below:?}")
            };
            let said = mark.body.as_deref().unwrap_or_default().trim();
            let said = if said.is_empty() {
                String::new()
            } else {
                format!(": {said}")
            };
            let done = if mark.resolved == Some(true) {
                " (resolved)"
            } else {
                ""
            };
            match mark.kind.as_str() {
                "highlight" => told.push(format!("- Highlight{on}{done}{said}")),
                "comment" => told.push(format!("- Comment{on}{done}{said}")),
                "signature" => told.push("- Signature".into()),
                _ => drawn += 1,
            }
        }
        if drawn > 0 {
            told.push("- Drawn or written by hand; see the picture of the page".into());
        }
        for (name, value) in filled_in(page, &marks.form) {
            told.push(format!("- The field {name:?} is filled in with {value:?}"));
        }
        (text, told.join("\n"))
    }

    /// Page `at` with the marks on it, its longer side `side` pixels long.
    pub fn picture(&self, at: usize, side: u32, marks: &Marks) -> Option<Pixmap> {
        let page = self.page(at)?;
        let (width, height) = page.render_dimensions();
        let scale = side.clamp(1, MAX_SIDE) as f32 / width.max(height);
        let settings = RenderSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
            ..Default::default()
        };
        let drawn = hayro::render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &settings,
        );
        let size = IntSize::from_wh(drawn.width().into(), drawn.height().into())?;
        let mut picture = Pixmap::from_vec(drawn.data_as_u8_slice().to_vec(), size)?;
        let to_pixels = Affine::scale(scale.into()) * page.initial_transform(true).to_kurbo();
        for mark in marks.on(at) {
            mark.draw(&mut picture, to_pixels, scale);
        }
        Some(picture)
    }
}

impl Area {
    fn holds(&self, at: Point) -> bool {
        (self.x..self.x + self.width).contains(&at.x)
            && (self.y..self.y + self.height).contains(&at.y)
    }
}

impl Annotation {
    fn draw(&self, picture: &mut Pixmap, to_pixels: Affine, scale: f32) {
        let lines = |lines: &[Line], from: Affine, scale: f32| {
            let strokes: Vec<_> = lines
                .iter()
                .map(|line| line.stroke(&self.color, self.opacity, to_pixels * from, scale))
                .collect();
            strokes
        };
        match self.kind.as_str() {
            "highlight" | "comment" => self.draw_areas(picture, to_pixels),
            "ink" => {
                let strokes = lines(
                    self.strokes.as_deref().unwrap_or_default(),
                    Affine::IDENTITY,
                    scale,
                );
                mindstream_ink::draw(picture, &strokes, 1.0, Transform::identity());
            }
            "signature" => {
                let (Some(signature), Some(area)) = (&self.signature, self.rects.first()) else {
                    return;
                };
                let (x, y) = (
                    area.width / signature.width.max(1.0),
                    area.height / signature.height.max(1.0),
                );
                let pad = Affine::new([x, 0.0, 0.0, -y, area.x, area.y + area.height]);
                let strokes = lines(&signature.strokes, pad, scale * y as f32);
                mindstream_ink::draw(picture, &strokes, 1.0, Transform::identity());
                if let Some(image) = signature.image.as_ref().and_then(SignatureImage::pixels) {
                    let fit = Affine::scale_non_uniform(
                        signature.width / f64::from(image.width()),
                        signature.height / f64::from(image.height()),
                    );
                    let paint = tiny_skia::PixmapPaint {
                        opacity: self.opacity.clamp(0.0, 1.0),
                        quality: tiny_skia::FilterQuality::Bilinear,
                        ..Default::default()
                    };
                    let place = transform(to_pixels * pad * fit);
                    picture.draw_pixmap(0, 0, image.as_ref(), &paint, place, None);
                }
            }
            _ => {}
        }
    }

    fn draw_areas(&self, picture: &mut Pixmap, to_pixels: Affine) {
        let [r, g, b] = rgb(&self.color);
        let mut paint = tiny_skia::Paint {
            blend_mode: tiny_skia::BlendMode::Multiply,
            ..Default::default()
        };
        let place = transform(to_pixels);
        for area in &self.rects {
            let (x, y) = (area.x as f32, area.y as f32);
            let Some(rect) =
                tiny_skia::Rect::from_xywh(x, y, area.width as f32, area.height as f32)
            else {
                continue;
            };
            let path = tiny_skia::PathBuilder::from_rect(rect);
            paint.set_color_rgba8(r, g, b, (self.opacity.clamp(0.0, 1.0) * 255.0) as u8);
            picture.fill_path(&path, &paint, tiny_skia::FillRule::Winding, place, None);
            if self.kind == "comment" {
                paint.set_color_rgba8(r, g, b, 255);
                let pen = tiny_skia::Stroke {
                    width: COMMENT_BORDER,
                    ..Default::default()
                };
                picture.stroke_path(&path, &paint, &pen, place, None);
            }
        }
    }
}

impl Line {
    fn stroke(&self, color: &str, opacity: f32, to_pixels: Affine, scale: f32) -> Stroke {
        let [r, g, b] = rgb(if self.color.is_empty() {
            color
        } else {
            &self.color
        });
        let alpha = (opacity.clamp(0.0, 1.0) * 255.0) as u8;
        let point = |point: &LinePoint| {
            let at = to_pixels * Point::new(point.x, point.y);
            mindstream_ink::Point {
                x: at.x as f32,
                y: at.y as f32,
                pressure: point.pressure.unwrap_or(1.0),
            }
        };
        Stroke {
            color: u32::from_be_bytes([alpha, r, g, b]),
            width: self.width * scale,
            points: self.points.iter().map(point).collect(),
        }
    }
}

impl SignatureImage {
    fn pixels(&self) -> Option<Pixmap> {
        let file = super::files::from_base64(&self.data_url).ok()?;
        Pixmap::decode_png(&file).ok()
    }
}

fn transform(affine: Affine) -> Transform {
    let [a, b, c, d, e, f] = affine.as_coeffs().map(|n| n as f32);
    Transform::from_row(a, b, c, d, e, f)
}

fn rgb(color: &str) -> [u8; 3] {
    let digits = u32::from_str_radix(color.trim_start_matches('#'), 16);
    let [_, r, g, b] = digits.unwrap_or(0).to_be_bytes();
    [r, g, b]
}

/// The fields of the page's form that have a value from the app, by the name
/// the file gives them.
fn filled_in(page: &Page<'_>, values: &Map<String, Value>) -> Vec<(String, String)> {
    let mut filled = Vec::new();
    let fields = page.raw().get::<Array<'_>>("Annots".as_bytes());
    for field in fields.iter().flat_map(Array::raw_iter) {
        let MaybeRef::Ref(at) = field else { continue };
        let id = match at.gen_number {
            0 => format!("{}R", at.obj_number),
            generation => format!("{}R{generation}", at.obj_number),
        };
        let value = match values.get(&id).map(|value| &value["value"]) {
            Some(Value::String(text)) if !text.is_empty() => text.clone(),
            Some(Value::Bool(true)) => "a tick".into(),
            Some(Value::Array(all)) if !all.is_empty() => {
                let all: Vec<_> = all.iter().filter_map(Value::as_str).collect();
                all.join(", ")
            }
            Some(Value::Number(number)) => number.to_string(),
            _ => continue,
        };
        let Some(field) = page
            .xref()
            .get::<Object<'_>>(at.into())
            .and_then(Object::into_dict)
        else {
            continue;
        };
        filled.push((field_name(&field).unwrap_or(id), value));
    }
    filled
}

/// A field without a name of its own is a part of the one above it.
fn field_name(field: &Dict<'_>) -> Option<String> {
    use hayro::hayro_syntax::object::String as Text;
    let named = |field: &Dict<'_>| {
        let name = field.get::<Text<'_>>("T".as_bytes())?;
        let bytes = name.as_bytes();
        Some(match bytes.strip_prefix(&[0xfe, 0xff]) {
            Some(wide) => {
                let (units, _) = wide.as_chunks();
                let units: Vec<_> = units.iter().map(|unit| u16::from_be_bytes(*unit)).collect();
                String::from_utf16_lossy(&units)
            }
            None => bytes.iter().map(|byte| char::from(*byte)).collect(),
        })
    };
    named(field).or_else(|| named(&field.get::<Dict<'_>>("Parent".as_bytes())?))
}

/// A piece of text where the page has it.
struct Letter {
    text: String,
    at: Point,
    /// Where the next one goes if it follows without a gap.
    next: Point,
    /// One letter's height, along the line's own up.
    up: Vec2,
}

fn glyphs(page: &Page<'_>) -> Vec<Letter> {
    let cache = InterpreterCache::new();
    let mut context = Context::new(
        Affine::IDENTITY,
        page.intersected_crop_box().to_kurbo(),
        &cache,
        page.xref(),
        InterpreterSettings::default(),
    );
    let mut letters = Letters::default();
    interpret_page(page, &mut context, &mut letters);
    letters.0
}

/// The letters that `wanted` takes by their middle, as lines of words. They
/// come in the order the file draws them, as in PDF.js.
fn words(letters: &[Letter], wanted: impl Fn(Point) -> bool) -> String {
    let mut text = String::new();
    let mut last: Option<&Letter> = None;
    for letter in letters {
        let middle = letter.at.midpoint(letter.next) + letter.up * 0.3;
        if !wanted(middle) {
            continue;
        }
        if let Some(last) = last {
            let size = last.up.hypot().max(letter.up.hypot()).max(f64::EPSILON);
            let up = last.up / last.up.hypot().max(f64::EPSILON);
            let along = Vec2::new(up.y, -up.x);
            let gap = letter.at - last.next;
            let (over, down) = (gap.dot(along) / size, gap.dot(up).abs() / size);
            if down > 1.9 {
                text.truncate(text.trim_end().len());
                text.push_str("\n\n");
            } else if down > 0.6 || over < -1.5 {
                text.truncate(text.trim_end().len());
                text.push('\n');
            } else if over > 0.15 && !text.ends_with(char::is_whitespace) {
                text.push(' ');
            }
        }
        if !(letter.text.trim().is_empty() && text.ends_with(char::is_whitespace)) {
            text.push_str(&letter.text);
        }
        last = Some(letter);
    }
    text.trim().into()
}

#[derive(Default)]
struct Letters(Vec<Letter>);

impl<'a> Device<'a> for Letters {
    fn draw_glyph(
        &mut self,
        glyph: &Glyph<'a>,
        transform: Affine,
        glyph_transform: Affine,
        _: &Paint<'a>,
        _: &GlyphDrawMode,
    ) {
        let text = match glyph.as_unicode() {
            Some(BfString::Char(c)) => c.to_string(),
            Some(BfString::String(text)) => text,
            None => return,
        };
        let text = text
            .replace(char::is_control, "")
            .replace('\u{fb00}', "ff")
            .replace('\u{fb01}', "fi")
            .replace('\u{fb02}', "fl")
            .replace('\u{fb03}', "ffi")
            .replace('\u{fb04}', "ffl");
        if text.is_empty() {
            return;
        }
        let place = transform * glyph_transform;
        let width = match glyph {
            Glyph::Outline(glyph) => glyph.advance_width().map(f64::from),
            Glyph::Type3(_) => None,
        };
        let at = place * Point::ZERO;
        self.0.push(Letter {
            text,
            at,
            next: place * Point::new(width.unwrap_or(500.0), 0.0),
            up: place * Point::new(0.0, 1000.0) - at,
        });
    }

    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
