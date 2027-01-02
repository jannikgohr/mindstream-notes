//! How a drawing looks, for a model to see. Plain lines stand for the ones
//! that Excalidraw draws by hand.

use std::collections::HashSet;
use std::fmt::Write;
use std::sync::{Arc, LazyLock};

use kurbo::{Point, Rect, Size, Vec2};
use resvg::usvg::{self, fontdb, ImageHrefResolver};
use serde_json::Value;
use tiny_skia::{Pixmap, Transform};

use super::{bounds, number, points, text};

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
    elements: &[&Value],
    background: Option<&str>,
    file: impl Fn(&str) -> Option<String>,
) -> String {
    let all = elements.iter().map(|element| hull(element));
    let all = all.reduce(|all, one| all.union(one));
    let all = all.unwrap_or(Rect::new(0.0, 0.0, 100.0, 100.0));
    let frame = all.inflate(MARGIN, MARGIN);
    let (left, top, width, height) = (frame.x0, frame.y0, frame.width(), frame.height());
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
    let arrows: HashSet<&str> = elements
        .iter()
        .filter(|element| text(element, "type") == "arrow")
        .map(|element| text(element, "id"))
        .collect();
    for element in elements {
        let place = bounds(element);
        let (Point { x, y }, size) = (place.origin(), place.size());
        let opacity = element["opacity"].as_f64().unwrap_or(100.0) / 100.0;
        let angle = number(element, "angle").to_degrees();
        let Point {
            x: middle_x,
            y: middle_y,
        } = place.center();
        // So that the line does not go through the words on it.
        let behind = arrows
            .contains(text(element, "containerId"))
            .then_some(background.as_str());
        let _ = write!(
            svg,
            "<g opacity=\"{opacity}\" transform=\"rotate({angle} {middle_x} {middle_y}) \
             translate({x} {y})\">"
        );
        draw(&mut svg, element, size, behind, &file);
        svg.push_str("</g>");
    }
    svg.push_str("</svg>");
    svg
}

/// Without what turning it does, which the margin mostly holds.
fn hull(element: &Value) -> Rect {
    let own = bounds(element);
    let points = points(element).into_iter();
    let points = points.map(|at| at + own.origin().to_vec2());
    points
        .map(|at| Rect::from_points(at, at))
        .reduce(|all, one| all.union(one))
        .unwrap_or(own)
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
    size: Size,
    behind: Option<&str>,
    file: &impl Fn(&str) -> Option<String>,
) {
    let Size { width, height } = size;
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
            if let Some(background) = behind {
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
            Some(data) => image(svg, element, size, &data),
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
    Size { width, height }: Size,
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

fn path(points: &[Point], round: bool) -> String {
    let mut path = String::new();
    for (at, Point { x, y }) in points.iter().enumerate() {
        let _ = if at == 0 {
            write!(path, "M{x} {y}")
        } else if round && points.len() > 2 {
            let point = |at: usize| points[at.min(points.len() - 1)];
            let (before, from, after) = (point(at.saturating_sub(2)), point(at - 1), point(at + 1));
            write!(
                path,
                "C{} {} {} {} {x} {y}",
                from.x + (x - before.x) / 6.0,
                from.y + (y - before.y) / 6.0,
                x - (after.x - from.x) / 6.0,
                y - (after.y - from.y) / 6.0,
            )
        } else {
            write!(path, "L{x} {y}")
        };
    }
    path
}

fn arrowhead(svg: &mut String, kind: &str, points: &[Point], line: &str, color: &str) {
    let [.., from, tip] = points else { return };
    if kind.is_empty() {
        return;
    }
    let way = *tip - *from;
    let long = way.hypot();
    if long == 0.0 {
        return;
    }
    let way = way / long;
    let size = (long / 2.0).min(18.0);
    // `along` from the tip backwards, `aside` to its left.
    let at = |along: f64, aside: f64| {
        let at = *tip - way * along + Vec2::new(-way.y, way.x) * aside;
        format!("{} {}", at.x, at.y)
    };
    let half = size * 0.45;
    let lines = |path: String| format!("<path d=\"{path}\" fill=\"none\" {line}/>");
    svg.push_str(&match kind {
        "bar" | "crowfoot_one" => lines(format!("M{}L{}", at(0.0, half), at(0.0, -half))),
        "dot" | "circle" | "circle_outline" => format!(
            "<circle cx=\"{}\" cy=\"{}\" r=\"{half}\" fill=\"{color}\"/>",
            tip.x, tip.y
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
