//! A Markdown note's body from its editor document, spelled the way the
//! editor saves it.
//!
//! The editor (Crepe on y-prosemirror) keeps a note in the `prosemirror`
//! XmlFragment and saves the Markdown its serializer makes of it: Milkdown's
//! `SerializerState` turns the ProseMirror document into mdast, and
//! `mdast-util-to-markdown` with the GFM, math, task-list and callout handlers
//! spells it. This is a port of both for the schema the app ships, with the
//! editor's default settings (math on, trailing spaces trimmed).
//!
//! It has to match byte for byte, or devices rewrite each other's bodies.
//! `markdown_cases.json` pins it: `src/lib/editor/markdown-body.test.ts` runs
//! the cases through the real editor, the tests below through this port. A
//! dependency update that changes the editor's spelling fails the first.
//!
//! Content the port does not know gives `None`, never a partial body, the same
//! rule as `src/lib/editor/unknown-content.ts`.

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;
use yrs::types::text::YChange;
use yrs::types::xml::{Xml, XmlFragment, XmlOut};
use yrs::types::Text;
use yrs::updates::decoder::Decode;
use yrs::{Any, Doc, Out, ReadTxn, Transact, Update};

/// The Markdown body the editor would save for `state`, or `None` when the
/// fragment is empty or holds content this port does not know.
pub fn markdown_body(state: &[u8]) -> Option<String> {
    if super::folio::is_layout(state) {
        return super::folio::body(state);
    }
    let doc = Doc::new();
    {
        let update = Update::decode_v1(state).ok()?;
        doc.transact_mut().apply_update(update).ok()?;
    }
    let fragment = doc.get_or_insert_xml_fragment("prosemirror");
    let txn = doc.transact();
    if txn.store().pending_update().is_some() {
        return None;
    }
    let mut children = Vec::new();
    for child in fragment.children(&txn) {
        match child {
            XmlOut::Element(element) => children.push(read_element(&txn, &element)?),
            _ => return None,
        }
    }
    // The iteration stops at the first child that is not XML.
    if children.len() != fragment.len(&txn) as usize {
        return None;
    }
    // The editor always holds a block. An empty fragment is a note no editor
    // has opened, whose body is all there is of it.
    if children.is_empty() {
        return None;
    }
    let doc = PNode::element("doc", Attrs::new(), merge_text(children));
    let tree = to_mdast(&doc)?;
    let markdown = Writer::new().write_root(&tree)?;
    Some(trim_trailing(&markdown))
}

/// What a save stores with `editor.trimTrailing` on: spaces and tabs at the
/// end of a line go, except inside a code block. The same rule as
/// `trimTrailing` in `src/lib/editor/trim-trailing.ts`.
fn trim_trailing(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut fence = None;
    for line in markdown.split_inclusive('\n') {
        let text = line.strip_suffix('\n').unwrap_or(line);
        if let Some(open) = fence {
            // The fence is longer than any run of backticks in the code.
            if text.trim_start_matches([' ', '\t', '>']) != open {
                out.push_str(line);
                continue;
            }
            fence = None;
        } else {
            fence = code_fence(text);
        }
        trim_line_ends(line, &mut out);
    }
    out
}

/// The fence of the code block that starts on `line`, behind the markers of
/// the quotes, list items and footnotes it is in.
fn code_fence(line: &str) -> Option<&str> {
    static OPEN: OnceLock<Regex> = OnceLock::new();
    OPEN.get_or_init(|| {
        Regex::new(
            r"^(?:[ \t>]|[*+-] |[0-9]+[.)] |\[[ xX]\] |\[\^(?:\\\]|[^\]])+\]: )*(`{3,})[^`]*$",
        )
        .unwrap()
    })
    .captures(line)
    .and_then(|found| found.get(1))
    .map(|fence| fence.as_str())
}

/// `text.replace(/[ \t]+$/gm, '')`, added to `out`.
fn trim_line_ends(text: &str, out: &mut String) {
    let mut pending = String::new();
    for c in text.chars() {
        match c {
            ' ' | '\t' => pending.push(c),
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => {
                pending.clear();
                out.push(c);
            }
            _ => {
                out.push_str(&pending);
                pending.clear();
                out.push(c);
            }
        }
    }
}

// --- ProseMirror document from Yjs ------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Val {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    /// A value of another shape. Only attributes the serializer never reads
    /// may hold one.
    Other,
}

impl Val {
    fn from_any(any: &Any) -> Self {
        match any {
            Any::Null | Any::Undefined => Val::Null,
            Any::Bool(b) => Val::Bool(*b),
            Any::Number(n) => Val::Num(*n),
            Any::BigInt(n) => Val::Num(*n as f64),
            Any::String(s) => Val::Str(s.to_string()),
            _ => Val::Other,
        }
    }

    fn truthy(&self) -> bool {
        match self {
            Val::Null => false,
            Val::Bool(b) => *b,
            Val::Num(n) => *n != 0.0 && !n.is_nan(),
            Val::Str(s) => !s.is_empty(),
            Val::Other => true,
        }
    }

    fn str(&self) -> Option<&str> {
        match self {
            Val::Str(s) => Some(s),
            _ => None,
        }
    }
}

type Attrs = Vec<(&'static str, Val)>;

fn attr<'a>(attrs: &'a Attrs, name: &str) -> &'a Val {
    attrs
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
        .unwrap_or(&Val::Null)
}

/// Node and mark specs of the editor schema: name and attribute defaults.
fn node_spec(name: &str) -> Option<(&'static str, Attrs)> {
    let s = |v: &str| Val::Str(v.into());
    Some(match name {
        "doc" => ("doc", vec![]),
        "paragraph" => ("paragraph", vec![]),
        "heading" => ("heading", vec![("id", s("")), ("level", Val::Num(1.0))]),
        "hardbreak" => ("hardbreak", vec![("isInline", Val::Bool(false))]),
        "blockquote" => ("blockquote", vec![]),
        "code_block" => ("code_block", vec![("language", s(""))]),
        "hr" => ("hr", vec![]),
        "image" => (
            "image",
            vec![("src", s("")), ("alt", s("")), ("title", s(""))],
        ),
        "bullet_list" => ("bullet_list", vec![("spread", Val::Bool(false))]),
        "ordered_list" => (
            "ordered_list",
            vec![("order", Val::Num(1.0)), ("spread", Val::Bool(false))],
        ),
        "list_item" => (
            "list_item",
            vec![
                ("label", s("•")),
                ("listType", s("bullet")),
                ("spread", Val::Bool(true)),
                ("checked", Val::Null),
            ],
        ),
        "html" => ("html", vec![("value", s(""))]),
        "table" => ("table", vec![]),
        "table_header_row" => ("table_header_row", vec![]),
        "table_row" => ("table_row", vec![]),
        "table_header" | "table_cell" => (
            if name == "table_header" {
                "table_header"
            } else {
                "table_cell"
            },
            vec![
                ("colspan", Val::Num(1.0)),
                ("rowspan", Val::Num(1.0)),
                ("colwidth", Val::Null),
                ("alignment", s("left")),
            ],
        ),
        "footnote_definition" => ("footnote_definition", vec![("label", s(""))]),
        "footnote_reference" => ("footnote_reference", vec![("label", s(""))]),
        "image-block" => (
            "image-block",
            vec![("src", s("")), ("caption", s("")), ("ratio", Val::Num(1.0))],
        ),
        "math_inline" => ("math_inline", vec![("value", s(""))]),
        _ => return None,
    })
}

/// Mark name, rank in the schema, serializer priority and attributes.
fn mark_spec(name: &str) -> Option<(&'static str, u8, u8, Attrs)> {
    let s = |v: &str| Val::Str(v.into());
    Some(match name {
        "emphasis" => ("emphasis", 0, 50, vec![("marker", s("*"))]),
        "strong" => ("strong", 1, 50, vec![("marker", s("*"))]),
        "inlineCode" => ("inlineCode", 2, 100, vec![]),
        "link" => (
            "link",
            3,
            50,
            vec![("href", Val::Null), ("title", Val::Null)],
        ),
        "strike_through" => ("strike_through", 4, 50, vec![]),
        _ => return None,
    })
}

/// Nodes whose content is inline: the only places text may stand.
fn holds_inline(name: &str) -> bool {
    matches!(name, "paragraph" | "heading" | "code_block")
}

#[derive(Clone, Debug, PartialEq)]
struct PMark {
    name: &'static str,
    rank: u8,
    priority: u8,
    attrs: Attrs,
}

#[derive(Clone, Debug)]
struct PNode {
    name: &'static str,
    attrs: Attrs,
    content: Vec<PNode>,
    text: Option<String>,
    marks: Vec<PMark>,
}

impl PNode {
    fn element(name: &'static str, attrs: Attrs, content: Vec<PNode>) -> Self {
        PNode {
            name,
            attrs,
            content,
            text: None,
            marks: Vec::new(),
        }
    }

    fn is_text(&self) -> bool {
        self.text.is_some()
    }
}

/// Fills attributes the way ProseMirror's `computeAttrs` does: the spec's
/// attributes, given value or default. A given attribute the spec lacks makes
/// the content unknown.
fn compute_attrs(spec: Attrs, given: impl Iterator<Item = (String, Val)>) -> Option<Attrs> {
    let mut attrs = spec;
    for (key, value) in given {
        let slot = attrs.iter_mut().find(|(name, _)| *name == key)?;
        if value != Val::Null {
            slot.1 = value;
        }
    }
    Some(attrs)
}

fn read_element<T: ReadTxn>(txn: &T, element: &yrs::XmlElementRef) -> Option<PNode> {
    let (name, spec) = node_spec(element.tag())?;
    if name == "doc" || name == "text" {
        return None;
    }
    let given: Vec<(String, Val)> = element
        .attributes(txn)
        // y-prosemirror's own, on snapshot renders.
        .filter(|(key, _)| *key != "ychange")
        .map(|(key, value)| {
            let value = match value {
                Out::Any(any) => Val::from_any(&any),
                _ => Val::Other,
            };
            (key.to_string(), value)
        })
        .collect();
    let attrs = compute_attrs(spec, given.into_iter())?;
    let mut content = Vec::new();
    let mut visited = 0;
    for child in element.children(txn) {
        visited += 1;
        match child {
            XmlOut::Element(child) => content.push(read_element(txn, &child)?),
            XmlOut::Text(text) => {
                if !holds_inline(name) {
                    return None;
                }
                for diff in text.diff(txn, YChange::identity) {
                    let Out::Any(Any::String(insert)) = diff.insert else {
                        return None;
                    };
                    let mut marks = Vec::new();
                    for (key, value) in diff.attributes.iter().flat_map(|a| a.iter()) {
                        if key.as_ref() == "ychange" {
                            continue;
                        }
                        let (mark, rank, priority, spec) = mark_spec(unhashed(key))?;
                        let given: Vec<(String, Val)> = match value {
                            Any::Map(map) => map
                                .iter()
                                .map(|(k, v)| (k.clone(), Val::from_any(v)))
                                .collect(),
                            // Its indexes would be attributes the mark lacks.
                            Any::Array(items) if !items.is_empty() => return None,
                            _ => Vec::new(),
                        };
                        marks.push(PMark {
                            name: mark,
                            rank,
                            priority,
                            attrs: compute_attrs(spec, given.into_iter())?,
                        });
                    }
                    marks.sort_by_key(|m| m.rank);
                    if marks.windows(2).any(|pair| pair[0].name == pair[1].name) {
                        return None;
                    }
                    content.push(PNode {
                        name: "text",
                        attrs: Vec::new(),
                        content: Vec::new(),
                        text: Some(insert.to_string()),
                        marks,
                    });
                }
            }
            XmlOut::Fragment(_) => return None,
        }
    }
    if visited != element.len(txn) as usize {
        return None;
    }
    let content = merge_text(content);
    if !holds_inline(name) && content.iter().any(|node| !is_block(node.name)) {
        return None;
    }
    if holds_inline(name) && content.iter().any(|node| is_block(node.name)) {
        return None;
    }
    Some(PNode::element(name, attrs, content))
}

/// y-prosemirror names a mark that may overlap itself `name--<hash>`.
fn unhashed(key: &str) -> &str {
    static HASHED: OnceLock<Regex> = OnceLock::new();
    let hashed = HASHED.get_or_init(|| Regex::new(r"^(.*)--[a-zA-Z0-9+/=]{8}$").unwrap());
    hashed
        .captures(key)
        .and_then(|c| c.get(1))
        .map_or(key, |m| m.as_str())
}

fn is_block(name: &str) -> bool {
    !matches!(
        name,
        "text" | "hardbreak" | "image" | "html" | "footnote_reference" | "math_inline"
    )
}

/// `Fragment.fromArray`: adjacent text nodes with the same marks are one.
fn merge_text(nodes: Vec<PNode>) -> Vec<PNode> {
    let mut out: Vec<PNode> = Vec::with_capacity(nodes.len());
    for node in nodes {
        if let (Some(last), Some(text)) = (out.last_mut(), node.text.as_ref()) {
            if last.is_text() && last.marks == node.marks {
                last.text.as_mut().unwrap().push_str(text);
                continue;
            }
        }
        out.push(node);
    }
    out
}

// --- mdast from ProseMirror (Milkdown's SerializerState) --------------------

#[derive(Clone, Debug, PartialEq)]
enum Prop {
    Bool(bool),
    Num(f64),
    Str(String),
    Null,
    Align(Vec<Val>),
}

#[derive(Clone, Debug)]
struct Md {
    ty: &'static str,
    props: Vec<(&'static str, Prop)>,
    children: Option<Vec<Md>>,
    value: Option<String>,
}

impl Md {
    fn prop(&self, name: &str) -> Option<&Prop> {
        self.props
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
    }
    fn is_mark(&self) -> bool {
        self.prop("isMark") == Some(&Prop::Bool(true))
    }
    fn kids(&self) -> &[Md] {
        self.children.as_deref().unwrap_or(&[])
    }
    fn str_prop(&self, name: &str) -> Option<&str> {
        match self.prop(name) {
            Some(Prop::Str(s)) => Some(s),
            _ => None,
        }
    }
}

fn prop_of(value: &Val) -> Option<Prop> {
    Some(match value {
        Val::Null => Prop::Null,
        Val::Bool(b) => Prop::Bool(*b),
        Val::Num(n) => Prop::Num(*n),
        Val::Str(s) => Prop::Str(s.clone()),
        Val::Other => return None,
    })
}

struct Elem {
    ty: &'static str,
    children: Option<Vec<Md>>,
    value: Option<String>,
    props: Vec<(&'static str, Prop)>,
}

struct OpenMark {
    mark: PMark,
    spanning: bool,
}

struct SerState {
    stack: Vec<Elem>,
    open_marks: Vec<OpenMark>,
}

fn to_mdast(doc: &PNode) -> Option<Md> {
    let mut state = SerState {
        stack: Vec::new(),
        open_marks: Vec::new(),
    };
    state.run_node(doc, None)?;
    let mut root = None;
    while !state.stack.is_empty() {
        root = Some(state.close_node_and_push(false));
    }
    root
}

fn js_is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

impl SerState {
    fn top_push(&mut self, node: Md) {
        if let Some(top) = self.stack.last_mut() {
            top.children.get_or_insert_with(Vec::new).push(node);
        }
    }

    fn open_node(
        &mut self,
        ty: &'static str,
        value: Option<String>,
        props: Vec<(&'static str, Prop)>,
    ) {
        self.stack.push(Elem {
            ty,
            children: None,
            value,
            props,
        });
    }

    fn add_node(
        &mut self,
        ty: &'static str,
        children: Option<Vec<Md>>,
        value: Option<String>,
        props: Vec<(&'static str, Prop)>,
    ) -> Md {
        let node = Md {
            ty,
            props,
            children,
            value: value.filter(|v| !v.is_empty()),
        };
        let node = maybe_merge_children(node);
        self.top_push(node.clone());
        node
    }

    fn close_node(&mut self) {
        self.close_node_and_push(false);
    }

    fn close_node_and_push(&mut self, trim: bool) -> Md {
        let mut element = self.stack.pop().expect("serializer stack");
        if !trim {
            return self.add_node(element.ty, element.children, element.value, element.props);
        }
        let mut start_spaces = String::new();
        let mut end_spaces = String::new();
        if let Some(children) = element.children.as_mut() {
            if let Some(last) = children.last_mut() {
                if last.ty == "text" {
                    let text = last.value.clone().unwrap_or_default();
                    if text.ends_with(' ') {
                        let trimmed = text.trim_end_matches(js_is_space).to_string();
                        end_spaces = text[trimmed.len()..].to_string();
                        last.value = Some(trimmed);
                    }
                }
            }
            if let Some(first) = children.first_mut() {
                if first.ty == "text" {
                    let text = first.value.clone().unwrap_or_default();
                    if text.starts_with(' ') {
                        let trimmed = text.trim_start_matches(js_is_space).to_string();
                        start_spaces = text[..text.len() - trimmed.len()].to_string();
                        first.value = Some(trimmed);
                    }
                }
            }
        }
        if !start_spaces.is_empty() {
            self.add_node("text", None, Some(start_spaces), Vec::new());
        }
        let result = self.add_node(element.ty, element.children, element.value, element.props);
        if !end_spaces.is_empty() {
            self.add_node("text", None, Some(end_spaces), Vec::new());
        }
        result
    }

    fn order_marks(&self, marks: &[PMark]) -> Vec<PMark> {
        let mut rest: Vec<PMark> = marks.to_vec();
        rest.sort_by_key(|m| m.priority);
        let mut continuing = Vec::new();
        for open in &self.open_marks {
            if let Some(index) = rest.iter().position(|m| *m == open.mark) {
                continuing.push(rest.remove(index));
            }
        }
        continuing.extend(rest);
        continuing
    }

    fn close_ended_marks(&mut self, next: Option<&PNode>) {
        let mut keep = 0;
        while keep < self.open_marks.len() {
            let open = &self.open_marks[keep];
            if open.spanning && next.is_some_and(|n| n.marks.contains(&open.mark)) {
                keep += 1;
            } else {
                break;
            }
        }
        let mut i = self.open_marks.len();
        while i > keep {
            i -= 1;
            let mark = self.open_marks[i].mark.clone();
            self.close_mark(&mark);
        }
    }

    fn close_mark(&mut self, mark: &PMark) {
        let Some(index) = self.open_marks.iter().rposition(|m| m.mark == *mark) else {
            return;
        };
        self.open_marks.remove(index);
        self.close_node_and_push(true);
    }

    fn with_mark(
        &mut self,
        mark: &PMark,
        ty: &'static str,
        value: Option<String>,
        mut props: Vec<(&'static str, Prop)>,
    ) {
        if self.open_marks.iter().any(|m| m.mark == *mark) {
            return;
        }
        self.open_marks.push(OpenMark {
            mark: mark.clone(),
            spanning: value.is_none(),
        });
        props.push(("isMark", Prop::Bool(true)));
        self.open_node(ty, value, props);
    }

    fn next(&mut self, nodes: &[PNode]) -> Option<()> {
        for (i, node) in nodes.iter().enumerate() {
            self.run_node(node, nodes.get(i + 1))?;
        }
        Some(())
    }

    fn run_node(&mut self, node: &PNode, next: Option<&PNode>) -> Option<()> {
        let marks = self.order_marks(&node.marks);
        let mut prevented = false;
        for mark in &marks {
            if self.run_mark(mark, node)? {
                prevented = true;
                break;
            }
        }
        if !prevented {
            self.run_prose_node(node)?;
        }
        self.close_ended_marks(next);
        Some(())
    }

    /// The mark runners. True when the mark took the node's content.
    fn run_mark(&mut self, mark: &PMark, node: &PNode) -> Option<bool> {
        match mark.name {
            "emphasis" | "strong" => {
                let marker = prop_of(attr(&mark.attrs, "marker"))?;
                self.with_mark(mark, mark.name, None, vec![("marker", marker)]);
                Some(false)
            }
            "link" => {
                let title = prop_of(attr(&mark.attrs, "title"))?;
                let url = prop_of(attr(&mark.attrs, "href"))?;
                self.with_mark(mark, "link", None, vec![("title", title), ("url", url)]);
                Some(false)
            }
            "strike_through" => {
                self.with_mark(mark, "delete", None, vec![]);
                Some(false)
            }
            "inlineCode" => {
                let text = node.text.clone().unwrap_or_default();
                self.with_mark(mark, "inlineCode", Some(text), vec![]);
                Some(true)
            }
            _ => None,
        }
    }

    fn serialize_text(&mut self, node: &PNode) -> Option<()> {
        match node.content.last() {
            Some(last) if last.name == "hardbreak" => {
                let len = node.content.len();
                self.next(&node.content[..len - 1])
            }
            _ => self.next(&node.content),
        }
    }

    fn run_prose_node(&mut self, node: &PNode) -> Option<()> {
        let a = |name: &str| attr(&node.attrs, name);
        match node.name {
            "doc" => {
                self.open_node("root", None, vec![]);
                self.next(&node.content)?;
            }
            "paragraph" => {
                self.open_node("paragraph", None, vec![]);
                self.serialize_text(node)?;
                self.close_node();
            }
            "heading" => {
                self.open_node("heading", None, vec![("depth", prop_of(a("level"))?)]);
                self.serialize_text(node)?;
                self.close_node();
            }
            "hardbreak" => {
                if a("isInline").truthy() {
                    self.add_node("text", None, Some("\n".into()), vec![]);
                } else {
                    self.add_node("break", None, None, vec![]);
                }
            }
            "blockquote" => {
                self.open_node("blockquote", None, vec![]);
                self.next(&node.content)?;
                self.close_node();
            }
            "code_block" => {
                let language = match a("language") {
                    Val::Null => String::new(),
                    Val::Str(s) => s.clone(),
                    _ => return None,
                };
                let text = node
                    .content
                    .first()
                    .and_then(|n| n.text.clone())
                    .unwrap_or_default();
                if language.to_lowercase() == "latex" {
                    self.add_node("math", None, Some(text), vec![]);
                } else {
                    self.add_node(
                        "code",
                        None,
                        Some(text),
                        vec![("lang", Prop::Str(language))],
                    );
                }
            }
            "hr" => {
                self.add_node("thematicBreak", None, None, vec![]);
            }
            "image" => {
                self.add_node(
                    "image",
                    None,
                    None,
                    vec![
                        ("title", prop_of(a("title"))?),
                        ("url", prop_of(a("src"))?),
                        ("alt", prop_of(a("alt"))?),
                    ],
                );
            }
            "bullet_list" => {
                self.open_node(
                    "list",
                    None,
                    vec![
                        ("ordered", Prop::Bool(false)),
                        ("spread", prop_of(a("spread"))?),
                    ],
                );
                self.next(&node.content)?;
                self.close_node();
            }
            "ordered_list" => {
                let start = match a("order") {
                    Val::Null => Prop::Num(1.0),
                    other => prop_of(other)?,
                };
                self.open_node(
                    "list",
                    None,
                    vec![
                        ("ordered", Prop::Bool(true)),
                        ("start", start),
                        ("spread", prop_of(a("spread"))?),
                    ],
                );
                self.next(&node.content)?;
                self.close_node();
            }
            "list_item" => {
                if *a("checked") == Val::Null {
                    self.open_node("listItem", None, vec![("spread", prop_of(a("spread"))?)]);
                } else {
                    self.open_node(
                        "listItem",
                        None,
                        vec![
                            ("label", prop_of(a("label"))?),
                            ("listType", prop_of(a("listType"))?),
                            ("spread", prop_of(a("spread"))?),
                            ("checked", prop_of(a("checked"))?),
                        ],
                    );
                }
                self.next(&node.content)?;
                self.close_node();
            }
            "html" => {
                let value = a("value").str()?.to_string();
                self.add_node("html", None, Some(value), vec![]);
            }
            "text" => {
                self.add_node("text", None, node.text.clone(), vec![]);
            }
            "table" => {
                let Some(first) = node.content.first() else {
                    return Some(());
                };
                let align = first
                    .content
                    .iter()
                    .map(|cell| attr(&cell.attrs, "alignment").clone())
                    .collect();
                self.open_node("table", None, vec![("align", Prop::Align(align))]);
                self.next(&node.content)?;
                self.close_node();
            }
            "table_header_row" | "table_row" => {
                if node.content.is_empty() {
                    return Some(());
                }
                let props = if node.name == "table_header_row" {
                    vec![("isHeader", Prop::Bool(true))]
                } else {
                    vec![]
                };
                self.open_node("tableRow", None, props);
                self.next(&node.content)?;
                self.close_node();
            }
            "table_header" | "table_cell" => {
                self.open_node("tableCell", None, vec![]);
                self.next(&node.content)?;
                self.close_node();
            }
            "footnote_definition" => {
                let label = prop_of(a("label"))?;
                self.open_node(
                    "footnoteDefinition",
                    None,
                    vec![("label", label.clone()), ("identifier", label)],
                );
                self.next(&node.content)?;
                self.close_node();
            }
            "footnote_reference" => {
                let label = prop_of(a("label"))?;
                self.add_node(
                    "footnoteReference",
                    None,
                    None,
                    vec![("label", label.clone()), ("identifier", label)],
                );
            }
            "image-block" => {
                self.open_node("paragraph", None, vec![]);
                self.add_node(
                    "image",
                    None,
                    None,
                    vec![
                        ("title", prop_of(a("caption"))?),
                        ("url", prop_of(a("src"))?),
                        ("alt", Prop::Str(to_fixed_2(parse_float(a("ratio"))))),
                    ],
                );
                self.close_node();
            }
            "math_inline" => {
                let value = a("value").str()?.to_string();
                self.add_node("inlineMath", None, Some(value), vec![]);
            }
            _ => return None,
        }
        Some(())
    }
}

fn maybe_merge_children(mut node: Md) -> Md {
    let Some(children) = node.children.take() else {
        return node;
    };
    let mut out: Vec<Md> = Vec::with_capacity(children.len());
    for child in children {
        let mergeable = out.last().is_some_and(|last| {
            last.is_mark()
                && child.is_mark()
                && child.ty == last.ty
                && child.children.is_some()
                && last.children.is_some()
                && child.props == last.props
                && child.value == last.value
        });
        if !mergeable {
            out.push(child);
            continue;
        }
        let prev = out.pop().expect("checked above");
        let mut kids = prev.children.clone().unwrap_or_default();
        kids.extend(child.children.unwrap_or_default());
        out.push(maybe_merge_children(Md {
            children: Some(kids),
            ..prev
        }));
    }
    node.children = Some(out);
    node
}

/// `Number.parseFloat(value)` for the values an attribute can hold.
fn parse_float(value: &Val) -> f64 {
    match value {
        Val::Num(n) => *n,
        Val::Str(s) => {
            let s = s.trim_start_matches(js_is_space);
            static FLOAT: OnceLock<Regex> = OnceLock::new();
            let re = FLOAT.get_or_init(|| {
                Regex::new(r"^[+-]?(Infinity|([0-9]+\.?[0-9]*|\.[0-9]+)([eE][+-]?[0-9]+)?)")
                    .unwrap()
            });
            match re.find(s) {
                Some(m) if m.as_str().ends_with("Infinity") => {
                    if m.as_str().starts_with('-') {
                        f64::NEG_INFINITY
                    } else {
                        f64::INFINITY
                    }
                }
                Some(m) => m.as_str().parse().unwrap_or(f64::NAN),
                None => f64::NAN,
            }
        }
        Val::Bool(_) | Val::Null | Val::Other => f64::NAN,
    }
}

/// `Number.prototype.toFixed(2)`: ties go up, unlike Rust's formatting.
fn to_fixed_2(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    if x.abs() >= 1e21 {
        return js_number(x);
    }
    let scaled = x * 100.0;
    // An exact tie only when the product lost nothing.
    if scaled.fract().abs() == 0.5 && x.mul_add(100.0, -scaled) == 0.0 {
        let n = if x >= 0.0 {
            scaled.ceil()
        } else {
            scaled.floor()
        };
        return format!("{:.2}", n / 100.0);
    }
    if x == 0.0 {
        // -0 is not below zero for `toFixed`.
        return "0.00".into();
    }
    format!("{x:.2}")
}

/// JavaScript's number to string, for the integers list numbers are.
fn js_number(x: f64) -> String {
    if x.abs() >= 1e21 {
        return format!("{x:e}").replacen("e", "e+", 1);
    }
    if x.fract() == 0.0 {
        format!("{}", x as i128)
    } else {
        format!("{x}")
    }
}

// --- Markdown from mdast (mdast-util-to-markdown 2.1 with extensions) -------

struct Pattern {
    character: char,
    at_break: bool,
    has_before: bool,
    has_after: bool,
    in_construct: &'static [&'static str],
    not_in_construct: &'static [&'static str],
    re: Regex,
}

const FULL_PHRASING_SPANS: &[&str] = &[
    "autolink",
    "destinationLiteral",
    "destinationRaw",
    "reference",
    "titleQuote",
    "titleApostrophe",
];
const AUTOLINK_LITERAL_NOT: &[&str] = &["autolink", "link", "image", "label"];
const PHRASING: &[&str] = &["phrasing"];

fn pattern(
    character: char,
    at_break: bool,
    before: Option<&str>,
    after: Option<&str>,
    in_construct: &'static [&'static str],
    not_in_construct: &'static [&'static str],
) -> Pattern {
    let prefix = format!(
        "{}{}",
        if at_break { "[\\r\\n][\\t ]*" } else { "" },
        before.map(|b| format!("(?:{b})")).unwrap_or_default()
    );
    let source = format!(
        "{}{}{}",
        if prefix.is_empty() {
            String::new()
        } else {
            format!("({prefix})")
        },
        regex::escape(&character.to_string()),
        after.map(|a| format!("(?:{a})")).unwrap_or_default()
    );
    Pattern {
        character,
        at_break,
        has_before: before.is_some() || at_break,
        has_after: after.is_some(),
        in_construct,
        not_in_construct,
        re: Regex::new(&source).unwrap(),
    }
}

/// The unsafe patterns in the order the serializer collects them: its own,
/// then GFM's (autolink literal, footnote, strikethrough, table, task list),
/// then math's.
fn patterns() -> &'static [Pattern] {
    static PATTERNS: OnceLock<Vec<Pattern>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        const NONE: &[&str] = &[];
        let fenced_lang: &'static [&'static str] =
            &["codeFencedLangGraveAccent", "codeFencedLangTilde"];
        let eol_constructs: &'static [&'static str] = &[
            "codeFencedLangGraveAccent",
            "codeFencedLangTilde",
            "codeFencedMetaGraveAccent",
            "codeFencedMetaTilde",
            "destinationLiteral",
            "headingAtx",
        ];
        let p = pattern;
        vec![
            p('\t', false, None, Some("[\\r\\n]"), PHRASING, NONE),
            p('\t', false, Some("[\\r\\n]"), None, PHRASING, NONE),
            p('\t', false, None, None, fenced_lang, NONE),
            p('\r', false, None, None, eol_constructs, NONE),
            p('\n', false, None, None, eol_constructs, NONE),
            p(' ', false, None, Some("[\\r\\n]"), PHRASING, NONE),
            p(' ', false, Some("[\\r\\n]"), None, PHRASING, NONE),
            p(' ', false, None, None, fenced_lang, NONE),
            p('!', false, None, Some("\\["), PHRASING, FULL_PHRASING_SPANS),
            p('"', false, None, None, &["titleQuote"], NONE),
            p('#', true, None, None, NONE, NONE),
            p(
                '#',
                false,
                None,
                Some("(?:[\r\n]|$)"),
                &["headingAtx"],
                NONE,
            ),
            p('&', false, None, Some("[#A-Za-z]"), PHRASING, NONE),
            p('\'', false, None, None, &["titleApostrophe"], NONE),
            p('(', false, None, None, &["destinationRaw"], NONE),
            p('(', false, Some("\\]"), None, PHRASING, FULL_PHRASING_SPANS),
            p(')', true, Some("[0-9]+"), None, NONE, NONE),
            p(')', false, None, None, &["destinationRaw"], NONE),
            p('*', true, None, Some("(?:[ \t\r\n*])"), NONE, NONE),
            p('*', false, None, None, PHRASING, FULL_PHRASING_SPANS),
            p('+', true, None, Some("(?:[ \t\r\n])"), NONE, NONE),
            p('-', true, None, Some("(?:[ \t\r\n-])"), NONE, NONE),
            p(
                '.',
                true,
                Some("[0-9]+"),
                Some("(?:[ \t\r\n]|$)"),
                NONE,
                NONE,
            ),
            p('<', true, None, Some("[!/?A-Za-z]"), NONE, NONE),
            p(
                '<',
                false,
                None,
                Some("[!/?A-Za-z]"),
                PHRASING,
                FULL_PHRASING_SPANS,
            ),
            p('<', false, None, None, &["destinationLiteral"], NONE),
            p('=', true, None, None, NONE, NONE),
            p('>', true, None, None, NONE, NONE),
            p('>', false, None, None, &["destinationLiteral"], NONE),
            p('[', true, None, None, NONE, NONE),
            p('[', false, None, None, PHRASING, FULL_PHRASING_SPANS),
            p('[', false, None, None, &["label", "reference"], NONE),
            p('\\', false, None, Some("[\\r\\n]"), PHRASING, NONE),
            p(']', false, None, None, &["label", "reference"], NONE),
            p('_', true, None, None, NONE, NONE),
            p('_', false, None, None, PHRASING, FULL_PHRASING_SPANS),
            p('`', true, None, None, NONE, NONE),
            p(
                '`',
                false,
                None,
                None,
                &["codeFencedLangGraveAccent", "codeFencedMetaGraveAccent"],
                NONE,
            ),
            p('`', false, None, None, PHRASING, FULL_PHRASING_SPANS),
            p('~', true, None, None, NONE, NONE),
            // GFM autolink literal
            p(
                '@',
                false,
                Some("[+\\-.0-9A-Za-z_]"),
                Some("[\\-.0-9A-Za-z_]"),
                PHRASING,
                AUTOLINK_LITERAL_NOT,
            ),
            p(
                '.',
                false,
                Some("[Ww]"),
                Some("[\\-.0-9A-Za-z_]"),
                PHRASING,
                AUTOLINK_LITERAL_NOT,
            ),
            p(
                ':',
                false,
                Some("[ps]"),
                Some("\\/"),
                PHRASING,
                AUTOLINK_LITERAL_NOT,
            ),
            // GFM footnote
            p(
                '[',
                false,
                None,
                None,
                &["label", "phrasing", "reference"],
                NONE,
            ),
            // GFM strikethrough
            p('~', false, None, None, PHRASING, FULL_PHRASING_SPANS),
            // GFM table
            p('\r', false, None, None, &["tableCell"], NONE),
            p('\n', false, None, None, &["tableCell"], NONE),
            p('|', true, None, Some("[\t :-]"), NONE, NONE),
            p('|', false, None, None, &["tableCell"], NONE),
            p(':', true, None, Some("-"), NONE, NONE),
            p('-', true, None, Some("[:|-]"), NONE, NONE),
            // GFM task list item
            p('-', true, None, Some("[:|-]"), NONE, NONE),
            // math
            p('\r', false, None, None, &["mathFlowMeta"], NONE),
            p('\n', false, None, None, &["mathFlowMeta"], NONE),
            Pattern {
                // `after: single ? undefined : '\\$'`: the key exists, so
                // `'after' in pattern` holds although nothing follows.
                has_after: true,
                ..p('$', false, None, None, PHRASING, NONE)
            },
            p('$', false, None, None, &["mathFlowMeta"], NONE),
            p('$', true, None, Some("\\$"), NONE, NONE),
        ]
    })
}

#[derive(Clone)]
struct Info {
    before: String,
    after: String,
}

struct Writer {
    stack: Vec<&'static str>,
    index_stack: Vec<i64>,
    bullet_current: Option<String>,
    bullet_last_used: Option<String>,
}

fn encode_char_ref(c: char) -> String {
    let mut buf = [0u16; 2];
    let unit = c.encode_utf16(&mut buf)[0];
    format!("&#x{:X};", unit)
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn is_ascii_punct(c: char) -> bool {
    c.is_ascii_punctuation()
}

fn first_char(s: &str) -> String {
    s.chars().next().map(String::from).unwrap_or_default()
}

fn last_char(s: &str) -> String {
    s.chars().last().map(String::from).unwrap_or_default()
}

fn indent_lines(value: &str, map: impl Fn(&str, usize, bool) -> String) -> String {
    let mut result = String::new();
    let mut line = 0;
    let mut start = 0;
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let eol_len = match bytes[i] {
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => 2,
            b'\r' | b'\n' => 1,
            _ => 0,
        };
        if eol_len > 0 {
            let piece = &value[start..i];
            result.push_str(&map(piece, line, piece.is_empty()));
            result.push_str(&value[i..i + eol_len]);
            i += eol_len;
            start = i;
            line += 1;
        } else {
            i += 1;
        }
    }
    let piece = &value[start..];
    result.push_str(&map(piece, line, piece.is_empty()));
    result
}

fn longest_streak(value: &str, c: char) -> usize {
    let mut best = 0;
    let mut run = 0;
    for ch in value.chars() {
        if ch == c {
            run += 1;
            best = best.max(run);
        } else {
            run = 0;
        }
    }
    best
}

/// Whether `value` holds a run of exactly `n` `c`s.
fn has_run(value: &str, c: char, n: usize) -> bool {
    let mut run = 0;
    for ch in value.chars() {
        if ch == c {
            run += 1;
        } else {
            if run == n {
                return true;
            }
            run = 0;
        }
    }
    run == n
}

fn md_to_string(node: &Md) -> String {
    if let Some(value) = &node.value {
        return value.clone();
    }
    if node.ty == "text" {
        return String::new();
    }
    if let Some(Prop::Str(alt)) = node.prop("alt") {
        if !alt.is_empty() {
            return alt.clone();
        }
    }
    node.kids().iter().map(md_to_string).collect()
}

fn has_literal_break(node: &Md) -> bool {
    if node.ty == "break" {
        return true;
    }
    if node
        .value
        .as_deref()
        .is_some_and(|v| v.contains('\n') || v.contains('\r'))
    {
        return true;
    }
    node.kids().iter().any(has_literal_break)
}

fn depth_of(node: &Md) -> Option<f64> {
    match node.prop("depth") {
        Some(Prop::Num(n)) => Some(*n),
        Some(Prop::Null) | None => None,
        _ => None,
    }
}

fn format_heading_as_setext(node: &Md) -> bool {
    let depth = depth_of(node);
    let shallow = match depth {
        None => true,
        Some(d) => d == 0.0 || d.is_nan() || d < 3.0,
    };
    shallow && !md_to_string(node).is_empty() && has_literal_break(node)
}

fn is_empty_paragraph(node: &Md) -> bool {
    node.ty == "paragraph" && node.kids().is_empty()
}

impl Writer {
    fn new() -> Self {
        Writer {
            stack: Vec::new(),
            index_stack: Vec::new(),
            bullet_current: None,
            bullet_last_used: None,
        }
    }

    fn write_root(&mut self, root: &Md) -> Option<String> {
        let mut result = self.handle(root, None, &info_of("\n", "\n"))?;
        if !result.is_empty() && !result.ends_with('\n') && !result.ends_with('\r') {
            result.push('\n');
        }
        Some(result)
    }

    fn in_scope(&self, list: &[&str], none: bool) -> bool {
        if list.is_empty() {
            return none;
        }
        list.iter().any(|name| self.stack.contains(name))
    }

    fn pattern_in_scope(&self, p: &Pattern) -> bool {
        self.in_scope(p.in_construct, true) && !self.in_scope(p.not_in_construct, false)
    }

    fn safe(&self, input: &str, before: &str, after: &str, encode: &[char]) -> String {
        let value = format!("{before}{input}{after}");
        let mut positions: Vec<usize> = Vec::new();
        let mut infos: HashMap<usize, (bool, bool)> = HashMap::new();
        for p in patterns() {
            if !self.pattern_in_scope(p) {
                continue;
            }
            for caps in p.re.captures_iter(&value) {
                let m = caps.get(0).unwrap();
                let lead = if p.has_before {
                    caps.get(1).map_or(0, |g| g.len())
                } else {
                    0
                };
                let position = m.start() + lead;
                if let Some(entry) = infos.get_mut(&position) {
                    if entry.0 && !p.has_before {
                        entry.0 = false;
                    }
                    if entry.1 && !p.has_after {
                        entry.1 = false;
                    }
                } else {
                    positions.push(position);
                    infos.insert(position, (p.has_before, p.has_after));
                }
            }
        }
        positions.sort_unstable();
        let mut start = before.len();
        let end = value.len() - after.len();
        let mut result = String::new();
        for (index, &position) in positions.iter().enumerate() {
            if position < start || position >= end {
                continue;
            }
            let info_at = infos[&position];
            let next_adjacent = position + 1 < end
                && positions.get(index + 1) == Some(&(position + 1))
                && info_at.1
                && {
                    let next = infos[&(position + 1)];
                    !next.0 && !next.1
                };
            let prev_adjacent = index > 0 && positions[index - 1] + 1 == position && info_at.0 && {
                let prev = infos[&(position - 1)];
                !prev.0 && !prev.1
            };
            if next_adjacent || prev_adjacent {
                continue;
            }
            if start != position {
                result.push_str(&escape_backslashes(&value[start..position], "\\"));
            }
            start = position;
            let c = value[position..].chars().next().unwrap();
            if is_ascii_punct(c) && !encode.contains(&c) {
                result.push('\\');
            } else {
                result.push_str(&encode_char_ref(c));
                start += c.len_utf8();
            }
        }
        result.push_str(&escape_backslashes(&value[start..end], after));
        result
    }

    fn handle(&mut self, node: &Md, parent: Option<&Md>, info: &Info) -> Option<String> {
        match node.ty {
            "root" => {
                if node.kids().iter().any(|k| is_phrasing(k.ty)) {
                    return None;
                }
                self.container_flow(node)
            }
            "paragraph" => {
                self.stack.push("paragraph");
                self.stack.push("phrasing");
                let value = self.container_phrasing(node, info);
                self.stack.pop();
                self.stack.pop();
                value
            }
            "heading" => self.heading(node),
            "text" => {
                let value = node.value.clone().unwrap_or_default();
                let raw = !value.is_empty()
                    && value.chars().last().is_some_and(js_is_space)
                    && !value.contains(['*', '_', '\\']);
                if raw {
                    Some(value)
                } else {
                    Some(self.safe(&value, &info.before, &info.after, &[]))
                }
            }
            "strong" | "emphasis" => {
                let marker = match node.prop("marker") {
                    Some(Prop::Str(m)) if !m.is_empty() => m.clone(),
                    Some(Prop::Str(_)) | Some(Prop::Null) | None => "*".into(),
                    _ => return None,
                };
                let open = if node.ty == "strong" {
                    marker.repeat(2)
                } else {
                    marker.clone()
                };
                self.stack.push(node.ty);
                let inner = self.container_phrasing(
                    node,
                    &Info {
                        before: open.clone(),
                        after: marker.clone(),
                    },
                );
                self.stack.pop();
                Some(format!("{open}{}{open}", inner?))
            }
            "delete" => {
                self.stack.push("strikethrough");
                let inner = self.container_phrasing(node, &info_of("~~", "~"));
                self.stack.pop();
                Some(format!("~~{}~~", inner?))
            }
            "inlineCode" => {
                let mut value = self.inline_code(node.value.as_deref().unwrap_or(""), '`');
                if self.stack.contains(&"tableCell") {
                    value = value.replace('|', "\\|");
                }
                Some(value)
            }
            "inlineMath" => Some(self.inline_code(node.value.as_deref().unwrap_or(""), '$')),
            "link" => self.link(node),
            "image" => self.image(node),
            "break" => {
                let in_scope = patterns()
                    .iter()
                    .any(|p| p.character == '\n' && self.pattern_in_scope(p));
                if in_scope {
                    let spaced = info.before.contains([' ', '\t']);
                    Some(if spaced { String::new() } else { " ".into() })
                } else {
                    Some("\\\n".into())
                }
            }
            "html" => Some(node.value.clone().unwrap_or_default()),
            "code" => self.code(node),
            "math" => {
                let raw = node.value.clone().unwrap_or_default();
                let sequence = "$".repeat((longest_streak(&raw, '$') + 1).max(2));
                let mut value = sequence.clone();
                value.push('\n');
                if !raw.is_empty() {
                    value.push_str(&raw);
                    value.push('\n');
                }
                value.push_str(&sequence);
                Some(value)
            }
            "blockquote" => self.blockquote(node),
            "list" => self.list(node),
            "listItem" => self.list_item(node, parent?),
            "thematicBreak" => Some("---".into()),
            "table" => self.table(node),
            "footnoteDefinition" => {
                let label = association_id(node);
                let mut value = String::from("[^");
                self.stack.push("footnoteDefinition");
                self.stack.push("label");
                value.push_str(&self.safe(&label, &value.clone(), "]", &[]));
                self.stack.pop();
                value.push_str("]:");
                if !node.kids().is_empty() {
                    let flow = self.container_flow(node);
                    let Some(flow) = flow else {
                        self.stack.pop();
                        return None;
                    };
                    value.push(' ');
                    value.push_str(&indent_lines(&flow, |line, index, blank| {
                        if index == 0 || blank {
                            line.to_string()
                        } else {
                            format!("    {line}")
                        }
                    }));
                }
                self.stack.pop();
                Some(value)
            }
            "footnoteReference" => {
                let label = association_id(node);
                self.stack.push("footnoteReference");
                self.stack.push("reference");
                let safe = self.safe(&label, "[^", "]", &[]);
                self.stack.pop();
                self.stack.pop();
                Some(format!("[^{safe}]"))
            }
            _ => None,
        }
    }

    /// What `containerPhrasing` takes as the next node's first character.
    fn peek(&mut self, node: &Md, parent: &Md) -> Option<String> {
        Some(match node.ty {
            "html" => "<".into(),
            "image" => "!".into(),
            "inlineMath" => "$".into(),
            "delete" => "~".into(),
            "link" => {
                if self.format_link_as_autolink(node) {
                    "<".into()
                } else {
                    "[".into()
                }
            }
            _ => first_char(&self.handle(node, Some(parent), &info_of("", ""))?),
        })
    }

    fn container_phrasing(&mut self, parent: &Md, info: &Info) -> Option<String> {
        let children = parent.kids();
        let mut results: Vec<String> = Vec::new();
        let mut before = info.before.clone();
        self.index_stack.push(-1);
        for (index, child) in children.iter().enumerate() {
            *self.index_stack.last_mut().unwrap() = index as i64;
            let after = match children.get(index + 1) {
                Some(next) => match self.peek(next, parent) {
                    Some(p) => p,
                    None => {
                        self.index_stack.pop();
                        return None;
                    }
                },
                None => info.after.clone(),
            };
            if !results.is_empty() && (before == "\r" || before == "\n") && child.ty == "html" {
                let last = results.last_mut().unwrap();
                if last.ends_with("\r\n") {
                    last.truncate(last.len() - 2);
                    last.push(' ');
                } else if last.ends_with('\n') || last.ends_with('\r') {
                    last.truncate(last.len() - 1);
                    last.push(' ');
                }
                before = " ".into();
            }
            let value = match self.handle(
                child,
                Some(parent),
                &Info {
                    before: before.clone(),
                    after,
                },
            ) {
                Some(v) => v,
                None => {
                    self.index_stack.pop();
                    return None;
                }
            };
            before = last_char(&value);
            results.push(value);
        }
        self.index_stack.pop();
        Some(results.concat())
    }

    fn container_flow(&mut self, parent: &Md) -> Option<String> {
        let children = parent.kids();
        let mut results = String::new();
        self.index_stack.push(-1);
        for (index, child) in children.iter().enumerate() {
            *self.index_stack.last_mut().unwrap() = index as i64;
            let value = match self.handle(child, Some(parent), &info_of("\n", "\n")) {
                Some(v) => v,
                None => {
                    self.index_stack.pop();
                    return None;
                }
            };
            results.push_str(&value);
            if child.ty != "list" {
                self.bullet_last_used = None;
            }
            if index + 1 < children.len() {
                results.push_str(&between(child, &children[index + 1], parent));
            }
        }
        self.index_stack.pop();
        Some(results)
    }

    fn heading(&mut self, node: &Md) -> Option<String> {
        let depth = match node.prop("depth") {
            Some(Prop::Num(n)) => *n,
            _ => return None,
        };
        let depth = if depth == 0.0 || depth.is_nan() {
            1.0
        } else {
            depth
        };
        let rank = depth.clamp(1.0, 6.0);
        if rank.fract() != 0.0 {
            return None;
        }
        let rank = rank as usize;
        if format_heading_as_setext(node) {
            self.stack.push("headingSetext");
            self.stack.push("phrasing");
            let value = self.container_phrasing(node, &info_of("\n", "\n"));
            self.stack.pop();
            self.stack.pop();
            let value = value?;
            let last_line = value
                .rfind(['\r', '\n'])
                .map(|i| &value[i + 1..])
                .unwrap_or(&value);
            let underline = if rank == 1 { "=" } else { "-" };
            return Some(format!(
                "{value}\n{}",
                underline.repeat(utf16_len(last_line))
            ));
        }
        let sequence = "#".repeat(rank);
        self.stack.push("headingAtx");
        self.stack.push("phrasing");
        let value = self.container_phrasing(node, &info_of("# ", "\n"));
        self.stack.pop();
        self.stack.pop();
        let mut value = value?;
        if value.starts_with(['\t', ' ']) {
            let c = value.chars().next().unwrap();
            value = format!("{}{}", encode_char_ref(c), &value[1..]);
        }
        Some(if value.is_empty() {
            sequence
        } else {
            format!("{sequence} {value}")
        })
    }

    fn inline_code(&self, raw: &str, marker: char) -> String {
        let mut size = 1;
        while has_run(raw, marker, size) {
            size += 1;
        }
        let sequence = marker.to_string().repeat(size);
        let mut value = raw.to_string();
        let edge = |s: &str| s.starts_with(marker) || s.ends_with(marker);
        if value.contains(|c| c != ' ' && c != '\r' && c != '\n')
            && ((value.starts_with([' ', '\r', '\n']) && value.ends_with([' ', '\r', '\n']))
                || edge(&value))
        {
            value = format!(" {value} ");
        }
        for p in patterns() {
            if !p.at_break {
                continue;
            }
            let mut search_from = 0;
            while let Some((start, end)) =
                p.re.find_at(&value, search_from)
                    .map(|m| (m.start(), m.end()))
            {
                // A CRLF gives way as one: the replacement starts at its CR.
                let bytes = value.as_bytes();
                let position = if bytes[start] == b'\n' && start > 0 && bytes[start - 1] == b'\r' {
                    start - 1
                } else {
                    start
                };
                value = format!("{} {}", &value[..position], &value[start + 1..]);
                search_from = end.min(value.len());
                while !value.is_char_boundary(search_from) {
                    search_from += 1;
                }
            }
        }
        format!("{sequence}{value}{sequence}")
    }

    fn format_link_as_autolink(&self, node: &Md) -> bool {
        let url = match node.prop("url") {
            Some(Prop::Str(u)) if !u.is_empty() => u.clone(),
            _ => return false,
        };
        let titled = matches!(node.prop("title"), Some(Prop::Str(t)) if !t.is_empty());
        let raw = md_to_string(node);
        static SCHEME: OnceLock<Regex> = OnceLock::new();
        let scheme = SCHEME.get_or_init(|| Regex::new(r"^[A-Za-z][A-Za-z+.-]+:").unwrap());
        !titled
            && node.kids().len() == 1
            && node.kids()[0].ty == "text"
            && (raw == url || format!("mailto:{raw}") == url)
            && scheme.is_match(&url)
            && !url.contains(|c: char| c <= ' ' || c == '<' || c == '>' || c == '\u{7F}')
    }

    fn destination_and_title(&mut self, mut value: String, node: &Md) -> String {
        let url = match node.prop("url") {
            Some(Prop::Str(u)) => u.clone(),
            _ => String::new(),
        };
        let title = match node.prop("title") {
            Some(Prop::Str(t)) if !t.is_empty() => Some(t.clone()),
            _ => None,
        };
        if (url.is_empty() && title.is_some()) || url.contains(|c: char| c <= ' ' || c == '\u{7F}')
        {
            self.stack.push("destinationLiteral");
            value.push('<');
            let safe = self.safe(&url, &value, ">", &[]);
            value.push_str(&safe);
            value.push('>');
        } else {
            self.stack.push("destinationRaw");
            let after = if title.is_some() { " " } else { ")" };
            let safe = self.safe(&url, &value, after, &[]);
            value.push_str(&safe);
        }
        self.stack.pop();
        if let Some(title) = title {
            self.stack.push("titleQuote");
            value.push_str(" \"");
            let safe = self.safe(&title, &value, "\"", &[]);
            value.push_str(&safe);
            value.push('"');
            self.stack.pop();
        }
        value.push(')');
        value
    }

    fn link(&mut self, node: &Md) -> Option<String> {
        if self.format_link_as_autolink(node) {
            let saved = std::mem::take(&mut self.stack);
            self.stack.push("autolink");
            let inner = self.container_phrasing(node, &info_of("<", ">"));
            self.stack = saved;
            return Some(format!("<{}>", inner?));
        }
        self.stack.push("link");
        self.stack.push("label");
        let inner = self.container_phrasing(node, &info_of("[", "]("));
        self.stack.pop();
        let inner = match inner {
            Some(i) => i,
            None => {
                self.stack.pop();
                return None;
            }
        };
        let value = format!("[{inner}](");
        let value = self.destination_and_title(value, node);
        self.stack.pop();
        Some(value)
    }

    fn image(&mut self, node: &Md) -> Option<String> {
        let alt = match node.prop("alt") {
            Some(Prop::Str(a)) => a.clone(),
            Some(Prop::Null) | None => String::new(),
            _ => return None,
        };
        self.stack.push("image");
        self.stack.push("label");
        let mut value = String::from("![");
        let safe = self.safe(&alt, &value, "]", &[]);
        value.push_str(&safe);
        value.push_str("](");
        self.stack.pop();
        let value = self.destination_and_title(value, node);
        self.stack.pop();
        Some(value)
    }

    fn code(&mut self, node: &Md) -> Option<String> {
        let raw = node.value.clone().unwrap_or_default();
        let sequence = "`".repeat((longest_streak(&raw, '`') + 1).max(3));
        self.stack.push("codeFenced");
        let mut value = sequence.clone();
        let lang = node.str_prop("lang").unwrap_or("").to_string();
        if !lang.is_empty() {
            self.stack.push("codeFencedLangGraveAccent");
            let safe = self.safe(&lang, &value, " ", &['`']);
            value.push_str(&safe);
            self.stack.pop();
        }
        value.push('\n');
        if !raw.is_empty() {
            value.push_str(&raw);
            value.push('\n');
        }
        value.push_str(&sequence);
        self.stack.pop();
        Some(value)
    }

    fn blockquote(&mut self, node: &Md) -> Option<String> {
        let node = callout_copy(node).unwrap_or_else(|| node.clone());
        self.stack.push("blockquote");
        let flow = self.container_flow(&node);
        self.stack.pop();
        Some(indent_lines(&flow?, |line, _, blank| {
            if blank {
                format!(">{line}")
            } else {
                format!("> {line}")
            }
        }))
    }

    fn list(&mut self, node: &Md) -> Option<String> {
        self.stack.push("list");
        let bullet_current = self.bullet_current.clone();
        let ordered = node.prop("ordered") == Some(&Prop::Bool(true));
        let mut bullet = if ordered { "." } else { "-" }.to_string();
        let bullet_other = if ordered { ")" } else { "*" }.to_string();
        let mut use_different = self
            .bullet_last_used
            .as_ref()
            .is_some_and(|last| *last == bullet);
        if !ordered {
            let first = node.kids().first();
            let n = self.stack.len();
            let i = self.index_stack.len();
            if first.is_some_and(|f| f.kids().is_empty())
                && n >= 4
                && self.stack[n - 1] == "list"
                && self.stack[n - 2] == "listItem"
                && self.stack[n - 3] == "list"
                && self.stack[n - 4] == "listItem"
                && i >= 3
                && self.index_stack[i - 1] == 0
                && self.index_stack[i - 2] == 0
                && self.index_stack[i - 3] == 0
            {
                use_different = true;
            }
            if first.is_some()
                && node.kids().iter().any(|item| {
                    item.ty == "listItem"
                        && item.kids().first().is_some_and(|c| c.ty == "thematicBreak")
                })
            {
                use_different = true;
            }
        }
        if use_different {
            bullet = bullet_other;
        }
        self.bullet_current = Some(bullet.clone());
        let value = self.container_flow(node);
        self.bullet_last_used = Some(bullet);
        self.bullet_current = bullet_current;
        self.stack.pop();
        value
    }

    fn list_item(&mut self, node: &Md, parent: &Md) -> Option<String> {
        let checked = match node.prop("checked") {
            Some(Prop::Bool(b)) => Some(*b),
            _ => None,
        };
        let checkable =
            checked.is_some() && node.kids().first().is_some_and(|h| h.ty == "paragraph");
        let checkbox = format!("[{}] ", if checked == Some(true) { 'x' } else { ' ' });

        let mut bullet = self.bullet_current.clone().unwrap_or_else(|| "-".into());
        if parent.ty == "list" && parent.prop("ordered") == Some(&Prop::Bool(true)) {
            let start = match parent.prop("start") {
                Some(Prop::Num(n)) if *n > -1.0 => *n,
                _ => 1.0,
            };
            let index = parent.kids().iter().position(|k| std::ptr::eq(k, node))? as f64;
            let number = start + index;
            if number.fract() != 0.0 || number.abs() >= 1e21 {
                return None;
            }
            bullet = format!("{}{bullet}", js_number(number));
        }
        let size = utf16_len(&bullet) + 1;
        self.stack.push("listItem");
        let flow = self.container_flow(node);
        self.stack.pop();
        let flow = flow?;
        let bullet_ref = bullet.clone();
        let mut value = indent_lines(&flow, |line, index, blank| {
            if index > 0 {
                if blank {
                    line.to_string()
                } else {
                    format!("{}{line}", " ".repeat(size))
                }
            } else if blank {
                format!("{bullet_ref}{line}")
            } else {
                format!("{bullet_ref}{}{line}", " ".repeat(size - bullet_ref.len()))
            }
        });
        if checkable {
            static MARKER: OnceLock<Regex> = OnceLock::new();
            let re =
                MARKER.get_or_init(|| Regex::new(r"^(?:[*+-]|[0-9]+\.)([\r\n]| {1,3})").unwrap());
            if let Some(m) = re.find(&value) {
                let end = m.end();
                value = format!("{}{checkbox}{}", &value[..end], &value[end..]);
            }
            static ALONE: OnceLock<Regex> = OnceLock::new();
            let alone = ALONE.get_or_init(|| Regex::new(r"^(?:[*+-]|[0-9]+\.)$").unwrap());
            if alone.is_match(&value) {
                value = format!(
                    "{value} [{}]",
                    if checked == Some(true) { 'x' } else { ' ' }
                );
            }
        }
        Some(value)
    }

    fn table(&mut self, node: &Md) -> Option<String> {
        let align = match node.prop("align") {
            Some(Prop::Align(a)) => a.clone(),
            _ => Vec::new(),
        };
        self.stack.push("table");
        let mut matrix: Vec<Vec<String>> = Vec::new();
        for row in node.kids() {
            self.stack.push("tableRow");
            let mut cells = Vec::new();
            for cell in row.kids() {
                self.stack.push("tableCell");
                self.stack.push("phrasing");
                let value = self.container_phrasing(cell, &info_of("|", "|"));
                self.stack.pop();
                self.stack.pop();
                match value {
                    Some(v) => cells.push(v),
                    None => {
                        self.stack.pop();
                        self.stack.pop();
                        return None;
                    }
                }
            }
            self.stack.pop();
            matrix.push(cells);
        }
        self.stack.pop();
        Some(markdown_table(matrix, &align))
    }
}

fn info_of(before: &str, after: &str) -> Info {
    Info {
        before: before.into(),
        after: after.into(),
    }
}

fn is_phrasing(ty: &str) -> bool {
    matches!(
        ty,
        "break"
            | "delete"
            | "emphasis"
            | "footnote"
            | "footnoteReference"
            | "html"
            | "image"
            | "imageReference"
            | "inlineCode"
            | "inlineMath"
            | "link"
            | "linkReference"
            | "strong"
            | "text"
    )
}

fn association_id(node: &Md) -> String {
    node.str_prop("label").unwrap_or("").to_string()
}

fn escape_backslashes(value: &str, after: &str) -> String {
    let whole = format!("{value}{after}");
    let bytes = whole.as_bytes();
    let mut result = String::new();
    let mut start = 0;
    for i in 0..bytes.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1).is_some_and(|b| b.is_ascii_punctuation()) {
            if start != i {
                result.push_str(slice_clamped(value, start, i));
            }
            result.push('\\');
            start = i;
        }
    }
    result.push_str(slice_clamped(value, start, value.len()));
    result
}

fn slice_clamped(value: &str, start: usize, end: usize) -> &str {
    let end = end.min(value.len());
    let start = start.min(end);
    &value[start..end]
}

fn between(left: &Md, right: &Md, parent: &Md) -> String {
    // The app's join: tight lists, and k empty paragraphs give k + 1 blank lines.
    if parent.ty == "list" || is_empty_paragraph(left) {
        return "\n".into();
    }
    // mdast-util-to-markdown's own (fences are on, so never indented code).
    if let Some(Prop::Bool(spread)) = parent.prop("spread") {
        if left.ty == "paragraph"
            && (right.ty == "paragraph"
                || right.ty == "definition"
                || (right.ty == "heading" && format_heading_as_setext(right)))
        {
            return "\n\n".into();
        }
        return if *spread { "\n\n".into() } else { "\n".into() };
    }
    "\n\n".into()
}

/// The callout handler's copy: a leading `[!type]` goes out as raw HTML so it
/// is not escaped.
fn callout_copy(quote: &Md) -> Option<Md> {
    let paragraph = quote.kids().first()?;
    if paragraph.ty != "paragraph" {
        return None;
    }
    let text = paragraph.kids().first()?;
    if text.ty != "text" {
        return None;
    }
    let value = text.value.clone().unwrap_or_default();
    let marker = callout_marker(&value)?;
    let next = paragraph.kids().get(1);
    let line_ends = match next {
        None => true,
        Some(n) => {
            n.ty == "break"
                || (n.ty == "text" && n.value.as_deref().unwrap_or("").starts_with('\n'))
        }
    };
    if marker.len() == value.len() && !line_ends {
        return None;
    }
    let rest = &value[marker.len()..];
    let mut head = vec![Md {
        ty: "html",
        props: Vec::new(),
        children: None,
        value: Some(marker.to_string()).filter(|v| !v.is_empty()),
    }];
    if !rest.is_empty() {
        head.push(Md {
            value: Some(rest.to_string()),
            ..text.clone()
        });
    }
    head.extend(paragraph.kids()[1..].iter().cloned());
    let mut children = vec![Md {
        children: Some(head),
        ..paragraph.clone()
    }];
    children.extend(quote.kids()[1..].iter().cloned());
    Some(Md {
        children: Some(children),
        ..quote.clone()
    })
}

/// `/^\[!([A-Za-z][\w-]*)\]([+-]?)(?=\s|$)/`
fn callout_marker(value: &str) -> Option<&str> {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    let head = HEAD.get_or_init(|| Regex::new(r"^\[![A-Za-z][A-Za-z0-9_-]*\]").unwrap());
    let m = head.find(value)?;
    let end = m.end();
    let rest = &value[end..];
    let ends_here = |s: &str| s.chars().next().is_none_or(js_is_space);
    if rest.starts_with(['+', '-']) && ends_here(&rest[1..]) {
        return Some(&value[..end + 1]);
    }
    if ends_here(rest) {
        return Some(&value[..end]);
    }
    None
}

fn to_alignment(value: &Val) -> u8 {
    match value {
        Val::Str(s) => match s.chars().next() {
            Some('C') | Some('c') => b'c',
            Some('L') | Some('l') => b'l',
            Some('R') | Some('r') => b'r',
            _ => 0,
        },
        _ => 0,
    }
}

/// `markdown-table` 3 with its defaults: padded, aligned delimiters.
fn markdown_table(table: Vec<Vec<String>>, align: &[Val]) -> String {
    let most = table.iter().map(Vec::len).max().unwrap_or(0);
    let mut longest: Vec<usize> = vec![0; most];
    let mut seen: Vec<bool> = vec![false; most];
    let mut sizes_matrix: Vec<Vec<usize>> = Vec::new();
    for row in &table {
        let mut sizes = Vec::new();
        for (column, cell) in row.iter().enumerate() {
            let size = utf16_len(cell);
            sizes.push(size);
            if !seen[column] || size > longest[column] {
                longest[column] = size;
                seen[column] = true;
            }
        }
        sizes_matrix.push(sizes);
    }
    let alignments: Vec<u8> = (0..most)
        .map(|c| align.get(c).map(to_alignment).unwrap_or(0))
        .collect();
    let mut delimiter_row = Vec::new();
    let mut delimiter_sizes = Vec::new();
    for column in 0..most {
        let code = alignments[column];
        let (before, after) = match code {
            b'c' => (":", ":"),
            b'l' => (":", ""),
            b'r' => ("", ":"),
            _ => ("", ""),
        };
        let base = if seen[column] { longest[column] } else { 0 };
        let size = base.saturating_sub(before.len() + after.len()).max(1);
        delimiter_row.push(format!("{before}{}{after}", "-".repeat(size)));
        let total = before.len() + size + after.len();
        if total > longest[column] || !seen[column] {
            longest[column] = total.max(longest[column]);
            seen[column] = true;
        }
        delimiter_sizes.push(total);
    }
    let mut rows: Vec<Vec<String>> = table;
    rows.insert(1.min(rows.len()), delimiter_row);
    sizes_matrix.insert(1.min(sizes_matrix.len()), delimiter_sizes);
    let mut lines = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let sizes = &sizes_matrix[r];
        let mut line = String::new();
        for column in 0..most {
            let cell = row.get(column).map(String::as_str).unwrap_or("");
            let size = longest[column] - sizes.get(column).copied().unwrap_or(0);
            let (before, after) = match alignments[column] {
                b'r' => (" ".repeat(size), String::new()),
                b'c' => {
                    if size % 2 == 1 {
                        (" ".repeat(size / 2 + 1), " ".repeat(size / 2))
                    } else {
                        (" ".repeat(size / 2), " ".repeat(size / 2))
                    }
                }
                _ => (String::new(), " ".repeat(size)),
            };
            if column == 0 {
                line.push('|');
            }
            line.push(' ');
            line.push_str(&before);
            line.push_str(cell);
            line.push_str(&after);
            line.push(' ');
            line.push('|');
        }
        lines.push(line);
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::sync::Arc;
    use yrs::{TransactionMut, XmlElementPrelim, XmlElementRef, XmlFragmentRef, XmlTextPrelim};

    const CASES: &str = include_str!("markdown_cases.json");

    fn any(value: &Value) -> Any {
        match value {
            Value::Null => Any::Null,
            Value::Bool(b) => Any::Bool(*b),
            Value::Number(n) => Any::Number(n.as_f64().unwrap()),
            Value::String(s) => Any::String(s.as_str().into()),
            Value::Array(values) => Any::Array(values.iter().map(any).collect()),
            Value::Object(map) => Any::Map(Arc::new(
                map.iter().map(|(k, v)| (k.clone(), any(v))).collect(),
            )),
        }
    }

    /// The children of a ProseMirror JSON node, written the way y-prosemirror
    /// writes them: an element per node with its non-null attributes, one
    /// XmlText per run of text nodes with each mark as an attribute.
    trait Parent {
        fn element(&self, txn: &mut TransactionMut, name: &str) -> XmlElementRef;
        fn text(&self, txn: &mut TransactionMut) -> yrs::XmlTextRef;
    }
    impl Parent for XmlFragmentRef {
        fn element(&self, txn: &mut TransactionMut, name: &str) -> XmlElementRef {
            self.push_back(txn, XmlElementPrelim::empty(name))
        }
        fn text(&self, txn: &mut TransactionMut) -> yrs::XmlTextRef {
            self.push_back(txn, XmlTextPrelim::new(""))
        }
    }
    impl Parent for XmlElementRef {
        fn element(&self, txn: &mut TransactionMut, name: &str) -> XmlElementRef {
            self.push_back(txn, XmlElementPrelim::empty(name))
        }
        fn text(&self, txn: &mut TransactionMut) -> yrs::XmlTextRef {
            self.push_back(txn, XmlTextPrelim::new(""))
        }
    }

    fn write_children(txn: &mut TransactionMut, parent: &impl Parent, node: &Value) {
        let mut run: Option<yrs::XmlTextRef> = None;
        for child in node["content"].as_array().into_iter().flatten() {
            if child["type"] == "text" {
                let text = run.get_or_insert_with(|| parent.text(txn)).clone();
                let marks: yrs::types::Attrs = child["marks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|mark| {
                        let attrs = mark
                            .get("attrs")
                            .cloned()
                            .unwrap_or(Value::Object(Default::default()));
                        (Arc::from(mark["type"].as_str().unwrap()), any(&attrs))
                    })
                    .collect();
                let at = text.len(txn);
                text.insert_with_attributes(txn, at, child["text"].as_str().unwrap(), marks);
                continue;
            }
            run = None;
            let element = parent.element(txn, child["type"].as_str().unwrap());
            for (key, value) in child["attrs"].as_object().into_iter().flatten() {
                if !value.is_null() {
                    element.insert_attribute(txn, key.as_str(), any(value));
                }
            }
            write_children(txn, &element, child);
        }
    }

    fn state_of(doc: &Value) -> Vec<u8> {
        let ydoc = Doc::new();
        let fragment = ydoc.get_or_insert_xml_fragment("prosemirror");
        let mut txn = ydoc.transact_mut();
        write_children(&mut txn, &fragment, doc);
        txn.encode_state_as_update_v1(&yrs::StateVector::default())
    }

    fn doc(content: Value) -> Vec<u8> {
        state_of(&serde_json::json!({ "type": "doc", "content": content }))
    }

    #[test]
    fn renders_every_case_as_the_editor_saves_it() {
        let cases: Vec<Value> = serde_json::from_str(CASES).unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            assert_eq!(
                markdown_body(&state_of(&case["doc"])).as_deref(),
                case["markdown"].as_str(),
                "{}",
                case["name"]
            );
        }
    }

    #[test]
    fn content_it_does_not_know_renders_nothing() {
        let paragraph =
            |content: Value| serde_json::json!({ "type": "paragraph", "content": content });
        let text = serde_json::json!({ "type": "text", "text": "hello" });
        assert!(
            markdown_body(&doc(serde_json::json!([paragraph(serde_json::json!([
                text
            ]))])))
            .is_some()
        );

        let unknown_node = serde_json::json!([{ "type": "spoiler", "content": [paragraph(serde_json::json!([text]))] }]);
        assert_eq!(markdown_body(&doc(unknown_node)), None);
        let unknown_mark = serde_json::json!([paragraph(serde_json::json!([
            { "type": "text", "text": "x", "marks": [{ "type": "highlight" }] }
        ]))]);
        assert_eq!(markdown_body(&doc(unknown_mark)), None);
        let unknown_attribute = serde_json::json!([{
            "type": "heading", "attrs": { "level": 2, "collapsed": true }, "content": [text]
        }]);
        assert_eq!(markdown_body(&doc(unknown_attribute)), None);
        let unknown_mark_attribute = serde_json::json!([paragraph(serde_json::json!([
            { "type": "text", "text": "x", "marks": [{ "type": "link", "attrs": { "href": "a", "rel": "b" } }] }
        ]))]);
        assert_eq!(markdown_body(&doc(unknown_mark_attribute)), None);
    }

    /// A paragraph holding "x", and `extra` run on the fragment after it.
    fn with_extra(extra: impl FnOnce(&mut TransactionMut, &XmlFragmentRef)) -> Vec<u8> {
        let ydoc = Doc::new();
        let fragment = ydoc.get_or_insert_xml_fragment("prosemirror");
        let mut txn = ydoc.transact_mut();
        let paragraph = fragment.element(&mut txn, "paragraph");
        paragraph.text(&mut txn).insert(&mut txn, 0, "x");
        extra(&mut txn, &fragment);
        txn.encode_state_as_update_v1(&yrs::StateVector::default())
    }

    fn marked(name: &str, attrs: Any) -> Vec<u8> {
        with_extra(|txn, fragment| {
            let paragraph = fragment.element(txn, "paragraph");
            let text = paragraph.text(txn);
            text.insert_with_attributes(txn, 0, "y", [(Arc::from(name), attrs)].into());
        })
    }

    #[test]
    fn a_child_that_is_not_xml_renders_nothing() {
        use yrs::{Array, MapPrelim};
        // Written as an array, the fragment can hold any value.
        let ydoc = Doc::new();
        let root = ydoc.get_or_insert_array("prosemirror");
        let mut txn = ydoc.transact_mut();
        root.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        root.push_back(&mut txn, MapPrelim::default());
        root.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        let state = txn.encode_state_as_update_v1(&yrs::StateVector::default());
        assert_eq!(markdown_body(&state), None);
    }

    #[test]
    fn marks_are_read_as_the_editor_reads_them() {
        let empty = Any::Map(Arc::new(Default::default()));
        assert_eq!(
            markdown_body(&marked("strong", empty.clone())).as_deref(),
            Some("x\n\n**y**\n")
        );
        // How y-prosemirror names a mark that may overlap itself.
        assert_eq!(
            markdown_body(&marked("strong--AbCd1+/=", empty)).as_deref(),
            Some("x\n\n**y**\n")
        );
        let ychange = Any::Map(Arc::new([("ychange".to_string(), Any::Null)].into()));
        assert_eq!(markdown_body(&marked("strong", ychange)), None);
        assert_eq!(
            markdown_body(&marked("strong", Any::Array(vec![Any::Null].into()))),
            None
        );
    }

    #[test]
    fn a_note_no_editor_has_opened_renders_nothing() {
        assert_eq!(markdown_body(&doc(serde_json::json!([]))), None);
        assert_eq!(
            markdown_body(&super::super::init_with_markdown("# Body only")),
            None
        );
        assert_eq!(markdown_body(&[]), None);
        assert_eq!(markdown_body(b"not an update"), None);
    }
}
