//! How a drawing looks, for a model to see. Plain lines stand for the ones
//! that Excalidraw draws by hand.

use std::fmt::Write;
use std::sync::{Arc, LazyLock};

use resvg::usvg::{self, fontdb, ImageHrefResolver};
use serde_json::Value;
use tiny_skia::{Pixmap, Transform};

use super::{number, points, text};

/// The app's own for drawings, all its parts in one file.
pub const FONT: &[u8] = include_bytes!("../../../fonts/Excalifont-Regular.ttf");
const FAMILY: &str = "Excalifont";

const MARGIN: f64 = 30.0;
const MAX_ZOOM: f64 = 2.0;

static FONTS: LazyLock<Arc<fontdb::Database>> = LazyLock::new(|| {
    let mut fonts = fontdb::Database::new();
    // For the letters that the app's font lacks.
    fonts.load_system_fonts();
    fonts.load_font_data(FONT.to_vec());
    Arc::new(fonts)
});

/// Draw an SVG with its longer side at most `side` pixels long. It loads no
/// other file, as it may come from somebody else.
pub fn svg(file: &[u8], side: u32) -> Option<Pixmap> {
    let options = usvg::Options {
        fontdb: FONTS.clone(),
        font_family: FAMILY.into(),
        image_href_resolver: ImageHrefResolver {
            resolve_data: ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_data(file, &options).ok()?;
    let size = tree.size();
    let scale = (side as f32 / size.width().max(size.height())).min(MAX_ZOOM as f32);
    let pixels = |side: f32| ((side * scale).round() as u32).max(1);
    let mut picture = Pixmap::new(pixels(size.width()), pixels(size.height()))?;
    picture.fill(tiny_skia::Color::WHITE);
    let to_pixels = Transform::from_scale(scale, scale);
    resvg::render(&tree, to_pixels, &mut picture.as_mut());
    Some(picture)
}

/// The drawing as an SVG. `file` gives an image of it as a `data:` address.
pub fn scene(
    elements: &[Value],
    background: Option<&str>,
    file: impl Fn(&str) -> Option<String>,
) -> String {
    let (mut left, mut top) = (f64::INFINITY, f64::INFINITY);
    let (mut right, mut bottom) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for element in elements {
        for (x, y) in corners(element) {
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x), bottom.max(y));
        }
    }
    if left > right {
        (left, top, right, bottom) = (0.0, 0.0, 100.0, 100.0);
    }
    (left, top) = (left - MARGIN, top - MARGIN);
    let (width, height) = (right - left + MARGIN, bottom - top + MARGIN);
    let background = match background {
        None | Some("transparent") => "#ffffff",
        Some(color) => color,
    };
    let background = safe(background);
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"{left} {top} {width} {height}\"><rect x=\"{left}\" y=\"{top}\" \
         width=\"{width}\" height=\"{height}\" fill=\"{background}\"/>"
    );
    for element in elements {
        let (x, y) = (number(element, "x"), number(element, "y"));
        let (width, height) = (number(element, "width"), number(element, "height"));
        let opacity = element["opacity"].as_f64().unwrap_or(100.0) / 100.0;
        let angle = number(element, "angle").to_degrees();
        let (middle_x, middle_y) = (x + width / 2.0, y + height / 2.0);
        let _ = write!(
            svg,
            "<g opacity=\"{opacity}\" transform=\"rotate({angle} {middle_x} {middle_y}) \
             translate({x} {y})\">"
        );
        draw(&mut svg, element, (width, height), &background, &file);
        svg.push_str("</g>");
    }
    svg.push_str("</svg>");
    svg
}

/// Without what turning it does, which the margin mostly holds.
fn corners(element: &Value) -> Vec<(f64, f64)> {
    let (x, y) = (number(element, "x"), number(element, "y"));
    match points(element) {
        points if !points.is_empty() => points.iter().map(|at| (x + at.0, y + at.1)).collect(),
        _ => vec![
            (x, y),
            (x + number(element, "width"), y + number(element, "height")),
        ],
    }
}

fn safe(text: &str) -> String {
    text.replace(|c: char| c.is_control(), " ")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn draw(
    svg: &mut String,
    element: &Value,
    (width, height): (f64, f64),
    background: &str,
    file: &impl Fn(&str) -> Option<String>,
) {
    let stroke = safe(element["strokeColor"].as_str().unwrap_or("#1e1e1e"));
    let thick = element["strokeWidth"].as_f64().unwrap_or(2.0);
    let dashes = match text(element, "strokeStyle") {
        "dashed" => format!(" stroke-dasharray=\"{} {}\"", 8.0, 8.0 + thick),
        "dotted" => format!(" stroke-dasharray=\"{} {}\"", 1.5, 6.0 + thick),
        _ => String::new(),
    };
    let line = format!(
        "stroke=\"{stroke}\" stroke-width=\"{thick}\" stroke-linecap=\"round\" \
         stroke-linejoin=\"round\""
    );
    let fill = match element["backgroundColor"].as_str() {
        None | Some("transparent" | "") => "fill=\"none\"".to_string(),
        Some(color) => {
            let solid = text(element, "fillStyle") == "solid";
            let opacity = if solid { 1.0 } else { 0.5 };
            format!("fill=\"{}\" fill-opacity=\"{opacity}\"", safe(color))
        }
    };
    let points = points(element);
    let _ = match text(element, "type") {
        "rectangle" => {
            let round = if element["roundness"].is_null() {
                0.0
            } else {
                (width.min(height) * 0.25).min(32.0)
            };
            write!(
                svg,
                "<rect width=\"{width}\" height=\"{height}\" rx=\"{round}\" {fill} {line}{dashes}/>"
            )
        }
        "diamond" => write!(
            svg,
            "<path d=\"M{} 0L{width} {}L{} {height}L0 {}Z\" {fill} {line}{dashes}/>",
            width / 2.0,
            height / 2.0,
            width / 2.0,
            height / 2.0
        ),
        "ellipse" => {
            let (x, y) = (width / 2.0, height / 2.0);
            write!(
                svg,
                "<ellipse cx=\"{x}\" cy=\"{y}\" rx=\"{x}\" ry=\"{y}\" {fill} {line}{dashes}/>"
            )
        }
        "line" | "arrow" => {
            let closed = points.len() > 2 && points.first() == points.last();
            let fill = if closed { &fill } else { "fill=\"none\"" };
            let path = path(&points, !element["roundness"].is_null());
            let _ = write!(svg, "<path d=\"{path}\" {fill} {line}{dashes}/>");
            let mut back = points.clone();
            back.reverse();
            for (head, points) in [("endArrowhead", &points), ("startArrowhead", &back)] {
                arrowhead(svg, text(element, head), points, &line, &stroke);
            }
            Ok(())
        }
        "freedraw" => write!(
            svg,
            "<path d=\"{}\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"{}\" \
             stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
            path(&points, false),
            thick * 2.5
        ),
        "text" => {
            if element["onArrow"] == Value::Bool(true) {
                let _ = write!(
                    svg,
                    "<rect x=\"-4\" width=\"{}\" height=\"{height}\" fill=\"{background}\"/>",
                    width + 8.0
                );
            }
            words(svg, element, width, &stroke);
            Ok(())
        }
        "image" => match file(text(element, "fileId")) {
            Some(data) => image(svg, element, (width, height), &data),
            None => write!(
                svg,
                "<rect width=\"{width}\" height=\"{height}\" fill=\"#e9ecef\" stroke=\"#868e96\"/>"
            ),
        },
        "frame" | "magicframe" => write!(
            svg,
            "<rect width=\"{width}\" height=\"{height}\" rx=\"8\" fill=\"none\" \
             stroke=\"#bbbbbb\" stroke-width=\"2\"/><text y=\"-6\" font-size=\"14\" \
             fill=\"#999999\">{}</text>",
            safe(element["name"].as_str().unwrap_or("Frame"))
        ),
        _ => write!(
            svg,
            "<rect width=\"{width}\" height=\"{height}\" fill=\"#e9ecef\" stroke=\"#868e96\"/>\
             <text x=\"8\" y=\"24\" font-size=\"14\">{}</text>",
            safe(text(element, "link"))
        ),
    };
}

fn words(svg: &mut String, element: &Value, width: f64, color: &str) {
    let size = element["fontSize"].as_f64().unwrap_or(20.0);
    let line = size * element["lineHeight"].as_f64().unwrap_or(1.25);
    let (x, anchor) = match text(element, "textAlign") {
        "center" => (width / 2.0, "middle"),
        "right" => (width, "end"),
        _ => (0.0, "start"),
    };
    for (at, words) in text(element, "text").lines().enumerate() {
        // Its letters go 0.886 of the size up and 0.374 down.
        let y = at as f64 * line + (line - size * 1.26) / 2.0 + size * 0.886;
        let _ = write!(
            svg,
            "<text x=\"{x}\" y=\"{y}\" font-family=\"{FAMILY}\" font-size=\"{size}\" \
             fill=\"{color}\" text-anchor=\"{anchor}\" xml:space=\"preserve\">{}</text>",
            safe(words)
        );
    }
}

fn image(
    svg: &mut String,
    element: &Value,
    (width, height): (f64, f64),
    data: &str,
) -> std::fmt::Result {
    let data = safe(data);
    let part = &element["crop"];
    if !part.is_object() {
        return write!(
            svg,
            "<image width=\"{width}\" height=\"{height}\" preserveAspectRatio=\"none\" \
             href=\"{data}\"/>"
        );
    }
    write!(
        svg,
        "<svg width=\"{width}\" height=\"{height}\" viewBox=\"{} {} {} {}\" \
         preserveAspectRatio=\"none\"><image width=\"{}\" height=\"{}\" href=\"{data}\"/></svg>",
        number(part, "x"),
        number(part, "y"),
        number(part, "width"),
        number(part, "height"),
        number(part, "naturalWidth"),
        number(part, "naturalHeight"),
    )
}

fn path(points: &[(f64, f64)], round: bool) -> String {
    let mut path = String::new();
    for (at, (x, y)) in points.iter().enumerate() {
        let _ = if at == 0 {
            write!(path, "M{x} {y}")
        } else if round && points.len() > 2 {
            let point = |at: usize| points[at.min(points.len() - 1)];
            let (before, from, after) = (point(at.saturating_sub(2)), point(at - 1), point(at + 1));
            write!(
                path,
                "C{} {} {} {} {x} {y}",
                from.0 + (x - before.0) / 6.0,
                from.1 + (y - before.1) / 6.0,
                x - (after.0 - from.0) / 6.0,
                y - (after.1 - from.1) / 6.0,
            )
        } else {
            write!(path, "L{x} {y}")
        };
    }
    path
}

fn arrowhead(svg: &mut String, kind: &str, points: &[(f64, f64)], line: &str, color: &str) {
    let [.., from, tip] = points else { return };
    if kind.is_empty() {
        return;
    }
    let (dx, dy) = (tip.0 - from.0, tip.1 - from.1);
    let long = dx.hypot(dy);
    if long == 0.0 {
        return;
    }
    let (dx, dy) = (dx / long, dy / long);
    let size = (long / 2.0).min(18.0);
    // `along` from the tip backwards, `aside` to its left.
    let at = |along: f64, aside: f64| {
        let (x, y) = (
            tip.0 - dx * along - dy * aside,
            tip.1 - dy * along + dx * aside,
        );
        format!("{x} {y}")
    };
    let half = size * 0.45;
    let lines = |path: String| format!("<path d=\"{path}\" fill=\"none\" {line}/>");
    svg.push_str(&match kind {
        "bar" | "crowfoot_one" => lines(format!("M{}L{}", at(0.0, half), at(0.0, -half))),
        "dot" | "circle" | "circle_outline" => format!(
            "<circle cx=\"{}\" cy=\"{}\" r=\"{half}\" fill=\"{color}\"/>",
            tip.0, tip.1
        ),
        "crowfoot_many" | "crowfoot_one_or_many" => {
            let foot = at(size, 0.0);
            let (a, b) = (at(0.0, half), at(0.0, -half));
            lines(format!("M{foot}L{a}M{foot}L{b}"))
        }
        kind if kind.starts_with("triangle") || kind.starts_with("diamond") => format!(
            "<path d=\"M{}L{}L{}Z\" fill=\"{color}\"/>",
            at(0.0, 0.0),
            at(size, half),
            at(size, -half)
        ),
        _ => lines(format!(
            "M{}L{}L{}",
            at(size, half),
            at(0.0, 0.0),
            at(size, -half)
        )),
    });
}
