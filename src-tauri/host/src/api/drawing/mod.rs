//! A drawing as the boxes in it and the arrows between them, which is how an
//! agent reads and makes one. Where things go is decided here, as a model
//! guesses coordinates badly. The elements are Excalidraw's, in the maps that
//! `excalidraw-yjs.ts` keeps.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use layout::{Arrow, Size};
use mindstream_storage_core::yrs_doc;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::notes::invalid;
use crate::error::AppResult;

mod layout;
pub mod picture;

const SCENE: &str = "excalidraw:scene";
const ELEMENTS: &str = "excalidraw:elements";
pub const FILES: &str = "excalidraw:files";

const MOST: usize = 500;
const LONGEST_TEXT: usize = 2_000;

const FONT_SIZE: f64 = 20.0;
const LINE_HEIGHT: f64 = 1.25;
/// Between an arrow's end and the box it points to.
const GAP: f64 = 6.0;
/// Between boxes that are put into a drawing somebody else arranged.
const APART: f64 = 80.0;

#[derive(Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Shape {
    #[default]
    Rectangle,
    Ellipse,
    Diamond,
    /// Words without a box.
    Text,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Color {
    #[default]
    None,
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Violet,
    Gray,
}

const COLORS: [(&str, &str); 8] = [
    ("none", "transparent"),
    ("red", "#ffc9c9"),
    ("orange", "#ffd8a8"),
    ("yellow", "#ffec99"),
    ("green", "#b2f2bb"),
    ("blue", "#a5d8ff"),
    ("violet", "#d0bfff"),
    ("gray", "#e9ecef"),
];

#[derive(Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Heads {
    #[default]
    End,
    Both,
    None,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    id: String,
    text: String,
    #[serde(default)]
    shape: Option<Shape>,
    #[serde(default)]
    color: Option<Color>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    from: String,
    to: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    heads: Option<Heads>,
    #[serde(default)]
    dashed: Option<bool>,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    #[default]
    Down,
    Right,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    /// Of a box, an arrow or a text.
    id: String,
    text: Option<String>,
    color: Option<Color>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    #[serde(default, rename = "add_nodes")]
    pub nodes: Vec<Node>,
    #[serde(default, rename = "add_edges")]
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub change: Vec<Change>,
    #[serde(default)]
    pub remove: Vec<String>,
    /// Place all boxes anew.
    #[serde(default)]
    pub arrange: bool,
    #[serde(default)]
    pub direction: Option<Direction>,
}

fn text<'a>(element: &'a Value, key: &str) -> &'a str {
    element[key].as_str().unwrap_or_default()
}

fn number(element: &Value, key: &str) -> f64 {
    element[key].as_f64().unwrap_or_default()
}

fn is_box(element: &Value) -> bool {
    matches!(text(element, "type"), "rectangle" | "ellipse" | "diamond")
}

pub struct Scene {
    elements: Vec<Value>,
    /// From before elements had a map. The app rewrites it when it opens it.
    old: bool,
    touched: HashSet<String>,
}

impl Scene {
    pub fn read(state: &[u8]) -> Self {
        let scene = yrs_doc::map_as_json(state, SCENE);
        let mut by_id = yrs_doc::map_as_json(state, ELEMENTS);
        let order = scene.get("elementOrder").and_then(Value::as_array);
        let mut elements: Vec<Value> = order
            .into_iter()
            .flatten()
            .filter_map(|id| by_id.remove(id.as_str()?))
            .collect();
        elements.extend(by_id.into_iter().map(|(_, element)| element));
        let old = scene.get("elements").and_then(Value::as_array);
        if let Some(all) = old {
            elements = all.clone();
        }
        if elements.iter().all(|element| element["index"].is_string()) {
            elements.sort_by(|a, b| text(a, "index").cmp(text(b, "index")));
        }
        Self {
            elements,
            old: old.is_some(),
            touched: HashSet::new(),
        }
    }

    fn shown(&self) -> impl Iterator<Item = &Value> {
        let here = |element: &&Value| element["isDeleted"] != json!(true);
        self.elements.iter().filter(here)
    }

    fn get(&self, id: &str) -> Option<&Value> {
        self.shown().find(|element| text(element, "id") == id)
    }

    /// An element about to change. Whoever has the drawing open keeps the
    /// higher version of each.
    fn change(&mut self, id: &str) -> Option<&mut Value> {
        let all = self.elements.iter_mut();
        let element = all.into_iter().find(|element| text(element, "id") == id)?;
        if self.touched.insert(id.into()) {
            element["version"] = json!(number(element, "version") as i64 + 1);
            element["versionNonce"] = json!(random());
            element["updated"] = json!(now());
        }
        Some(element)
    }

    fn add(&mut self, mut element: Value) {
        let last = self.elements.iter().map(|other| text(other, "index")).max();
        element["index"] = json!(index_after(last.unwrap_or_default()));
        self.touched.insert(text(&element, "id").into());
        self.elements.push(element);
    }

    /// The words in a box or on an arrow.
    fn words(&self, holder: &str) -> Option<&Value> {
        self.shown()
            .find(|element| element["containerId"] == json!(holder))
    }

    /// The one text that stands over a box. Many people put it there and not
    /// into the box.
    fn over(&self, node: &Value) -> Option<&Value> {
        let (left, top, right, bottom) = bounds(node);
        let mut inside = self.shown().filter(|words| {
            let (x, y) = middle(words);
            text(words, "type") == "text"
                && words["containerId"].is_null()
                && (left..right).contains(&x)
                && (top..bottom).contains(&y)
        });
        inside.next().filter(|_| inside.next().is_none())
    }

    /// Boxes, and words that an arrow is joined to, by ID.
    fn nodes(&self) -> Vec<&Value> {
        let joined: HashSet<&str> = self
            .shown()
            .flat_map(|arrow| ends(arrow).into_iter().flatten())
            .collect();
        let is_node = |element: &&Value| {
            is_box(element)
                || text(element, "type") == "text"
                    && element["containerId"].is_null()
                    && joined.contains(text(element, "id"))
        };
        self.shown().filter(is_node).collect()
    }

    /// What is in the drawing, in the words that [`Edit`] takes.
    pub fn outline(&self, files: &Map<String, Value>) -> Value {
        let nodes = self.nodes();
        let mut told: HashSet<&str> = HashSet::new();
        let mut boxes = Vec::new();
        for node in &nodes {
            let id = text(node, "id");
            let is_text = text(node, "type") == "text";
            let words = match is_text {
                true => Some(*node),
                false => self.words(id).or_else(|| self.over(node)),
            };
            told.extend(words.map(|words| text(words, "id")));
            let mut about = json!({
                "id": id,
                "text": words.map(said).unwrap_or_default(),
                "shape": text(node, "type"),
            });
            let color = text(node, "backgroundColor");
            if !matches!(color, "" | "transparent") {
                let named = COLORS.iter().find(|(_, code)| *code == color);
                about["color"] = json!(named.map_or(color, |(name, _)| name));
            }
            boxes.push(about);
        }
        let mut arrows = Vec::new();
        let mut other: HashMap<&str, usize> = HashMap::new();
        let mut images = Vec::new();
        for element in self.shown() {
            match text(element, "type") {
                "arrow" | "line" if ends(element) != [None, None] => {
                    let id = text(element, "id");
                    let words = self.words(id);
                    told.extend(words.map(|words| text(words, "id")));
                    let [from, to] = ends(element);
                    let mut about = json!({ "id": id, "from": from, "to": to });
                    if let Some(words) = words {
                        about["text"] = json!(said(words));
                    }
                    let head = |key: &str| !element[key].is_null();
                    match (head("startArrowhead"), head("endArrowhead")) {
                        (true, true) => about["heads"] = json!("both"),
                        (false, false) => about["heads"] = json!("none"),
                        (true, false) => {
                            about["from"] = json!(to);
                            about["to"] = json!(from);
                        }
                        (false, true) => {}
                    }
                    arrows.push(about);
                }
                "image" => {
                    let file = files.get(text(element, "fileId"));
                    images.extend(file.and_then(|file| file["assetId"].as_str()));
                }
                "text" | "rectangle" | "ellipse" | "diamond" => {}
                kind => *other.entry(kind).or_default() += 1,
            }
        }
        let loose: Vec<_> = self
            .shown()
            .filter(|element| text(element, "type") == "text")
            .filter(|words| !told.contains(text(words, "id")))
            .map(|words| json!({ "id": text(words, "id"), "text": said(words) }))
            .collect();
        json!({
            "nodes": boxes,
            "edges": arrows,
            "texts": loose,
            "images": images,
            "other": other,
        })
    }

    /// All words in it, a line for each place that has some.
    pub fn all_text(&self) -> String {
        let words = self.shown().filter(|it| text(it, "type") == "text");
        words.map(said).collect::<Vec<_>>().join("\n")
    }

    pub fn is_empty(&self) -> bool {
        self.shown().next().is_none()
    }

    pub fn svg(&self, state: &[u8], file: impl Fn(&str) -> Option<String>) -> String {
        let scene = yrs_doc::map_as_json(state, SCENE);
        let background = scene
            .get("appState")
            .and_then(|app| app["viewBackgroundColor"].as_str());
        let mut elements: Vec<Value> = self.shown().cloned().collect();
        let arrows: HashSet<String> = elements
            .iter()
            .filter(|element| text(element, "type") == "arrow")
            .map(|element| text(element, "id").into())
            .collect();
        for element in &mut elements {
            if arrows.contains(text(element, "containerId")) {
                element["onArrow"] = json!(true);
            }
        }
        picture::scene(&elements, background, file)
    }

    pub fn edit(&mut self, edit: Edit) -> AppResult<()> {
        if self.old {
            return invalid("the drawing is in an old format; open it once in the app");
        }
        for id in &edit.remove {
            self.remove(id)?;
        }
        for change in &edit.change {
            self.reword(change)?;
        }
        if self.elements.len() + edit.nodes.len() + edit.edges.len() > MOST * 4
            || edit.nodes.len() > MOST
            || edit.edges.len() > MOST
        {
            return invalid(format!(
                "a call can add at most {MOST} nodes and {MOST} edges"
            ));
        }
        let direction = edit.direction.unwrap_or_default();
        let first = self.nodes().is_empty();
        for node in &edit.nodes {
            self.add_node(node)?;
        }
        let known: HashSet<String> = self
            .shown()
            .filter(|element| is_box(element) || text(element, "type") == "text")
            .map(|element| text(element, "id").into())
            .collect();
        for edge in &edit.edges {
            if let Some(id) = [&edge.from, &edge.to]
                .into_iter()
                .find(|id| !known.contains(*id))
            {
                return invalid(format!("an edge names the node {id:?}, which is not there"));
            }
        }
        if edit.arrange || first {
            let edges = edit.edges.iter().map(|edge| self.add_edge(edge)).collect();
            let added: Vec<_> = edit.nodes.iter().map(|node| node.id.clone()).collect();
            self.arrange(edges, &added, direction);
        } else {
            self.fit_in(&edit, direction);
            for edge in &edit.edges {
                let id = self.add_edge(edge);
                self.attach(&id);
            }
        }
        Ok(())
    }

    /// The document with what changed.
    pub fn write(self, state: &[u8]) -> Vec<u8> {
        let order: Vec<_> = self.elements.iter().map(|e| e["id"].clone()).collect();
        let mut values = vec![
            (SCENE, "version".to_string(), json!(2)),
            (SCENE, "elementOrder".to_string(), json!(order)),
        ];
        for element in self.elements {
            let id = text(&element, "id").to_string();
            if self.touched.contains(&id) {
                values.push((ELEMENTS, id, element));
            }
        }
        yrs_doc::write_maps(state, &values)
    }

    fn remove(&mut self, id: &str) -> AppResult<()> {
        let Some(element) = self.get(id) else {
            return invalid(format!("the drawing has no {id:?} to remove"));
        };
        let mut gone = vec![id.to_string()];
        if !ends(element).iter().any(Option::is_some) {
            let joined = |arrow: &&Value| ends(arrow).contains(&Some(id));
            let arrows = self.shown().filter(joined);
            gone.extend(arrows.map(|arrow| text(arrow, "id").to_string()));
        }
        let words: Vec<_> = gone.iter().filter_map(|id| self.words(id)).collect();
        let words: Vec<_> = words.iter().map(|words| text(words, "id").into()).collect();
        gone.extend(words);
        let holders: Vec<String> = self
            .shown()
            .filter(|element| {
                let bound = element["boundElements"].as_array().into_iter().flatten();
                bound
                    .clone()
                    .any(|it| gone.iter().any(|id| it["id"] == json!(id)))
            })
            .map(|element| text(element, "id").into())
            .collect();
        for id in &holders {
            let Some(element) = self.change(id) else {
                continue;
            };
            if let Some(bound) = element["boundElements"].as_array_mut() {
                bound.retain(|it| !gone.iter().any(|id| it["id"] == json!(id)));
            }
        }
        for id in &gone {
            if let Some(element) = self.change(id) {
                element["isDeleted"] = json!(true);
            }
        }
        Ok(())
    }

    fn reword(&mut self, change: &Change) -> AppResult<()> {
        let id = change.id.as_str();
        let Some(element) = self.get(id) else {
            return invalid(format!("the drawing has no {id:?} to change"));
        };
        let (boxed, is_text) = (is_box(element), text(element, "type") == "text");
        if let Some(color) = change.color {
            if !boxed {
                return invalid(format!("{id:?} is no box and has no color"));
            }
            if let Some(element) = self.change(id) {
                element["backgroundColor"] = json!(COLORS[color as usize].1);
                element["fillStyle"] = json!("solid");
            }
        }
        let Some(wanted) = &change.text else {
            return Ok(());
        };
        let wanted = checked(wanted)?;
        let Some(holder) = self.get(id) else {
            return Ok(());
        };
        let words = match is_text {
            true => Some(holder),
            false => self
                .words(id)
                .or_else(|| self.over(holder).filter(|_| boxed)),
        };
        let font = words.map_or(FONT_SIZE, font_size);
        let words = words.map(|words| text(words, "id").to_string());
        if wanted.is_empty() {
            return words.map_or(Ok(()), |words| self.remove(&words));
        }
        let lines = match (is_text, boxed) {
            (true, _) => wanted.clone(),
            (_, true) => {
                let now = wrapped(&wanted, inside(holder).max(60.0), font);
                // A box for a few words would become a tall one.
                match now.lines().count() > wanted.lines().count() + 1 {
                    true => {
                        let room = room(text(holder, "type")).max(inside(holder));
                        wrapped(&wanted, room, font)
                    }
                    false => now,
                }
            }
            _ => wrapped(&wanted, 200.0, font),
        };
        let size = measured(&lines, font);
        let center = middle(holder);
        match words {
            Some(words) => self.set_words(&words, &lines, &wanted, size, center),
            None if boxed || matches!(text(holder, "type"), "arrow" | "line") => {
                self.hold(id, &lines, &wanted, size, center);
            }
            None => return invalid(format!("{id:?} can have no text")),
        }
        if boxed {
            self.grow(id, size);
        } else if !is_text {
            self.attach(id);
        }
        Ok(())
    }

    fn set_words(&mut self, id: &str, lines: &str, whole: &str, size: Size, center: (f64, f64)) {
        if let Some(words) = self.change(id) {
            words["text"] = json!(lines);
            words["originalText"] = json!(whole);
            resize(words, size, center);
        }
    }

    /// Make a box as large as its words need, around its middle.
    fn grow(&mut self, id: &str, words: Size) {
        let Some(element) = self.get(id) else { return };
        let center = middle(element);
        let need = around(text(element, "type"), words);
        let (width, height) = (number(element, "width"), number(element, "height"));
        if need.width <= width + 20.0 && need.height <= height + 10.0 {
            return;
        }
        let size = Size {
            width: width.max(need.width),
            height: height.max(need.height),
        };
        if let Some(element) = self.change(id) {
            resize(element, size, center);
        }
        let joined = |arrow: &&Value| ends(arrow).contains(&Some(id));
        let arrows: Vec<String> = self
            .shown()
            .filter(joined)
            .map(|arrow| text(arrow, "id").into())
            .collect();
        for arrow in arrows {
            self.attach(&arrow);
        }
    }

    /// Put words into a box or onto an arrow.
    fn hold(&mut self, holder: &str, lines: &str, whole: &str, size: Size, center: (f64, f64)) {
        let id = new_id();
        let mut words = text_element(&id, lines, whole, size);
        words["containerId"] = json!(holder);
        resize(&mut words, size, center);
        self.add(words);
        self.bind(holder, "text", &id);
    }

    fn bind(&mut self, holder: &str, kind: &str, id: &str) {
        let Some(element) = self.change(holder) else {
            return;
        };
        let bound = json!({ "type": kind, "id": id });
        match element["boundElements"].as_array_mut() {
            Some(all) => all.push(bound),
            None => element["boundElements"] = json!([bound]),
        }
    }

    fn add_node(&mut self, node: &Node) -> AppResult<()> {
        let id = node.id.as_str();
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        if id.is_empty() || id.len() > 64 || !id.chars().all(plain) {
            return invalid(format!(
                "the node ID {id:?} has to be letters, digits, - and _, at most 64"
            ));
        }
        if self
            .elements
            .iter()
            .any(|element| text(element, "id") == id)
        {
            return invalid(format!(
                "there is or was a node {id:?} already; take another ID"
            ));
        }
        let whole = checked(&node.text)?;
        let shape = node.shape.unwrap_or_default();
        if shape == Shape::Text {
            let size = measured(&whole, FONT_SIZE);
            self.add(text_element(id, &whole, &whole, size));
            return Ok(());
        }
        let kind = match shape {
            Shape::Ellipse => "ellipse",
            Shape::Diamond => "diamond",
            _ => "rectangle",
        };
        let lines = wrapped(&whole, room(kind), FONT_SIZE);
        let size = measured(&lines, FONT_SIZE);
        let mut element = element(id, kind, around(kind, size));
        element["backgroundColor"] = json!(COLORS[node.color.unwrap_or_default() as usize].1);
        element["roundness"] = match shape {
            Shape::Rectangle => json!({ "type": 3 }),
            Shape::Diamond => json!({ "type": 2 }),
            _ => Value::Null,
        };
        let center = middle(&element);
        self.add(element);
        if !whole.is_empty() {
            self.hold(id, &lines, &whole, size, center);
        }
        Ok(())
    }

    /// An arrow that has no place yet. Gives its ID.
    fn add_edge(&mut self, edge: &Edge) -> String {
        let id = new_id();
        let nothing = Size {
            width: 0.0,
            height: 0.0,
        };
        let mut arrow = element(&id, "arrow", nothing);
        let heads = edge.heads.unwrap_or_default();
        let binding = |to: &str| json!({ "elementId": to, "focus": 0, "gap": GAP });
        let more = json!({
            "points": [[0, 0], [0, 0]],
            "lastCommittedPoint": null,
            "startBinding": binding(&edge.from),
            "endBinding": binding(&edge.to),
            "startArrowhead": (heads == Heads::Both).then_some("arrow"),
            "endArrowhead": (heads != Heads::None).then_some("arrow"),
            "elbowed": false,
            "roundness": { "type": 2 },
            "strokeStyle": if edge.dashed == Some(true) { "dashed" } else { "solid" },
        });
        for (key, value) in more.as_object().into_iter().flatten() {
            arrow[key] = value.clone();
        }
        self.add(arrow);
        self.bind(&edge.from, "arrow", &id);
        if edge.from != edge.to {
            self.bind(&edge.to, "arrow", &id);
        }
        let whole = edge.text.as_deref().map(str::trim).unwrap_or_default();
        if !whole.is_empty() {
            let whole: String = whole.chars().take(LONGEST_TEXT).collect();
            let lines = wrapped(&whole, 200.0, FONT_SIZE);
            let size = measured(&lines, FONT_SIZE);
            self.hold(&id, &lines, &whole, size, (0.0, 0.0));
        }
        id
    }

    /// Move an element, and the words in it, to a new middle.
    fn put(&mut self, id: &str, center: (f64, f64)) {
        let words = self.words(id).map(|words| text(words, "id").to_string());
        for id in words.iter().map(String::as_str).chain([id]) {
            if let Some(element) = self.change(id) {
                resize(element, size(element), center);
            }
        }
    }

    /// Lead an arrow through `bends` from the edge of one box to the other's.
    fn lead(&mut self, id: &str, bends: &[(f64, f64)]) {
        let Some(arrow) = self.get(id) else { return };
        let [from, to] = ends(arrow).map(|id| id.and_then(|id| self.get(id)));
        let own = points(arrow);
        let free = |at: Option<&(f64, f64)>| at.copied().unwrap_or_default();
        let mut line = Vec::new();
        match (from, to) {
            (Some(one), Some(other)) if text(one, "id") == text(other, "id") => {
                line = around_itself(one, self.words(id).map(size), below(one, bends));
            }
            _ => {
                let start = from.map_or_else(|| free(own.first()), middle);
                let end = to.map_or_else(|| free(own.last()), middle);
                let first = *bends.first().unwrap_or(&end);
                let last = *bends.last().unwrap_or(&start);
                line.push(from.map_or(start, |from| border(from, first)));
                line.extend(bends);
                line.push(to.map_or(end, |to| border(to, last)));
            }
        }
        let (x, y) = line[0];
        let all = |axis: fn(&(f64, f64)) -> f64| {
            let least = line.iter().map(axis).fold(f64::INFINITY, f64::min);
            line.iter().map(axis).fold(f64::NEG_INFINITY, f64::max) - least
        };
        let size = (all(|at| at.0), all(|at| at.1));
        let points: Vec<_> = line.iter().map(|at| [at.0 - x, at.1 - y]).collect();
        // Where Excalidraw puts the words on an arrow.
        let half = line.len() / 2;
        let center = match line.len() % 2 {
            1 => line[half],
            _ => (
                (line[half - 1].0 + line[half].0) / 2.0,
                (line[half - 1].1 + line[half].1) / 2.0,
            ),
        };
        if let Some(arrow) = self.change(id) {
            arrow["x"] = json!(x);
            arrow["y"] = json!(y);
            arrow["width"] = json!(size.0);
            arrow["height"] = json!(size.1);
            arrow["points"] = json!(points);
        }
        if let Some(words) = self.words(id).map(|words| text(words, "id").to_string()) {
            if let Some(words) = self.change(&words) {
                resize(words, self::size(words), center);
            }
        }
    }

    /// Lead an arrow anew where its boxes are now, by the bends it has.
    fn attach(&mut self, id: &str) {
        let Some(arrow) = self.get(id) else { return };
        let (x, y) = (number(arrow, "x"), number(arrow, "y"));
        let points = points(arrow);
        let inner = points.len().saturating_sub(1);
        let bends = points.get(1..inner).unwrap_or_default();
        let bends: Vec<_> = bends.iter().map(|at| (at.0 + x, at.1 + y)).collect();
        self.lead(id, &bends);
    }

    /// Place every box and arrow by what joins them.
    fn arrange(&mut self, mut edges: Vec<String>, added: &[String], direction: Direction) {
        let mut ids: Vec<String> = self
            .nodes()
            .iter()
            .map(|node| text(node, "id").into())
            .collect();
        // A text that no arrow is joined to goes with them only if it is new.
        for id in added {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        let places: HashMap<&str, usize> = ids
            .iter()
            .enumerate()
            .map(|(place, id)| (id.as_str(), place))
            .collect();
        let joined = self.shown().filter(|arrow| {
            matches!(ends(arrow), [Some(from), Some(to)]
                if places.contains_key(from) && places.contains_key(to))
        });
        edges = joined
            .map(|arrow| text(arrow, "id").into())
            .chain(edges)
            .collect();
        let mut seen = HashSet::new();
        edges.retain(|id| seen.insert(id.clone()));
        let label = |id: &str| self.words(id).map(size);
        let mut sizes: Vec<Size> = ids
            .iter()
            .map(|id| self.get(id).map_or_else(|| measured("", FONT_SIZE), size))
            .collect();
        let sideways = direction == Direction::Right;
        let mut arrows = Vec::new();
        for id in &edges {
            let Some([Some(from), Some(to)]) = self.get(id).map(ends) else {
                continue;
            };
            let arrow = Arrow {
                from: places[from],
                to: places[to],
                label: label(id),
            };
            if from == to {
                // Room for the loop, and as much on the other side.
                let (out, _) = loop_size(arrow.label, sideways);
                let size = &mut sizes[arrow.from];
                match sideways {
                    true => {
                        size.height += 2.0 * out + arrow.label.map_or(0.0, |it| it.height);
                    }
                    false => size.width += 2.0 * out + arrow.label.map_or(0.0, |it| it.width),
                }
            }
            arrows.push(arrow);
        }
        let corner = self.corner(&ids, added);
        let layout = layout::layered(&sizes, &arrows, sideways);
        let halves = layout.boxes.iter().zip(&sizes);
        let least = halves.fold((f64::INFINITY, f64::INFINITY), |least, (at, size)| {
            (
                least.0.min(at.0 - size.width / 2.0),
                least.1.min(at.1 - size.height / 2.0),
            )
        });
        let moved = |at: &(f64, f64)| (at.0 - least.0 + corner.0, at.1 - least.1 + corner.1);
        for (id, at) in ids.iter().zip(&layout.boxes) {
            self.put(id, moved(at));
        }
        for ((id, bends), arrow) in edges.iter().zip(&layout.bends).zip(&arrows) {
            let mut bends: Vec<_> = bends.iter().map(moved).collect();
            if arrow.from == arrow.to {
                let (x, y) = moved(&layout.boxes[arrow.from]);
                bends = vec![if sideways { (x, y + 1.0) } else { (x + 1.0, y) }];
            }
            self.lead(id, &bends);
        }
    }

    /// Where the top left of the boxes `ids` goes: where the old ones have it,
    /// or else below what is in the drawing besides them.
    fn corner(&self, ids: &[String], added: &[String]) -> (f64, f64) {
        let old = ids.iter().filter(|id| !added.contains(id));
        let old: Vec<_> = old.filter_map(|id| self.get(id)).map(bounds).collect();
        let least = |all: &[Bounds]| {
            let first = (f64::INFINITY, f64::INFINITY);
            all.iter()
                .fold(first, |least, it| (least.0.min(it.0), least.1.min(it.1)))
        };
        if !old.is_empty() {
            return least(&old);
        }
        let others: Vec<_> = self
            .shown()
            .filter(|element| {
                let own = |key: &str| ids.iter().any(|id| id == text(element, key));
                !own("id") && !own("containerId") && ends(element) == [None, None]
            })
            .filter(|element| !self.holds_an_arrows_words(element))
            .map(bounds)
            .collect();
        match others.iter().map(|it| it.3).reduce(f64::max) {
            Some(lowest) => (least(&others).0, lowest + APART),
            None => (0.0, 0.0),
        }
    }

    fn holds_an_arrows_words(&self, element: &Value) -> bool {
        let holder = element["containerId"].as_str().and_then(|id| self.get(id));
        holder.is_some_and(|holder| ends(holder) != [None, None])
    }

    /// Place new boxes near what they are joined to, where nothing is yet,
    /// and leave everything else.
    fn fit_in(&mut self, edit: &Edit, direction: Direction) {
        let sideways = direction == Direction::Right;
        let mut waiting: Vec<&str> = edit.nodes.iter().map(|node| node.id.as_str()).collect();
        while !waiting.is_empty() {
            let joins = |edge: &Edge, id: &str| edge.from == id || edge.to == id;
            let is_placed = |id: &String| !waiting.contains(&id.as_str());
            let next = waiting.iter().position(|id| {
                let mut own = edit.edges.iter().filter(|edge| joins(edge, id));
                own.any(|edge| is_placed(&edge.from) || is_placed(&edge.to))
            });
            let id = waiting.remove(next.unwrap_or(0));
            let Some(own) = self.get(id).map(size) else {
                continue;
            };
            let mut near = Vec::new();
            for edge in edit.edges.iter().filter(|edge| joins(edge, id)) {
                let (other, after) = match edge.from == id {
                    true => (edge.to.as_str(), -1.0),
                    false => (edge.from.as_str(), 1.0),
                };
                let other = Some(other).filter(|other| *other != id && !waiting.contains(other));
                let Some(other) = other.and_then(|other| self.get(other)) else {
                    continue;
                };
                let words = edge.text.as_deref().unwrap_or_default();
                near.push(Near {
                    at: middle(other),
                    size: size(other),
                    after,
                    words: measured(&wrapped(words, 200.0, FONT_SIZE), FONT_SIZE),
                });
            }
            let lines = self.lines(edit, &waiting, id);
            let taken = self.taken(id, &waiting);
            let place = match near.is_empty() {
                true => below_all(&taken, own),
                false => best_place(&near, &taken, &lines, own, sideways),
            };
            self.put(id, place);
        }
    }

    /// Where something is that a new box must not lie on.
    fn taken(&self, id: &str, waiting: &[&str]) -> Vec<Bounds> {
        let has_no_place = |it: &str| it == id || waiting.contains(&it);
        self.shown()
            .filter(|element| {
                !has_no_place(text(element, "id"))
                    && !has_no_place(text(element, "containerId"))
                    && !matches!(text(element, "type"), "arrow" | "line" | "frame")
            })
            .map(bounds)
            .collect()
    }

    /// The arrows that are there, and the new ones between boxes that have
    /// their place.
    fn lines(&self, edit: &Edit, waiting: &[&str], id: &str) -> Vec<Line> {
        let mut lines = Vec::new();
        for arrow in self.shown() {
            let (x, y) = (number(arrow, "x"), number(arrow, "y"));
            let points: Vec<_> = points(arrow)
                .iter()
                .map(|at| (at.0 + x, at.1 + y))
                .collect();
            lines.extend(points.windows(2).map(|ends| (ends[0], ends[1])));
        }
        let place = |it: &str| {
            let placed = it != id && !waiting.contains(&it);
            self.get(it).filter(|_| placed).map(middle)
        };
        let new = edit.edges.iter();
        lines.extend(new.filter_map(|edge| Some((place(&edge.from)?, place(&edge.to)?))));
        lines
    }
}

/// Left, top, right and bottom.
type Bounds = (f64, f64, f64, f64);
type Line = ((f64, f64), (f64, f64));

/// A box that a new one is joined to.
struct Near {
    /// Its middle.
    at: (f64, f64),
    size: Size,
    /// 1 if the new one comes after it and -1 if before.
    after: f64,
    /// Those on the arrow between them.
    words: Size,
}

fn below_all(taken: &[Bounds], own: Size) -> (f64, f64) {
    let Some(lowest) = taken.iter().map(|it| it.3).reduce(f64::max) else {
        return (0.0, 0.0);
    };
    let left = taken.iter().map(|it| it.0).fold(f64::INFINITY, f64::min);
    (left + own.width / 2.0, lowest + APART + own.height / 2.0)
}

/// The free place closest to where the boxes `near` would have the new one.
/// An arrow through a box counts like a long way, and so does an arrow that
/// is too short for its words.
fn best_place(
    near: &[Near],
    taken: &[Bounds],
    lines: &[Line],
    own: Size,
    sideways: bool,
) -> (f64, f64) {
    const STEP: f64 = 40.0;
    const THROUGH: f64 = 800.0;
    let wanted = |it: &Near| match sideways {
        true => {
            let way = (it.size.width + own.width) / 2.0 + it.words.width + APART;
            (it.at.0 + way * it.after, it.at.1)
        }
        false => {
            let way = (it.size.height + own.height) / 2.0 + it.words.height + APART;
            (it.at.0, it.at.1 + way * it.after)
        }
    };
    let free = |at: (f64, f64)| {
        let half = (own.width / 2.0 + 20.0, own.height / 2.0 + 20.0);
        !taken.iter().any(|(left, top, right, bottom)| {
            at.0 + half.0 > *left
                && at.0 - half.0 < *right
                && at.1 + half.1 > *top
                && at.1 - half.1 < *bottom
        })
    };
    let cost = |at: (f64, f64)| -> f64 {
        let cost = |it: &Near| {
            let ideal = wanted(it);
            let through = taken
                .iter()
                .filter(|other| passes((it.at, at), other))
                .count();
            let aside = (at.0 - it.at.0).abs() - (it.size.width + own.width) / 2.0;
            let down = (at.1 - it.at.1).abs() - (it.size.height + own.height) / 2.0;
            let short = (it.words.width + 50.0 - aside).min(it.words.height + 50.0 - down);
            (at.0 - ideal.0).abs()
                + (at.1 - ideal.1).abs()
                + short.max(0.0) * 8.0
                + through as f64 * THROUGH
        };
        let (x, y) = (own.width / 2.0, own.height / 2.0);
        let it = (at.0 - x, at.1 - y, at.0 + x, at.1 + y);
        let over = lines.iter().filter(|line| passes(**line, &it)).count();
        near.iter().map(cost).sum::<f64>() + over as f64 * THROUGH
    };
    let mut best = (f64::INFINITY, wanted(&near[0]));
    // Far enough out there is always room.
    for reach in [15, 60] {
        for start in near.iter().map(wanted) {
            for (across, down) in
                (-reach..=reach).flat_map(|x| (-reach..=reach).map(move |y| (x, y)))
            {
                let at = (
                    start.0 + f64::from(across) * STEP,
                    start.1 + f64::from(down) * STEP,
                );
                if free(at) {
                    let cost = cost(at);
                    if cost < best.0 {
                        best = (cost, at);
                    }
                }
            }
        }
        if best.0.is_finite() {
            break;
        }
    }
    best.1
}

/// Whether the line goes through the box, other than to end in it.
fn passes((from, to): Line, (left, top, right, bottom): &Bounds) -> bool {
    let inside =
        |at: (f64, f64)| (*left..=*right).contains(&at.0) && (*top..=*bottom).contains(&at.1);
    if inside(from) || inside(to) {
        return false;
    }
    let (mut enters, mut leaves) = (0.0_f64, 1.0_f64);
    for (start, way, low, high) in [
        (from.0, to.0 - from.0, left, right),
        (from.1, to.1 - from.1, top, bottom),
    ] {
        if way == 0.0 {
            if start < *low || start > *high {
                return false;
            }
            continue;
        }
        let (a, b) = ((low - start) / way, (high - start) / way);
        enters = enters.max(a.min(b));
        leaves = leaves.min(a.max(b));
    }
    enters < leaves
}

/// The boxes at the two ends of an arrow.
fn ends(arrow: &Value) -> [Option<&str>; 2] {
    ["startBinding", "endBinding"].map(|end| arrow[end]["elementId"].as_str())
}

fn said(words: &Value) -> String {
    let whole = words["originalText"].as_str();
    whole.unwrap_or_else(|| text(words, "text")).trim().into()
}

fn size(element: &Value) -> Size {
    Size {
        width: number(element, "width"),
        height: number(element, "height"),
    }
}

fn middle(element: &Value) -> (f64, f64) {
    (
        number(element, "x") + number(element, "width") / 2.0,
        number(element, "y") + number(element, "height") / 2.0,
    )
}

fn bounds(element: &Value) -> Bounds {
    let (x, y) = (number(element, "x"), number(element, "y"));
    let size = size(element);
    (x, y, x + size.width, y + size.height)
}

fn points(arrow: &Value) -> Vec<(f64, f64)> {
    let points = arrow["points"].as_array().into_iter().flatten();
    points
        .filter_map(|at| Some((at[0].as_f64()?, at[1].as_f64()?)))
        .collect()
}

fn resize(element: &mut Value, size: Size, center: (f64, f64)) {
    element["width"] = json!(size.width);
    element["height"] = json!(size.height);
    element["x"] = json!(center.0 - size.width / 2.0);
    element["y"] = json!(center.1 - size.height / 2.0);
}

/// Where a line from the middle of a box to `to` leaves it, a bit outside.
fn border(element: &Value, to: (f64, f64)) -> (f64, f64) {
    let (x, y) = middle(element);
    let (dx, dy) = (to.0 - x, to.1 - y);
    let long = dx.hypot(dy);
    if long == 0.0 {
        return (x, y);
    }
    let half = (
        (number(element, "width") / 2.0).max(1.0),
        (number(element, "height") / 2.0).max(1.0),
    );
    let (across, down) = (dx.abs() / half.0, dy.abs() / half.1);
    let part = match text(element, "type") {
        "ellipse" => 1.0 / across.hypot(down),
        "diamond" => 1.0 / (across + down),
        _ => 1.0 / across.max(down),
    };
    let part = (part + GAP / long).min(1.0);
    (x + dx * part, y + dy * part)
}

/// How wide a line of words in a box can be, as `getBoundTextMaxWidth` of
/// Excalidraw has it.
fn inside(element: &Value) -> f64 {
    let part = match text(element, "type") {
        "ellipse" => std::f64::consts::FRAC_1_SQRT_2,
        "diamond" => 0.5,
        _ => 1.0,
    };
    number(element, "width") * part - 10.0
}

/// How wide a line of words in a new box can be.
fn room(kind: &str) -> f64 {
    match kind {
        "ellipse" => 180.0,
        "diamond" => 140.0,
        _ => 240.0,
    }
}

/// How large a box is that has room for `words`.
fn around(kind: &str, words: Size) -> Size {
    let (part, width, height) = match kind {
        "ellipse" => (std::f64::consts::SQRT_2, 20.0, 20.0),
        "diamond" => (2.0, 14.0, 14.0),
        _ => (1.0, 40.0, 35.0),
    };
    Size {
        width: ((words.width + width) * part).max(80.0).ceil(),
        height: ((words.height + height) * part).max(60.0).ceil(),
    }
}

fn font_size(words: &Value) -> f64 {
    words["fontSize"].as_f64().unwrap_or(FONT_SIZE)
}

fn checked(text: &str) -> AppResult<String> {
    if text.chars().count() > LONGEST_TEXT {
        return invalid(format!("a text can have at most {LONGEST_TEXT} letters"));
    }
    Ok(text.replace("\r\n", "\n").trim().into())
}

fn line_width(line: &str, size: f64) -> f64 {
    static FACE: LazyLock<Option<ttf_parser::Face<'static>>> =
        LazyLock::new(|| ttf_parser::Face::parse(picture::FONT, 0).ok());
    let units = |letter: char| {
        let known = FACE.as_ref().and_then(|face| {
            let glyph = face.glyph_index(letter)?;
            face.glyph_hor_advance(glyph)
        });
        // Letters it lacks are mostly as wide as they are high.
        known.map_or(1.0, |units| f64::from(units) / 1000.0)
    };
    line.chars().map(units).sum::<f64>() * size
}

fn measured(text: &str, size: f64) -> Size {
    let widest = text.lines().map(|line| line_width(line, size));
    Size {
        width: widest.fold(0.0, f64::max).max(10.0),
        height: text.lines().count().max(1) as f64 * size * LINE_HEIGHT,
    }
}

fn wrapped(text: &str, room: f64, size: f64) -> String {
    let mut lines: Vec<String> = Vec::new();
    for whole in text.lines() {
        let mut line = String::new();
        for word in whole.split(' ') {
            let longer = match line.as_str() {
                "" => word.to_string(),
                line => format!("{line} {word}"),
            };
            if line.is_empty() || line_width(&longer, size) <= room {
                line = longer;
            } else {
                lines.push(std::mem::replace(&mut line, word.into()));
            }
        }
        lines.push(line);
    }
    lines.join("\n")
}

fn random() -> u32 {
    uuid::Uuid::new_v4().as_fields().0 >> 1
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn element(id: &str, kind: &str, size: Size) -> Value {
    json!({
        "id": id,
        "type": kind,
        "x": 0,
        "y": 0,
        "width": size.width,
        "height": size.height,
        "angle": 0,
        "strokeColor": "#1e1e1e",
        "backgroundColor": "transparent",
        "fillStyle": "solid",
        "strokeWidth": 2,
        "strokeStyle": "solid",
        "roughness": 1,
        "opacity": 100,
        "groupIds": [],
        "frameId": null,
        "roundness": null,
        "seed": random(),
        "version": 1,
        "versionNonce": random(),
        "isDeleted": false,
        "boundElements": [],
        "updated": now(),
        "link": null,
        "locked": false,
    })
}

fn text_element(id: &str, lines: &str, whole: &str, size: Size) -> Value {
    let mut words = element(id, "text", size);
    let more = json!({
        "text": lines,
        "originalText": whole,
        "fontSize": FONT_SIZE,
        "fontFamily": 5,
        "textAlign": "center",
        "verticalAlign": "middle",
        "containerId": null,
        "autoResize": true,
        "lineHeight": LINE_HEIGHT,
    });
    for (key, value) in more.as_object().into_iter().flatten() {
        words[key] = value.clone();
    }
    words
}

/// Whether an arrow from a box to itself goes below it, and not to its right.
fn below(element: &Value, bends: &[(f64, f64)]) -> bool {
    let (x, y) = middle(element);
    bends.first().is_some_and(|at| at.1 - y > at.0 - x)
}

/// How far an arrow from a box to itself goes out from it, and half of how
/// wide it is there, with room for the words on it.
fn loop_size(words: Option<Size>, below: bool) -> (f64, f64) {
    let words = words.unwrap_or(Size {
        width: 0.0,
        height: 0.0,
    });
    match below {
        true => (words.height / 2.0 + 30.0, words.width / 2.0 + 20.0),
        false => (words.width / 2.0 + 30.0, words.height / 2.0 + 15.0),
    }
}

fn around_itself(element: &Value, words: Option<Size>, below: bool) -> Vec<(f64, f64)> {
    let (x, y) = middle(element);
    let (out, half) = loop_size(words, below);
    let size = size(element);
    let corner = |side: f64| match below {
        true => (x - half * side, y + size.height / 2.0 + out),
        false => (x + size.width / 2.0 + out, y + half * side),
    };
    let (first, last) = (corner(-1.0), corner(1.0));
    vec![border(element, first), first, last, border(element, last)]
}

/// The next whole key after `last`, in the order keys of the package
/// `fractional-indexing` that Excalidraw has in `index`.
fn index_after(last: &str) -> String {
    const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let head = last.bytes().next().filter(u8::is_ascii_lowercase);
    let Some(head) = head.filter(|head| last.len() > usize::from(head - b'a') + 1) else {
        // No key yet, or one below zero, which starts with a capital.
        return "a0".into();
    };
    let count = usize::from(head - b'a') + 1;
    let mut digits = last.as_bytes()[1..=count].to_vec();
    for digit in digits.iter_mut().rev() {
        match DIGITS.iter().position(|known| known == digit) {
            Some(place) if place + 1 < DIGITS.len() => {
                *digit = DIGITS[place + 1];
                return format!("{}{}", char::from(head), String::from_utf8_lossy(&digits));
            }
            _ => *digit = b'0',
        }
    }
    let longer = digits.len() + 1;
    format!("{}{}", char::from(head + 1), "0".repeat(longer))
}

#[cfg(test)]
mod tests;
