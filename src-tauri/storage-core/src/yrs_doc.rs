//! Tiny wrapper around a `yrs::Doc` with a single named text field
//! (`body`). The CRDT lives behind this façade so the rest of the codebase
//! never imports `yrs` directly — that keeps the version pin in one place
//! and the surface small enough to reason about.
//!
//! The wire format is the v1 update encoding (`encode_state_as_update_v1`).
//! v1 is what the JS editor produces (`Y.encodeStateAsUpdate` is v1 by
//! default; the v2 variant is `Y.encodeStateAsUpdateV2`), so Rust has to
//! match — otherwise `merge_remote` would silently fail to decode bytes
//! coming from the editor and produce empty docs, which previously
//! corrupted CRDT state on every sync conflict.
//!
//! Local edits arrive as "the editor saved a new full body" (the existing
//! `save_note` IPC). To turn that into CRDT operations we diff the old
//! body against the new one with `similar` and replay the inserts and
//! deletes against the Y.Text. This keeps concurrent offline edits
//! mergeable: if device A inserts and device B deletes in the same span,
//! both ops survive the merge instead of one steamrolling the other.

use similar::{ChangeTag, TextDiff};
use yrs::types::AsPrelim;
use yrs::types::ToJson;
use yrs::updates::decoder::Decode;
use yrs::{
    Any, Array, Doc, GetString, In, Map, MapRef, Out, ReadTxn, StateVector, Text, Transact, Update,
    Xml, XmlFragment, XmlOut,
};

pub mod folio;
mod markdown;
pub use markdown::markdown_body;

const TEXT_KEY: &str = "body";

/// All page assets, including tombstoned pages retained for undo/history.
pub fn ink_asset_ids(state: &[u8]) -> Vec<String> {
    let doc = load(state);
    let pages = doc.get_or_insert_map("ink:pages");
    let txn = doc.transact();
    let mut ids = Vec::new();
    for (_, value) in pages.iter(&txn) {
        if let Out::Any(Any::Map(page)) = value {
            if let Some(Any::Map(background)) = page.get("background") {
                for key in ["assetId", "textAssetId", "thumbnailAssetId"] {
                    if let Some(Any::String(id)) = background.get(key) {
                        ids.push(id.to_string());
                    }
                }
            }
        }
    }
    ids.sort();
    ids.dedup();
    ids
}

/// The attachments a drawing's files name, by their bare `assetId`.
pub fn drawing_asset_ids(state: &[u8]) -> Vec<String> {
    let doc = load(state);
    let files = doc.get_or_insert_map("excalidraw:files");
    let txn = doc.transact();
    let mut ids: Vec<String> = files
        .iter(&txn)
        .filter_map(|(_, value)| match value {
            Out::Any(Any::Map(file)) => match file.get("assetId") {
                Some(Any::String(id)) => Some(id.to_string()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

pub fn ink_background_signature(state: &[u8]) -> String {
    let doc = load(state);
    let pages = doc.get_or_insert_map("ink:pages");
    let order = doc.get_or_insert_map("ink:pageOrder");
    let deleted = doc.get_or_insert_map("ink:deletedPages");
    let txn = doc.transact();
    let present = present_pages(&txn, &pages, &order, &deleted);
    let is_deleted = |txn: &yrs::Transaction, id: &str| {
        marked_deleted(txn, &deleted, id) && !present.iter().any(|(page, ..)| page == id)
    };
    let mut rows = Vec::new();
    for (id, value) in pages.iter(&txn) {
        if is_deleted(&txn, id) {
            continue;
        }
        if let Out::Any(Any::Map(page)) = value {
            if let Some(Any::Map(background)) = page.get("background") {
                let asset = background
                    .get("textAssetId")
                    .or_else(|| background.get("assetId"));
                if let (Some(Any::String(asset)), Some(Any::Number(index))) =
                    (asset, background.get("pageIndex"))
                {
                    let rank = match order.get(&txn, id) {
                        Some(Out::Any(Any::Number(n))) => n,
                        _ => 0.0,
                    };
                    rows.push((rank, id.to_string(), asset.to_string(), *index as u32));
                }
            }
        }
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut out: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|(_, id, asset, index)| serde_json::json!([id, asset, index]))
        .collect();
    drop(txn);
    // Recognized text follows, so a note without any keeps its signature.
    let recognized = read_recognized(&doc);
    let txn = doc.transact();
    for (page, entry) in recognized {
        if !is_deleted(&txn, &page) {
            out.push(serde_json::json!([
                page,
                "handwriting",
                text_hash(&entry.text)
            ]));
        }
    }
    serde_json::to_string(&out).unwrap_or_else(|_| "[]".into())
}

/// `textHash` in `pdf-backgrounds.ts`: FNV-1a over UTF-8, in base 36.
pub fn text_hash(text: &str) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in text.bytes() {
        hash = (hash ^ byte as u32).wrapping_mul(0x0100_0193);
    }
    let mut n = hash;
    let mut digits = Vec::new();
    loop {
        digits.push(char::from_digit(n % 36, 36).unwrap());
        n /= 36;
        if n == 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

pub const INK_HANDWRITING: &str = "ink:handwriting";

/// One page's entry in `ink:handwriting`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct InkRecognized {
    pub text: String,
    /// The stroke signature the text was read from.
    pub signature: String,
    pub plugin: String,
}

fn read_recognized(doc: &Doc) -> std::collections::BTreeMap<String, InkRecognized> {
    let map = doc.get_or_insert_map(INK_HANDWRITING);
    let txn = doc.transact();
    let mut out = std::collections::BTreeMap::new();
    for (page, value) in map.iter(&txn) {
        let Out::Any(Any::Map(entry)) = value else {
            continue;
        };
        let field = |key: &str| match entry.get(key) {
            Some(Any::String(s)) => Some(s.to_string()),
            _ => None,
        };
        if let (Some(text), Some(signature), Some(plugin)) =
            (field("text"), field("signature"), field("plugin"))
        {
            out.insert(
                page.to_string(),
                InkRecognized {
                    text,
                    signature,
                    plugin,
                },
            );
        }
    }
    out
}

/// The note's `ink:handwriting` entries by page id.
pub fn ink_recognized(state: &[u8]) -> std::collections::BTreeMap<String, InkRecognized> {
    read_recognized(&load(state))
}

/// The state with `entries` written to `ink:handwriting` (`None` removes a
/// page's entry), or `None` when that changes nothing.
pub fn write_ink_recognized(
    state: &[u8],
    entries: &[(String, Option<InkRecognized>)],
) -> Option<Vec<u8>> {
    let doc = load(state);
    let current = read_recognized(&doc);
    let map = doc.get_or_insert_map(INK_HANDWRITING);
    let mut changed = false;
    {
        let mut txn = doc.transact_mut();
        for (page, entry) in entries {
            match entry {
                Some(entry) if current.get(page) != Some(entry) => {
                    let value = Any::from(std::collections::HashMap::from([
                        ("text".to_string(), Any::from(entry.text.as_str())),
                        ("signature".to_string(), Any::from(entry.signature.as_str())),
                        ("plugin".to_string(), Any::from(entry.plugin.as_str())),
                    ]));
                    map.insert(&mut txn, page.as_str(), value);
                    changed = true;
                }
                None if map.contains_key(&txn, page) => {
                    map.remove(&mut txn, page);
                    changed = true;
                }
                _ => {}
            }
        }
    }
    changed.then(|| encode_state(&doc))
}

// Plugin data lives in `notes.plugin_data_state`, a document of its own with
// one root map per plugin, named by the plugin id. Root maps rather than one
// shared map of maps: two devices that first write for a plugin at the same
// time would each make the inner map, and one would be lost.

fn read_plugin_data(doc: &Doc, plugin_id: &str) -> std::collections::BTreeMap<String, String> {
    let map = doc.get_or_insert_map(plugin_id);
    let txn = doc.transact();
    map.iter(&txn)
        .filter_map(|(key, value)| match value {
            Out::Any(Any::String(json)) => Some((key.to_string(), json.to_string())),
            _ => None,
        })
        .collect()
}

/// A plugin's entries in a plugin data state: key to JSON text.
pub fn plugin_data(state: &[u8], plugin_id: &str) -> std::collections::BTreeMap<String, String> {
    read_plugin_data(&load(state), plugin_id)
}

/// The state with `entries` written to the plugin's map in order (`None`
/// removes a key), or `None` when that changes nothing.
pub fn write_plugin_data(
    state: &[u8],
    plugin_id: &str,
    entries: &[(String, Option<String>)],
) -> Option<Vec<u8>> {
    let last: std::collections::BTreeMap<&String, &Option<String>> =
        entries.iter().map(|(key, value)| (key, value)).collect();
    let doc = load(state);
    let current = read_plugin_data(&doc, plugin_id);
    let map = doc.get_or_insert_map(plugin_id);
    let mut changed = false;
    {
        let mut txn = doc.transact_mut();
        for (key, value) in last {
            match value {
                Some(json) if current.get(key) != Some(json) => {
                    map.insert(&mut txn, key.as_str(), json.as_str());
                    changed = true;
                }
                None if map.contains_key(&txn, key) => {
                    map.remove(&mut txn, key);
                    changed = true;
                }
                _ => {}
            }
        }
    }
    changed.then(|| encode_state(&doc))
}

/// The plugins with at least one entry in a plugin data state, by id.
pub fn plugin_data_owners(state: &[u8]) -> Vec<String> {
    let doc = load(state);
    let names: Vec<String> = {
        let txn = doc.transact();
        txn.root_refs().map(|(name, _)| name.to_string()).collect()
    };
    let mut owners: Vec<String> = names
        .into_iter()
        .filter(|id| !read_plugin_data(&doc, id).is_empty())
        .collect();
    owners.sort();
    owners
}

pub struct InkPage {
    pub id: String,
    pub width: f64,
    pub height: f64,
    /// In page coordinates.
    pub strokes: Vec<mindstream_ink::Stroke>,
}

/// What an ink page is written on: `background` of `InkPage` in `page.ts`. It
/// fills the page.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InkBackground {
    pub asset_id: String,
    pub page_index: usize,
    /// The PDF to take the text from, if the background is another one.
    pub text_asset_id: Option<String>,
    /// `image` for a picture of the page, and nothing for a page of a PDF.
    pub kind: Option<String>,
    /// The text of the page in the picture.
    pub text: Option<String>,
}

impl InkBackground {
    pub fn files(&self) -> Vec<String> {
        let text = self.text_asset_id.iter();
        text.chain([&self.asset_id]).cloned().collect()
    }
}

/// The backgrounds of the pages that have one, by page id.
pub fn ink_backgrounds(state: &[u8]) -> std::collections::HashMap<String, InkBackground> {
    map_as_json(state, "ink:pages")
        .into_iter()
        .filter_map(|(id, page)| {
            let background = serde_json::from_value(page.get("background")?.clone()).ok()?;
            Some((id, background))
        })
        .collect()
}

/// A map at the top of the document, for a reader that takes a few fields
/// and can do without the rest.
pub fn map_as_json(state: &[u8], name: &str) -> serde_json::Map<String, serde_json::Value> {
    let doc = load(state);
    let map = doc.get_or_insert_map(name);
    let json = map.to_json(&doc.transact());
    match serde_json::to_value(json) {
        Ok(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    }
}

/// The state with these JSON values set, each as map, key and value.
pub fn write_maps(state: &[u8], values: &[(&str, String, serde_json::Value)]) -> Vec<u8> {
    let doc = load(state);
    for (name, key, value) in values {
        let map = doc.get_or_insert_map(*name);
        if let Ok(value) = Any::from_json(&value.to_string()) {
            map.insert(&mut doc.transact_mut(), key.as_str(), value);
        }
    }
    encode_state(&doc)
}

const INK_PAGE_GAP: f64 = 72.0;
const INK_A4: (f64, f64) = (1190.0, 1684.0);
const INK_LEGACY_MAX_PAGES: f64 = 1000.0;
/// `INK_SCHEMA` in `page-document.ts`. The editor refuses newer notes.
const INK_SCHEMA: f64 = 2.0;

/// Id, width and height of the pages a note shows, in order: `readPages` in
/// `page-document.ts`. If every page is marked as deleted, the first one still
/// counts as present.
fn present_pages<T: ReadTxn>(
    txn: &T,
    records: &MapRef,
    order: &MapRef,
    deleted: &MapRef,
) -> Vec<(String, f64, f64)> {
    let mut all: Vec<(f64, String, f64, f64)> = Vec::new();
    for (_, value) in records.iter(txn) {
        let Out::Any(Any::Map(page)) = value else {
            continue;
        };
        let (Some(Any::String(id)), Some(Any::Number(width)), Some(Any::Number(height))) =
            (page.get("id"), page.get("width"), page.get("height"))
        else {
            continue;
        };
        let valid = |n: &f64| n.is_finite() && *n > 0.0;
        if !valid(width) || !valid(height) {
            continue;
        }
        let rank = match order.get(txn, id) {
            Some(Out::Any(Any::Number(n))) => n,
            _ => 0.0,
        };
        all.push((rank, id.to_string(), *width, *height));
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut pages: Vec<_> = all.into_iter().map(|(_, id, w, h)| (id, w, h)).collect();
    if pages
        .iter()
        .all(|(id, ..)| marked_deleted(txn, deleted, id))
    {
        pages.truncate(1);
    } else {
        pages.retain(|(id, ..)| !marked_deleted(txn, deleted, id));
    }
    pages
}

fn marked_deleted<T: ReadTxn>(txn: &T, deleted: &MapRef, id: &str) -> bool {
    matches!(deleted.get(txn, id), Some(Out::Any(Any::Bool(true))))
}

/// The visible pages of an ink note and the strokes on each, as the editor's
/// `InkDocument.pages()` and `pageStrokes()` read them. Notes from before
/// pages were stored get A4 pages, at least two and one past the last stroke,
/// and a stroke shows on every page its bounds reach. A note written by a
/// newer editor has no pages here.
pub fn ink_pages(state: &[u8]) -> Vec<InkPage> {
    let doc = load(state);
    let meta = doc.get_or_insert_map("ink:meta");
    if matches!(meta.get(&doc.transact(), "schema"), Some(Out::Any(Any::Number(n))) if n > INK_SCHEMA)
    {
        return Vec::new();
    }
    let records = doc.get_or_insert_map("ink:pages");
    let order = doc.get_or_insert_map("ink:pageOrder");
    let deleted = doc.get_or_insert_map("ink:deletedPages");
    let strokes = doc.get_or_insert_array("strokes");
    let txn = doc.transact();

    // The editor keys strokes by id: a repeated id keeps its first position
    // and its last value.
    let mut latest: Vec<MapRef> = Vec::new();
    let mut positions = std::collections::HashMap::new();
    for value in strokes.iter(&txn) {
        let Out::YMap(map) = value else { continue };
        let Some(Out::Any(Any::String(id))) = map.get(&txn, "id") else {
            continue;
        };
        match positions.get(&id) {
            Some(&at) => latest[at] = map,
            None => {
                positions.insert(id, latest.len());
                latest.push(map);
            }
        }
    }
    let visible: Vec<(Option<String>, mindstream_ink::Stroke)> = latest
        .into_iter()
        .filter_map(|map| {
            if matches!(map.get(&txn, "tombstoned"), Some(Out::Any(Any::Bool(true)))) {
                return None;
            }
            let Some(Out::Any(Any::Buffer(payload))) = map.get(&txn, "payload") else {
                return None;
            };
            let owner = match map.get(&txn, "pageId") {
                Some(Out::Any(Any::String(id))) => Some(id.to_string()),
                _ => None,
            };
            Some((owner, mindstream_ink::decode_payload(&payload)?))
        })
        .collect();

    let mut pages = present_pages(&txn, &records, &order, &deleted);

    // Strokes owned by a page are stored in its coordinates, the rest in
    // document coordinates. A stroke owned by a missing page is hidden.
    let mut visible = visible;
    if records.len(&txn) == 0 {
        visible.retain(|(owner, _)| owner.is_none());
        let max_y = visible
            .iter()
            .flat_map(|(_, stroke)| stroke.points.iter().map(|p| p.y as f64))
            .fold(0.0, f64::max);
        // A stroke far below the pages, e.g. a corrupt one from another
        // device, must not ask for millions of pages.
        let count = if max_y.is_finite() && max_y > 0.0 {
            ((max_y / (INK_A4.1 + INK_PAGE_GAP))
                .floor()
                .min(INK_LEGACY_MAX_PAGES) as usize)
                + 2
        } else {
            2
        };
        pages = (0..count)
            .map(|i| (format!("legacy-page-{i}"), INK_A4.0, INK_A4.1))
            .collect();
    }

    let layout_width = pages.iter().map(|p| p.1).fold(1.0, f64::max);
    let mut top = 0.0;
    pages
        .iter()
        .map(|(id, width, height)| {
            let left = (layout_width - width) / 2.0;
            let rect = (left, top, left + width, top + height);
            top += height + INK_PAGE_GAP;
            let strokes = visible
                .iter()
                .filter_map(|(owner, stroke)| match owner {
                    Some(owner) => (owner == id).then(|| stroke.clone()),
                    None => {
                        let (x0, y0, x1, y1) = point_bounds(&stroke.points);
                        let reaches = x1 >= rect.0 && x0 <= rect.2 && y1 >= rect.1 && y0 <= rect.3;
                        reaches.then(|| mindstream_ink::Stroke {
                            points: stroke
                                .points
                                .iter()
                                .map(|p| mindstream_ink::Point {
                                    x: (p.x as f64 - rect.0) as f32,
                                    y: (p.y as f64 - rect.1) as f32,
                                    pressure: p.pressure,
                                })
                                .collect(),
                            ..stroke.clone()
                        })
                    }
                })
                .collect();
            InkPage {
                id: id.clone(),
                width: *width,
                height: *height,
                strokes,
            }
        })
        .collect()
}

/// `boundsOfPoints` in the editor: zero bounds for a stroke without points.
fn point_bounds(points: &[mindstream_ink::Point]) -> (f64, f64, f64, f64) {
    if points.is_empty() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    points.iter().fold(
        (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ),
        |(x0, y0, x1, y1), p| {
            let (x, y) = (p.x as f64, p.y as f64);
            (x0.min(x), y0.min(y), x1.max(x), y1.max(y))
        },
    )
}

/// First-time state for a brand-new note. The yrs Doc is initialised by
/// inserting the entire current markdown into the `body` Y.Text in one
/// op, then encoding the resulting state.
pub fn init_with_markdown(md: &str) -> Vec<u8> {
    let doc = Doc::new();
    let text = doc.get_or_insert_text(TEXT_KEY);
    {
        let mut txn = doc.transact_mut();
        text.insert(&mut txn, 0, md);
    }
    encode_state(&doc)
}

/// The first state of a plugin document with `body`, the same on every
/// device: the body inserted by a client named after the note and the body.
/// Two devices that seed one body-only revision build one history, which
/// merges once. Different bodies get different clients, and the texts stay
/// apart (`share_history`). A same client and clock with different content
/// would drop text. 32 bits, as a Yjs client id in JS.
pub fn seed(note_id: &str, body: &str) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let hash = Sha256::new()
        .chain_update(b"mindstream seed\0")
        .chain_update(note_id.as_bytes())
        .chain_update(b"\0")
        .chain_update(body.as_bytes())
        .finalize();
    let client = u32::from_le_bytes([hash[0], hash[1], hash[2], hash[3]]);
    let doc = Doc::with_client_id(u64::from(client));
    let text = doc.get_or_insert_text(TEXT_KEY);
    text.insert(&mut doc.transact_mut(), 0, body);
    encode_state(&doc)
}

/// Apply a "full body changed" local edit. We diff the doc's **current** body
/// text → `new_md` at character granularity and replay each insert/delete
/// against the Y.Text, which is what the editor would have produced if it had
/// been CRDT-aware. Returns the new encoded state.
///
/// `_prev_md` is the caller's SQLite `body` mirror. It is intentionally **not**
/// used to compute the diff: that column can drift from the CRDT (a remote
/// merge or a v2 editor state updates `yrs_state` without rewriting `body`), and
/// diffing a stale mirror against a shorter live Y.Text asks yrs to delete past
/// the end — a hard panic (`text.rs`: "Couldn't remove … elements"). Diffing the
/// live text keeps every replayed offset in range by construction.
///
/// The whole mutation is additionally wrapped in `catch_unwind`: a note edit
/// must never be able to crash the app (a panic here would unwind across the
/// WebView IPC FFI boundary and abort the process). On the unreachable-in-theory
/// panic path we rebuild the body doc from `new_md` so the user's content is
/// still preserved.
pub fn apply_local_edit(state: &[u8], _prev_md: &str, new_md: &str) -> Vec<u8> {
    let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let doc = load(state);
        let text = doc.get_or_insert_text(TEXT_KEY);
        let current = {
            let txn = doc.transact();
            text.get_string(&txn)
        };
        if current == new_md {
            return state.to_vec();
        }
        {
            let mut txn = doc.transact_mut();
            replay_diff(&text, &mut txn, &current, new_md);
        }
        encode_state(&doc)
    }));
    match attempt {
        Ok(bytes) => bytes,
        Err(_) => {
            log::error!("yrs apply_local_edit panicked; rebuilding body doc from the new text");
            init_with_markdown(new_md)
        }
    }
}

/// A new document with what `state` shows now, as changes of its own: the two
/// share no history. `None` for bytes this app cannot read, and for a root it
/// cannot tell the type of. Not for a document with an editor fragment.
pub fn copy(state: &[u8]) -> Option<Vec<u8>> {
    let source = Doc::new();
    let update = Update::decode_v1(state).ok()?;
    source.transact_mut().apply_update(update).ok()?;
    let source = source.transact();
    let copy = Doc::new();
    for (name, root) in source.root_refs() {
        // A root nobody opened yet has no type, and this reads it off the content.
        match root.as_prelim(&source) {
            In::Map(entries) => {
                let map = copy.get_or_insert_map(name);
                let mut txn = copy.transact_mut();
                for (key, value) in entries.iter() {
                    map.insert(&mut txn, key.clone(), value.clone());
                }
            }
            In::Array(items) => {
                let array = copy.get_or_insert_array(name);
                let mut txn = copy.transact_mut();
                // Back to front: finding the end again for each item is slow.
                for item in items.iter().rev() {
                    array.insert(&mut txn, 0, item.clone());
                }
            }
            In::Text(_) => {
                let text = source.get_text(name)?.get_string(&source);
                copy.get_or_insert_text(name)
                    .insert(&mut copy.transact_mut(), 0, &text);
            }
            _ => return None,
        }
    }
    Some(encode_state(&copy))
}

/// Merge a remote v1 update into a local state. Y.js / yrs guarantees
/// this converges regardless of the order updates are applied in, which
/// is what makes offline edits across N devices safe.
pub fn merge_remote(local_state: &[u8], remote_state: &[u8]) -> Vec<u8> {
    let doc = load(local_state);
    {
        let mut txn = doc.transact_mut();
        if let Ok(update) = Update::decode_v1(remote_state) {
            let _ = txn.apply_update(update);
        }
    }
    encode_state(&doc)
}

/// Re-render the markdown body from the encoded state. Called after every
/// remote merge so the SQLite `body` column stays in sync with the Doc.
pub fn to_markdown(state: &[u8]) -> String {
    let doc = load(state);
    let text = doc.get_or_insert_text(TEXT_KEY);
    let txn = doc.transact();
    text.get_string(&txn)
}

/// The `body` Y.Text of a state that has one. A plugin document's body is
/// this text.
pub fn text(state: &[u8]) -> Option<String> {
    let doc = load(state);
    let txn = doc.transact();
    txn.get_text(TEXT_KEY).map(|text| text.get_string(&txn))
}

/// Whether two states hold operations of one client, so that what they hold
/// grew from a shared start. Two texts each side started on its own share
/// none.
pub fn share_history(a: &[u8], b: &[u8]) -> bool {
    let state_vector = |state: &[u8]| load(state).transact().state_vector();
    let b = state_vector(b);
    state_vector(a)
        .iter()
        .any(|(client, clock)| *clock > 0 && b.get(client) > 0)
}

fn load(state: &[u8]) -> Doc {
    let doc = Doc::new();
    if state.is_empty() {
        return doc;
    }
    let mut txn = doc.transact_mut();
    if let Ok(update) = Update::decode_v1(state) {
        let _ = txn.apply_update(update);
    }
    drop(txn);
    doc
}

fn encode_state(doc: &Doc) -> Vec<u8> {
    let txn = doc.transact();
    txn.encode_state_as_update_v1(&StateVector::default())
}

/// Whether `state` is a v1 update that gives the editor's `prosemirror`
/// fragment some content. Checks a document the frontend built before it is
/// stored as a note's state.
pub fn has_editor_content(state: &[u8]) -> bool {
    if folio::is_layout(state) {
        return folio::has_content(state);
    }
    let Ok(update) = Update::decode_v1(state) else {
        return false;
    };
    let doc = Doc::new();
    if doc.transact_mut().apply_update(update).is_err() {
        return false;
    }
    let prosemirror = doc.get_or_insert_xml_fragment("prosemirror");
    let txn = doc.transact();
    prosemirror.len(&txn) > 0
}

/// Whether `state` is a v1 update. One that is not says nothing of what it
/// holds, and [`merge_remote`] and [`contains_state`] take it for empty.
pub fn decodes(state: &[u8]) -> bool {
    state.is_empty() || Update::decode_v1(state).is_ok()
}

/// Whether `container` already holds everything in `other`, so merging
/// `other` into it would change nothing: no insert `container` lacks, no
/// deletion it has not seen.
///
/// A pull uses this to tell a row needing a push whose content has nothing to add
/// from one that carries unpushed edits. Only the second may keep its own
/// rendered body over the remote one (see `apply_note_payload`).
///
/// Errs towards `false`: bytes that do not decode, or an update that cannot
/// integrate yet because it depends on operations `container` lacks, are not
/// proof of containment.
pub fn contains_state(container: &[u8], other: &[u8]) -> bool {
    if other.is_empty() {
        return true;
    }
    let Ok(update) = Update::decode_v1(other) else {
        return false;
    };
    let doc = load(container);
    let (before, pending_before) = {
        let txn = doc.transact();
        (txn.snapshot(), has_pending(&txn))
    };
    if doc.transact_mut().apply_update(update).is_err() {
        return false;
    }
    let txn = doc.transact();
    if has_pending(&txn) && !pending_before {
        return false;
    }
    txn.snapshot() == before
}

fn has_pending<T: ReadTxn>(txn: &T) -> bool {
    let store = txn.store();
    store.pending_update().is_some() || store.pending_ds().is_some()
}

/// Every string in a note's *live* content, one per line: the legacy `body`
/// text, the editor's prosemirror text and element attributes, and the
/// drawing maps (`excalidraw:files`, `ink:pages`). Deleted content is not
/// visited, so this is what the note references now, not what it once did.
///
/// Callers scan the result for asset links. The rendered `notes.body` can lag
/// the CRDT: a pull keeps whichever device's rendering it trusts while the
/// Yjs state merges, so anything deciding whether an asset is still in use
/// must look here too, or it frees an image the editor is still showing.
pub fn live_strings(state: &[u8]) -> String {
    let mut out = String::new();
    if state.is_empty() {
        return out;
    }
    if folio::is_layout(state) {
        push_line(&mut out, &folio::body(state).unwrap_or_default());
        return out;
    }
    let doc = load(state);
    // Applying an update into an empty Doc leaves root types unresolved until
    // they are opened under the type their writer used.
    let body = doc.get_or_insert_text(TEXT_KEY);
    let prosemirror = doc.get_or_insert_xml_fragment("prosemirror");
    let files = doc.get_or_insert_map("excalidraw:files");
    let ink_pages = doc.get_or_insert_map("ink:pages");
    let txn = doc.transact();
    push_line(&mut out, &body.get_string(&txn));
    for node in prosemirror.successors(&txn) {
        match node {
            XmlOut::Text(text) => push_line(&mut out, &text.get_string(&txn)),
            XmlOut::Element(element) => {
                for (_, value) in element.attributes(&txn) {
                    push_line(&mut out, &value.to_string(&txn));
                }
            }
            XmlOut::Fragment(_) => {}
        }
    }
    for map in [&files, &ink_pages] {
        for (_, value) in map.iter(&txn) {
            if let Out::Any(any) = value {
                push_any_strings(&mut out, &any);
            }
        }
    }
    out
}

fn push_line(out: &mut String, value: &str) {
    if !value.is_empty() {
        out.push_str(value);
        out.push('\n');
    }
}

fn push_any_strings(out: &mut String, value: &Any) {
    match value {
        Any::String(value) => push_line(out, value),
        Any::Array(values) => values.iter().for_each(|value| push_any_strings(out, value)),
        Any::Map(values) => values
            .values()
            .for_each(|value| push_any_strings(out, value)),
        _ => {}
    }
}

/// Walk a `similar` diff and emit Y.Text inserts/deletes against the live
/// transaction. yrs 0.26 defaults to **UTF-8 byte offsets** (OffsetKind::Bytes),
/// so `pos` and lengths are in bytes — landing mid-codepoint would panic
/// inside yrs, which is what an earlier draft of this code did with UTF-16
/// units. Keep this in sync if the doc is ever switched to a different
/// OffsetKind.
///
/// `old` must be the doc's **current** text (see `apply_local_edit`), which makes
/// every offset exact; the length clamps below are defense-in-depth so a stale
/// `old` degrades to a best-effort edit instead of a panic.
fn replay_diff(text: &yrs::TextRef, txn: &mut yrs::TransactionMut, old: &str, new: &str) {
    let diff = TextDiff::from_chars(old, new);
    let mut pos: u32 = 0;
    for change in diff.iter_all_changes() {
        let len = change.value().len() as u32;
        match change.tag() {
            ChangeTag::Equal => {
                pos += len;
            }
            ChangeTag::Delete => {
                if len > 0 {
                    // Clamp to the live text length. With `old` == the doc's
                    // current text this is always exact; the guard just makes a
                    // stale `old` degrade instead of panicking inside yrs.
                    let available = text.len(txn);
                    if pos < available {
                        text.remove_range(txn, pos, len.min(available - pos));
                    }
                }
            }
            ChangeTag::Insert => {
                if len > 0 {
                    let at = pos.min(text.len(txn));
                    text.insert(txn, at, change.value());
                    pos += len;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_markdown() {
        let md = "# Hello\n\nworld 🌍\n";
        let state = init_with_markdown(md);
        assert_eq!(to_markdown(&state), md);
    }

    #[test]
    fn local_edit_appends_text() {
        let state = init_with_markdown("Hello");
        let next = apply_local_edit(&state, "Hello", "Hello, world");
        assert_eq!(to_markdown(&next), "Hello, world");
    }

    #[test]
    fn local_edit_with_unicode() {
        // Off-by-one regression check: 🌍 is 4 UTF-8 bytes; the diff/insert path
        // works in byte offsets (OffsetKind::Bytes) or we'd land mid-codepoint.
        let state = init_with_markdown("hi 🌍");
        let next = apply_local_edit(&state, "hi 🌍", "hi 🌍!");
        assert_eq!(to_markdown(&next), "hi 🌍!");
    }

    #[test]
    fn no_op_when_unchanged() {
        let state = init_with_markdown("same");
        let next = apply_local_edit(&state, "same", "same");
        // We don't require byte-equality (encoding can differ), only that
        // the rendered text is identical.
        assert_eq!(to_markdown(&next), "same");
    }

    #[test]
    fn one_body_seeds_one_history_and_another_body_another() {
        let seeded = seed("n", "base");
        assert_eq!(seeded, seed("n", "base"), "the same bytes on every device");
        assert_eq!(text(&seeded).as_deref(), Some("base"));
        for other in [seed("n", "other"), seed("m", "base")] {
            assert!(!share_history(&seeded, &other));
        }

        // Two devices edit the same seeded body apart: both edits stay, once.
        let here = apply_local_edit(&seed("n", "base"), "base", "here\nbase");
        let there = apply_local_edit(&seed("n", "base"), "base", "base\nthere");
        assert!(share_history(&here, &there));
        assert_eq!(
            to_markdown(&merge_remote(&here, &there)),
            "here\nbase\nthere"
        );
    }

    #[test]
    fn diverged_body_mirror_does_not_panic() {
        // Regression: the SQLite `body` mirror (`prev_md`) drifted longer than
        // the actual Y.Text (e.g. after a remote merge). Diffing the stale
        // mirror used to delete past the end of the live text and panic inside
        // yrs. The edit must apply against the *live* text and land `new`.
        let state = init_with_markdown("SHORT");
        let stale_prev = "A MUCH longer stale body than the CRDT actually holds";
        let next = apply_local_edit(&state, stale_prev, "SHORT plus more");
        assert_eq!(to_markdown(&next), "SHORT plus more");
    }

    #[test]
    fn edit_on_state_without_body_text_field_inserts_cleanly() {
        // A v2 (y-prosemirror) doc has no `body` Text field, so
        // `get_or_insert_text("body")` starts empty. A legacy body-diff edit
        // must not try to delete from the empty text; it just inserts `new`.
        let doc = Doc::new();
        // Populate a *different* field so the state is non-empty but has no body.
        let other = doc.get_or_insert_text("prosemirror");
        {
            let mut txn = doc.transact_mut();
            other.insert(&mut txn, 0, "unrelated xml content");
        }
        let state = encode_state(&doc);
        let next = apply_local_edit(&state, "some stale body", "the new body");
        assert_eq!(to_markdown(&next), "the new body");
    }

    #[test]
    fn concurrent_offline_edits_converge() {
        // Two devices fork from the same base, edit independently, then
        // merge in either order — both should reach the same final text.
        let base = init_with_markdown("Hello world");
        let device_a = apply_local_edit(&base, "Hello world", "Hello brave world");
        let device_b = apply_local_edit(&base, "Hello world", "Hello world!");

        let merged_ab = merge_remote(&device_a, &device_b);
        let merged_ba = merge_remote(&device_b, &device_a);

        assert_eq!(to_markdown(&merged_ab), to_markdown(&merged_ba));
        // Both edits survive — neither is overwritten.
        let final_md = to_markdown(&merged_ab);
        assert!(final_md.contains("brave"));
        assert!(final_md.ends_with('!'));
    }
}

#[cfg(test)]
mod ink_pages_tests;

/// An editor document (y-prosemirror) holding one paragraph, for tests
/// Page id and its strokes as point lists, for [`ink_note_for_tests`].
#[cfg(any(test, feature = "test-support"))]
pub type TestInkPage<'a> = (&'a str, Vec<Vec<(f32, f32)>>);

/// A document with these maps at its top, filled from JSON objects.
#[cfg(any(test, feature = "test-support"))]
pub fn maps_for_tests(maps: &[(&str, serde_json::Value)]) -> Vec<u8> {
    let doc = Doc::new();
    for (name, values) in maps {
        let map = doc.get_or_insert_map(*name);
        let mut txn = doc.transact_mut();
        for (key, value) in values.as_object().unwrap() {
            let value = Any::from_json(&value.to_string()).unwrap();
            map.insert(&mut txn, key.as_str(), value);
        }
    }
    encode_state(&doc)
}

/// A paged ink note: `pages` in order, in the stroke encoding the editor
/// writes.
#[cfg(any(test, feature = "test-support"))]
pub fn ink_note_for_tests(pages: &[TestInkPage]) -> Vec<u8> {
    use yrs::MapPrelim;
    let payload = |points: &[(f32, f32)]| {
        let mut out = vec![2];
        out.extend(0xff00_0000u32.to_le_bytes());
        out.extend(4f32.to_le_bytes());
        out.extend((points.len() as u32).to_le_bytes());
        for (x, y) in points {
            out.extend(x.to_le_bytes());
            out.extend(y.to_le_bytes());
        }
        for _ in points {
            out.extend(1f32.to_le_bytes());
        }
        out
    };
    let doc = Doc::new();
    let records = doc.get_or_insert_map("ink:pages");
    let order = doc.get_or_insert_map("ink:pageOrder");
    let strokes = doc.get_or_insert_array("strokes");
    {
        let mut txn = doc.transact_mut();
        for (rank, (id, page_strokes)) in pages.iter().enumerate() {
            let record = Any::from(std::collections::HashMap::from([
                ("id".to_string(), Any::from(*id)),
                ("width".to_string(), Any::from(1190.0)),
                ("height".to_string(), Any::from(1684.0)),
            ]));
            records.insert(&mut txn, *id, record);
            order.insert(&mut txn, *id, rank as f64);
            for (n, points) in page_strokes.iter().enumerate() {
                strokes.push_back(
                    &mut txn,
                    MapPrelim::from([
                        ("id".to_string(), Any::from(format!("{id}-{n}"))),
                        ("tombstoned".to_string(), Any::from(false)),
                        ("pageId".to_string(), Any::from(*id)),
                        ("payload".to_string(), Any::from(payload(points))),
                    ]),
                );
            }
        }
    }
    encode_state(&doc)
}

/// outside this module that need a v2 state. The client id is fixed, so the
/// same text always gives the same bytes.
#[cfg(any(test, feature = "test-support"))]
pub fn editor_state_for_tests(paragraph: &str) -> Vec<u8> {
    use yrs::{XmlElementPrelim, XmlTextPrelim};
    let doc = Doc::with_client_id(1);
    let fragment = doc.get_or_insert_xml_fragment("prosemirror");
    {
        let mut txn = doc.transact_mut();
        let element = fragment.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        element.push_back(&mut txn, XmlTextPrelim::new(paragraph));
    }
    encode_state(&doc)
}

/// `state` plus one more block appended by the editor of device `client_id`:
/// a paragraph holding `paragraph`, or with `image_src` an `image-block` the
/// way Crepe stores one (the link lives in its `src` attribute). Lets tests
/// build divergent device histories over a shared base.
#[cfg(any(test, feature = "test-support"))]
pub fn append_editor_block_for_tests(
    state: &[u8],
    client_id: u64,
    paragraph: &str,
    image_src: Option<&str>,
) -> Vec<u8> {
    use yrs::{XmlElementPrelim, XmlTextPrelim};
    let doc = Doc::with_client_id(client_id);
    {
        let mut txn = doc.transact_mut();
        if let Ok(update) = Update::decode_v1(state) {
            let _ = txn.apply_update(update);
        }
    }
    let fragment = doc.get_or_insert_xml_fragment("prosemirror");
    {
        let mut txn = doc.transact_mut();
        let paragraph_element = fragment.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        paragraph_element.push_back(&mut txn, XmlTextPrelim::new(paragraph));
        if let Some(src) = image_src {
            let image = fragment.push_back(&mut txn, XmlElementPrelim::empty("image-block"));
            image.insert_attribute(&mut txn, "src", src);
        }
    }
    encode_state(&doc)
}

/// `state` with every top-level block whose text or attributes mention
/// `needle` removed by device `client_id`.
#[cfg(any(test, feature = "test-support"))]
pub fn remove_editor_blocks_for_tests(state: &[u8], client_id: u64, needle: &str) -> Vec<u8> {
    let doc = Doc::with_client_id(client_id);
    {
        let mut txn = doc.transact_mut();
        if let Ok(update) = Update::decode_v1(state) {
            let _ = txn.apply_update(update);
        }
    }
    let fragment = doc.get_or_insert_xml_fragment("prosemirror");
    let doomed: Vec<u32> = {
        let txn = doc.transact();
        (0..fragment.len(&txn))
            .filter(|index| {
                fragment.get(&txn, *index).is_some_and(|node| match node {
                    XmlOut::Element(element) => {
                        element.get_string(&txn).contains(needle)
                            || element
                                .attributes(&txn)
                                .any(|(_, value)| value.to_string(&txn).contains(needle))
                    }
                    XmlOut::Text(text) => text.get_string(&txn).contains(needle),
                    XmlOut::Fragment(_) => false,
                })
            })
            .collect()
    };
    {
        let mut txn = doc.transact_mut();
        for index in doomed.into_iter().rev() {
            fragment.remove_range(&mut txn, index, 1);
        }
    }
    encode_state(&doc)
}

#[cfg(test)]
mod divergence_tests {
    use super::*;

    const ASSET: &str = "asset:mindstream/asset_0f0f0f0f-0000-4000-8000-000000000001";

    #[test]
    fn a_state_contains_itself_and_its_ancestors() {
        let base = editor_state_for_tests("base");
        let newer = append_editor_block_for_tests(&base, 7, "more", None);
        assert!(contains_state(&base, &base));
        assert!(contains_state(&newer, &base));
        assert!(!contains_state(&base, &newer));
        assert!(contains_state(&base, &[]));
    }

    #[test]
    fn a_deletion_the_container_has_not_seen_is_not_contained() {
        let base = append_editor_block_for_tests(&editor_state_for_tests("base"), 7, "gone", None);
        let trimmed = remove_editor_blocks_for_tests(&base, 8, "gone");
        assert!(!contains_state(&base, &trimmed));
        assert!(contains_state(&trimmed, &base));
    }

    #[test]
    fn concurrent_edits_are_not_contained_either_way() {
        let base = editor_state_for_tests("base");
        let desktop = append_editor_block_for_tests(&base, 7, "desktop", None);
        let phone = append_editor_block_for_tests(&base, 8, "phone", None);
        assert!(!contains_state(&desktop, &phone));
        assert!(!contains_state(&phone, &desktop));
        assert!(!contains_state(&desktop, b"not an update"));
    }

    #[test]
    fn only_texts_grown_from_one_start_share_history() {
        let base = init_with_markdown("base");
        let ours = apply_local_edit(&base, "base", "base\nours");
        let theirs = apply_local_edit(&base, "base", "base\ntheirs");
        assert!(share_history(&ours, &theirs));
        let started_apart = init_with_markdown("base");
        assert!(!share_history(&ours, &started_apart));
        assert!(!share_history(&ours, &[]));
    }

    #[test]
    fn live_strings_see_image_sources_and_text_but_not_deleted_blocks() {
        let base = editor_state_for_tests("hello");
        let with_image = append_editor_block_for_tests(&base, 7, "caption", Some(ASSET));
        let strings = live_strings(&with_image);
        assert!(strings.contains("hello"));
        assert!(strings.contains(ASSET));

        let without = remove_editor_blocks_for_tests(&with_image, 8, ASSET);
        assert!(!live_strings(&without).contains(ASSET));
        assert!(live_strings(&[]).is_empty());
    }
}

#[cfg(test)]
mod editor_content_tests {
    use super::*;

    #[test]
    fn only_an_update_with_editor_content_counts() {
        assert!(has_editor_content(&editor_state_for_tests("Hello")));
        assert!(!has_editor_content(&init_with_markdown("# Hello")));
        assert!(!has_editor_content(&[]));
        assert!(!has_editor_content(b"not an update"));
    }
}
