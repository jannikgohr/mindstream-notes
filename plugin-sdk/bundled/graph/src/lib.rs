//! Shipped Graph plugin: notes, their tags and the links between them, as a
//! graph in a tab and around the open note in the sidebar.
//!
//! The plugin picks the notes, tags and colour groups from metadata; the host
//! adds the links between notes from bodies the plugin never sees, and draws
//! the graph. The host keeps `state` (`{ focus? }`) between calls; this plugin
//! holds nothing.
use serde_json::{json, Value};
use std::collections::BTreeSet;

wit_bindgen::generate!({ path: "../../wit", world: "mindstream:plugin/plugin" });
use mindstream::plugin::notes;
use mindstream::plugin::types::NoteMeta;

const DEFAULT_DEPTH: u64 = 1;
const MAX_DEPTH: u64 = 5;
const TAG_PREFIX: &str = "tag:";
const TAB_VIEW: &str = "graph";
/// Between the names in `NoteMeta::folder_path`.
const FOLDER_SEPARATOR: &str = " / ";

fn host<T>(result: Result<T, mindstream::plugin::types::Error>) -> Result<T, String> {
    use mindstream::plugin::types::Error;
    result.map_err(|e| match e {
        Error::Denied(permission) => format!("permission {permission} was not granted"),
        Error::Invalid(message) | Error::Unavailable(message) | Error::Failed(message) => message,
    })
}

/// Where a view is drawn: the sidebar shows what is near the open note, the
/// tab the whole vault. Both can be narrowed to a clicked tag.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Sidebar,
    Tab,
}

struct Graph<'a> {
    input: &'a Value,
}

impl Graph<'_> {
    fn setting(&self, id: &str) -> &Value {
        &self.input["settings"][id]
    }

    fn state(&self) -> &Value {
        &self.input["state"]
    }

    /// A node the view is narrowed to: a clicked tag.
    fn focus(&self) -> Option<&str> {
        self.state()["focus"].as_str()
    }

    fn depth(&self) -> u64 {
        let depth = self.setting("depth");
        depth
            .as_u64()
            .or_else(|| depth.as_str().and_then(|s| s.parse().ok()))
            .unwrap_or(DEFAULT_DEPTH)
            .clamp(1, MAX_DEPTH)
    }

    /// A slider's value as a share of its usual 100.
    fn share(&self, id: &str) -> f64 {
        let value = self.setting(id);
        value
            .as_f64()
            .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
            .unwrap_or(100.0)
            / 100.0
    }

    /// Whether the search setting, if any, finds the note: in its title, its
    /// folders or a tag.
    fn found(&self, note: &NoteMeta, search: &str) -> bool {
        search.is_empty()
            || [&note.title, &note.folder_path]
                .into_iter()
                .chain(&note.tags)
                .any(|text| text.to_lowercase().contains(search))
    }

    /// The note's colour group. By folder, that is its first `levels` folders.
    fn group(&self, note: &NoteMeta, levels: usize) -> Option<String> {
        match self.setting("color-by").as_str().unwrap_or("folder") {
            "folder" => Some(&note.folder_path)
                .filter(|path| !path.is_empty())
                .map(|path| {
                    let folders: Vec<&str> = path.split(FOLDER_SEPARATOR).take(levels).collect();
                    folders.join(FOLDER_SEPARATOR)
                }),
            "tag" => note.tags.iter().min().cloned(),
            _ => None,
        }
    }

    /// The view as JSON text. A vault's nodes and links are written straight
    /// into it: as a tree of values they are several times the size, and a
    /// vault of tens of thousands of notes then outgrows the memory limit.
    fn render(&self, place: Place) -> Result<String, String> {
        let local = place == Place::Sidebar;
        let focus = self.focus();
        // The sidebar draws around the open note or a clicked tag.
        let centre = match (focus, place) {
            (Some(focus), _) => Some(focus),
            (None, Place::Sidebar) => match self.input["activeNoteId"].as_str() {
                Some(active) => Some(active),
                // Nothing to draw around, so no need to read the vault.
                None => {
                    return Ok(json!({
                        "state": state(None),
                        "view": {
                            "type": "text",
                            "tone": "muted",
                            "text": { "key": "view.noActiveNote" },
                        },
                    })
                    .to_string())
                }
            },
            (None, Place::Tab) => None,
        };
        let all = host(notes::all())?;
        let tags = self.setting("tags").as_bool() != Some(false);
        let search = self
            .setting("search")
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_lowercase();

        // The note a local graph is drawn around always shows.
        let shown: Vec<&NoteMeta> = all
            .iter()
            .filter(|note| self.found(note, &search) || centre == Some(note.id.as_str()))
            .collect();
        // One step from the open note are its own tags, one step from a clicked
        // tag is no other tag. Further out, links the plugin does not know may
        // lead to any tag.
        let near: Option<Vec<&str>> = match centre {
            Some(centre) if local && self.depth() == 1 => {
                Some(match centre.strip_prefix(TAG_PREFIX) {
                    Some(tag) => vec![tag],
                    None => shown
                        .iter()
                        .filter(|note| note.id == centre)
                        .flat_map(|note| note.tags.iter().map(String::as_str))
                        .collect(),
                })
            }
            _ => None,
        };
        let drawn = |tag: &&str| near.as_ref().is_none_or(|near| near.contains(tag));
        let mut out = String::with_capacity(shown.len() * 128);
        out.push_str(r#"{"state":"#);
        out.push_str(&state(focus).to_string());
        out.push_str(r#","view":{"type":"stack","children":[{"nodes":["#);
        let levels = folder_levels(&all);
        let mut tag_names = BTreeSet::new();
        for (i, note) in shown.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(r#"{"id":"#);
            out.push_str(&quoted(&note.id));
            if let Some(group) = self.group(note, levels) {
                out.push_str(r#","group":"#);
                out.push_str(&quoted(&group));
            }
            out.push('}');
            if tags {
                tag_names.extend(note.tags.iter().map(String::as_str).filter(drawn));
            }
        }
        // A tag comes from a shown note, so it always follows a node.
        for tag in &tag_names {
            out.push(',');
            out.push_str(r#"{"id":"#);
            out.push_str(&quoted(&format!("{TAG_PREFIX}{tag}")));
            out.push_str(r#","label":"#);
            out.push_str(&quoted(&format!("#{tag}")));
            out.push('}');
        }
        out.push_str(r#"],"links":["#);
        let mut first = true;
        if tags {
            for note in &shown {
                for tag in note.tags.iter().map(String::as_str).filter(drawn) {
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    out.push('[');
                    out.push_str(&quoted(&note.id));
                    out.push(',');
                    out.push_str(&quoted(&format!("{TAG_PREFIX}{tag}")));
                    out.push(']');
                }
            }
        }
        out.push_str("],");

        let mut graph = json!({
            "type": "graph",
            "depth": self.depth(),
            "orphans": self.setting("orphans").as_bool() != Some(false),
            "directions": self.setting("directions").as_bool() != Some(false),
            "forces": {
                "centre": self.share("center-force"),
                "repel": self.share("repel-force"),
                "link": self.share("link-force"),
                "linkDistance": self.share("link-distance") * 40.0,
            },
            "onSelect": "open",
        });
        if let Some(centre) = centre {
            graph["focus"] = json!(centre);
        }
        // A clicked tag narrows the view; this leads back out of it.
        if focus.is_some() {
            graph["action"] = json!({
                "label": { "key": if local { "view.showLocal" } else { "view.showVault" } },
                "on": { "event": "unfocus" },
            });
        }

        // The rest of the graph's fields follow its nodes and links.
        out.push_str(&graph.to_string()[1..]);
        out.push_str("]}}");
        Ok(out)
    }

    fn on_event(&self) -> Result<Value, String> {
        let value = self.input["value"].as_str().unwrap_or_default();
        match self.input["event"].as_str().unwrap_or_default() {
            "unfocus" => Ok(json!({ "state": state(None) })),
            "open" if value.starts_with(TAG_PREFIX) => Ok(json!({ "state": state(Some(value)) })),
            "open" => {
                let note = host(notes::get(value))?.ok_or("no such note")?;
                Ok(json!({
                    "state": state(self.focus()),
                    "effect": { "effect": "openNote", "noteId": note.id, "preview": true },
                }))
            }
            "open-graph" => Ok(json!({ "state": state(self.focus()), "effect": open_tab() })),
            other => Err(format!("unknown event {other}")),
        }
    }
}

/// How many folders deep notes are coloured by folder. One folder at the top,
/// as an import leaves it, would give every note one colour, so the folders in
/// it count then. Notes in no folder have no colour and don't matter.
fn folder_levels(notes: &[NoteMeta]) -> usize {
    let mut tops = notes
        .iter()
        .filter(|note| !note.folder_path.is_empty())
        .filter_map(|note| note.folder_path.split(FOLDER_SEPARATOR).next());
    let first = tops.next();
    if tops.all(|top| Some(top) == first) {
        2
    } else {
        1
    }
}

/// A string as JSON, quoted and escaped.
fn quoted(text: &str) -> String {
    Value::from(text).to_string()
}

fn state(focus: Option<&str>) -> Value {
    match focus {
        Some(focus) => json!({ "focus": focus }),
        None => json!({}),
    }
}

fn open_tab() -> Value {
    json!({ "effect": "openTabView", "viewId": TAB_VIEW })
}

struct Plugin;
impl Guest for Plugin {
    fn invoke(export: String, input: String) -> Result<String, String> {
        let input: Value = serde_json::from_str(&input).map_err(|e| e.to_string())?;
        let graph = Graph { input: &input };
        let output = match export.as_str() {
            "$exports" => json!(["render", "renderTab", "onEvent", "openGraph"]),
            "render" => return graph.render(Place::Sidebar),
            "renderTab" => return graph.render(Place::Tab),
            "onEvent" => graph.on_event()?,
            "openGraph" => open_tab(),
            _ => return Err(format!("unknown export {export}")),
        };
        Ok(output.to_string())
    }
}
export!(Plugin);
