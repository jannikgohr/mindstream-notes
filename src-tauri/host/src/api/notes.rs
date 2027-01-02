//! What the local API can do, for a token and no further. A folder or note
//! the token does not reach is answered like one that does not exist.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::Query;
use axum::http::{Method, StatusCode, Uri};
use mindstream_storage_core::assets::{self, ImportPdfNote};
use mindstream_storage_core::collections::{self, Collection, CreateCollection};
use mindstream_storage_core::notes::{self, CreateNote, NoteKind, NoteSummary, UpdateNote};
use mindstream_storage_core::search::{self, SearchFilters, MAX_HITS};
use mindstream_storage_core::serde_helpers::double_option;
use mindstream_storage_core::yrs_doc::{self, folio};
use mindstream_storage_core::{history, pdf_text, spaces};
use rusqlite::{named_params, Connection};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use super::drawing::{self, Direction, Edge, Edit, Node, Scene};
use super::files;
use super::paper::{self, Paper};
use super::{pdf, REASON_TOO_LARGE};
use crate::api_tokens::{Permission, Token};
use crate::db::Db;
use crate::error::{AppError, AppResult};

pub const REASON_PERMISSION: &str = "permission_missing";
pub const REASON_READ_ONLY: &str = "read_only";
pub const REASON_NOT_EDITABLE: &str = "not_editable";
const VIEW_ONLY: &str = "the folder is shared with this account to view only";
pub const REASON_STALE: &str = "stale_note";
pub const REASON_TEXT_NOT_FOUND: &str = "text_not_found";
pub const REASON_TEXT_REPEATED: &str = "text_repeated";

/// A program that edits a note many times in a row keeps one version in this
/// time, or it would push the user's own versions out of the note's history.
const VERSION_GAP: Duration = Duration::from_secs(600);

/// Of a request that is not a file.
const MAX_JSON: usize = 5 * 1024 * 1024;

/// The longer side of a drawing if nobody says how large it should be.
const PICTURE_SIDE: u32 = 1600;

pub struct Call<'a> {
    pub method: &'a Method,
    pub uri: &'a Uri,
    pub body: &'a [u8],
}

pub struct Answer {
    pub status: StatusCode,
    pub body: Value,
    /// The call changed something. These notes have other content than before.
    pub edited: Option<Vec<String>>,
    /// Work that takes long and does not need the vault.
    later: Option<Later>,
}

type Later = Box<dyn FnOnce(&mut Value) -> AppResult<()> + Send>;

impl Answer {
    fn read(body: Value) -> Self {
        Self {
            status: StatusCode::OK,
            body,
            edited: None,
            later: None,
        }
    }

    /// Like [`Self::read`], with `body` as what `later` makes of it.
    fn read_later(
        body: Value,
        later: impl FnOnce(&mut Value) -> AppResult<()> + Send + 'static,
    ) -> Self {
        Self {
            later: Some(Box::new(later)),
            ..Self::read(body)
        }
    }

    /// Called without the vault's connection.
    pub fn finish(mut self) -> AppResult<Self> {
        if let Some(later) = self.later.take() {
            later(&mut self.body)?;
        }
        Ok(self)
    }

    fn changed(status: StatusCode, body: Value, notes: Vec<String>) -> Self {
        Self {
            status,
            body,
            edited: Some(notes),
            later: None,
        }
    }
}

/// The notes that were last changed through the API: the revision that made,
/// and when a version was last kept.
#[derive(Default)]
pub struct OwnEdits(Mutex<HashMap<String, (i64, Instant)>>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    folder_id: Option<String>,
    tag: Option<String>,
    /// The whole title, as it is written.
    title: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchQuery {
    q: String,
    folder_id: Option<String>,
    tag: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewFolder {
    name: String,
    parent_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewNote {
    title: Option<String>,
    content: Option<String>,
    folder_id: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextEdit {
    old_str: String,
    new_str: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    title: Option<String>,
    content: Option<String>,
    revision: Option<i64>,
    #[serde(default)]
    edits: Vec<TextEdit>,
    append: Option<String>,
    tags: Option<Vec<String>>,
    /// `null` is the top of the vault.
    #[serde(default, deserialize_with = "double_option")]
    folder_id: Option<Option<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FromPage {
    from_page: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewPdf {
    title: Option<String>,
    folder_id: Option<String>,
    /// With commas between them.
    tags: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewDrawing {
    title: Option<String>,
    folder_id: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    nodes: Vec<Node>,
    #[serde(default)]
    edges: Vec<Edge>,
    direction: Option<Direction>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewImage {
    alt: Option<String>,
    /// Text of the note that the image goes below.
    after: Option<String>,
}

/// Every route of the API.
pub fn answer(
    conn: &mut Connection,
    token: &Token,
    own: &OwnEdits,
    call: &Call,
) -> AppResult<Answer> {
    use Permission::{Read, Trash, Write};
    let path: Vec<&str> = call.uri.path().trim_matches('/').split('/').collect();
    let needs = |permissions: &[Permission]| {
        for permission in permissions {
            if !token.may(*permission) {
                return refused(
                    REASON_PERMISSION,
                    format!("this token lacks the permission {}", json!(permission)),
                );
            }
        }
        Ok(())
    };
    match (call.method, &path[..]) {
        (&Method::GET, ["v1"]) => {
            let reach = Reach::of(conn, token)?;
            let tops = reach.folders.iter().filter(|f| reach.parent(f).is_none());
            Ok(Answer::read(json!({
                "token": {
                    "name": token.name,
                    "permissions": token.permissions,
                    "expires": token.expires.map(mindstream_storage_core::time::to_rfc3339),
                },
                "whole_vault": reach.whole_vault,
                "folders": tops.map(|f| reach.folder(f)).collect::<Vec<_>>(),
            })))
        }
        (&Method::GET, ["v1", "folders"]) => {
            needs(&[Read])?;
            let reach = Reach::of(conn, token)?;
            let folders: Vec<_> = reach.folders.iter().map(|f| reach.folder(f)).collect();
            Ok(Answer::read(json!({ "folders": folders })))
        }
        (&Method::POST, ["v1", "folders"]) => {
            needs(&[Write])?;
            create_folder(conn, &Reach::of(conn, token)?, parse(call.body)?)
        }
        (&Method::GET, ["v1", "notes"]) => {
            needs(&[Read])?;
            list(conn, &Reach::of(conn, token)?, query(call.uri)?)
        }
        (&Method::POST, ["v1", "notes"]) => {
            needs(&[Write])?;
            create(conn, &Reach::of(conn, token)?, parse(call.body)?)
        }
        (&Method::GET, ["v1", "notes", id]) => {
            needs(&[Read])?;
            let reach = Reach::of(conn, token)?;
            reach.note(conn, id)?;
            let note = notes::load(conn, id)?;
            let mut body = reach.summary(&note.summary);
            body["content"] = json!(note.body);
            body["revision"] = json!(note.revision);
            if let Some((_, why)) = reach.is_fixed(&note.summary) {
                body["not_editable_because"] = json!(why);
            }
            if note.summary.note_kind == NoteKind::Freeform {
                let scene = Scene::read(&note.yrs_state);
                let files = yrs_doc::map_as_json(&note.yrs_state, drawing::FILES);
                body["content"] = json!(scene.all_text());
                body["drawing"] = scene.outline(&files);
                return Ok(Answer::read(body));
            }
            let FromPage { from_page } = query(call.uri)?;
            if !paper::is_paper(note.summary.note_kind) {
                return Ok(Answer::read(body));
            }
            let paper = Paper::load(conn, id)?;
            Ok(Answer::read_later(body, move |body| {
                let found = match paper.text(from_page.unwrap_or(1)) {
                    Err(AppError::InvalidArg(why)) => {
                        body["content"] = json!(format!("(No text: {why})"));
                        return Ok(());
                    }
                    found => found?,
                };
                body["content"] = json!(found.text);
                body["pages"] = json!(found.pages);
                body["next_page"] = json!(found.next_page);
                Ok(())
            }))
        }
        (&Method::PATCH, ["v1", "notes", id]) => {
            needs(&[Read, Write])?;
            let reach = Reach::of(conn, token)?;
            change(conn, &reach, own, id, parse(call.body)?)
        }
        (&Method::DELETE, ["v1", "notes", id]) => {
            needs(&[Trash])?;
            let reach = Reach::of(conn, token)?;
            reach.writable(&reach.note(conn, id)?.space_id)?;
            notes::trash(conn, id)?;
            Ok(Answer::changed(
                StatusCode::OK,
                json!({ "id": id, "trashed": true }),
                vec![],
            ))
        }
        (&Method::GET, ["v1", "notes", id, "images", image]) => {
            needs(&[Read])?;
            Reach::of(conn, token)?.note(conn, id)?;
            // Any other note's image would load too if it is in the same space.
            if !assets::shown_by(conn, id)?.contains(*image) {
                return Err(AppError::NotFound(format!(
                    "the note shows no image {image}"
                )));
            }
            let image = assets::load_for_note(conn, id, image)?;
            let size = query(call.uri)?;
            Ok(Answer::read_later(Value::Null, move |body| {
                *body = files::picture(&image.bytes, &image.summary.mime_type, &size)?;
                Ok(())
            }))
        }
        (&Method::POST, ["v1", "notes", id, "images"]) => {
            needs(&[Read, Write])?;
            let reach = Reach::of(conn, token)?;
            add_image(conn, &reach, own, id, query(call.uri)?, call.body)
        }
        (&Method::GET, ["v1", "notes", id, "pages", page]) => {
            needs(&[Read])?;
            let note = Reach::of(conn, token)?.note(conn, id)?;
            if note.note_kind == NoteKind::Freeform {
                return draw(conn, id, page, query(call.uri)?);
            }
            if !paper::is_paper(note.note_kind) {
                return invalid("only handwritten notes, PDFs and drawings have pages");
            }
            let size = query(call.uri)?;
            let (paper, page) = (Paper::load(conn, id)?, page.to_string());
            Ok(Answer::read_later(Value::Null, move |body| {
                *body = paper.picture(&page, &size)?;
                Ok(())
            }))
        }
        (&Method::POST, ["v1", "pdfs"]) => {
            needs(&[Write])?;
            add_pdf(conn, &Reach::of(conn, token)?, query(call.uri)?, call.body)
        }
        (&Method::POST, ["v1", "drawings"]) => {
            needs(&[Write])?;
            add_drawing(conn, &Reach::of(conn, token)?, parse(call.body)?)
        }
        (&Method::PATCH, ["v1", "drawings", id]) => {
            needs(&[Read, Write])?;
            let reach = Reach::of(conn, token)?;
            edit_drawing(conn, &reach, own, id, parse(call.body)?)
        }
        (&Method::GET, ["v1", "search"]) => {
            needs(&[Read])?;
            find(conn, &Reach::of(conn, token)?, query(call.uri)?)
        }
        _ => Err(AppError::NotFound(format!(
            "the API has no {} {}",
            call.method,
            call.uri.path()
        ))),
    }
}

pub(super) fn refused<T>(reason: &'static str, message: impl Into<String>) -> AppResult<T> {
    Err(AppError::Refused {
        reason,
        message: message.into(),
    })
}

pub(super) fn invalid<T>(message: impl Into<String>) -> AppResult<T> {
    Err(AppError::InvalidArg(message.into()))
}

fn parse<T: DeserializeOwned>(body: &[u8]) -> AppResult<T> {
    if body.len() > MAX_JSON {
        return refused(REASON_TOO_LARGE, "a request can hold at most 5 MB of text");
    }
    serde_json::from_slice(body).or_else(|err| invalid(format!("the request body: {err}")))
}

fn query<T: DeserializeOwned>(uri: &Uri) -> AppResult<T> {
    match Query::try_from_uri(uri) {
        Ok(Query(query)) => Ok(query),
        Err(err) => invalid(err.body_text()),
    }
}

/// The part of the vault a token reaches. What is in the trash is not in it.
struct Reach {
    whole_vault: bool,
    /// A folder comes after the one it is in.
    folders: Vec<Collection>,
    /// From the topmost folder in reach on, by folder ID.
    paths: HashMap<String, String>,
    read_only_spaces: HashSet<String>,
}

impl Reach {
    fn of(conn: &Connection, token: &Token) -> AppResult<Self> {
        let mut inside: HashMap<Option<String>, Vec<Collection>> = HashMap::new();
        for folder in collections::list(conn)? {
            let parent = folder.parent_collection_id.clone();
            inside.entry(parent).or_default().push(folder);
        }
        let named: Option<HashSet<&str>> = token
            .folders
            .as_ref()
            .map(|folders| folders.iter().map(|folder| folder.id.as_str()).collect());
        let sql = format!(
            "SELECT id FROM spaces WHERE {}",
            spaces::read_only_sql("spaces.id")
        );
        let mut reach = Self {
            whole_vault: named.is_none(),
            folders: Vec::new(),
            paths: HashMap::new(),
            read_only_spaces: conn
                .prepare(&sql)?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?,
        };
        let mut next: Vec<(Collection, Option<String>)> = Vec::new();
        let mut enter = |parent: Option<String>, path: Option<String>, next: &mut Vec<_>| {
            let folders = inside.remove(&parent).unwrap_or_default();
            next.extend(folders.into_iter().rev().map(|f| (f, path.clone())));
        };
        enter(None, None, &mut next);
        while let Some((folder, above)) = next.pop() {
            if folder.trashed {
                continue;
            }
            let path = match (above, &named) {
                (Some(above), _) => Some(format!("{above}/{}", folder.name)),
                (None, None) => Some(folder.name.clone()),
                (None, Some(named)) => named
                    .contains(folder.id.as_str())
                    .then(|| folder.name.clone()),
            };
            enter(Some(folder.id.clone()), path.clone(), &mut next);
            if let Some(path) = path {
                reach.paths.insert(folder.id.clone(), path);
                reach.folders.push(folder);
            }
        }
        Ok(reach)
    }

    fn holds(&self, folder: Option<&str>) -> bool {
        folder.map_or(self.whole_vault, |id| self.paths.contains_key(id))
    }

    fn parent<'a>(&self, folder: &'a Collection) -> Option<&'a str> {
        let parent = folder.parent_collection_id.as_deref();
        parent.filter(|id| self.paths.contains_key(*id))
    }

    fn folder(&self, folder: &Collection) -> Value {
        json!({
            "id": folder.id,
            "name": folder.name,
            "path": self.paths[&folder.id],
            "parent_id": self.parent(folder),
            "can_write": !self.read_only_spaces.contains(&folder.space_id),
        })
    }

    fn folder_by_id(&self, id: &str) -> AppResult<&Collection> {
        let found = self.folders.iter().find(|folder| folder.id == id);
        found.ok_or_else(|| AppError::NotFound(format!("there is no folder {id}")))
    }

    fn note(&self, conn: &Connection, id: &str) -> AppResult<NoteSummary> {
        match notes::summary(conn, id) {
            Ok(note) if !note.trashed && self.holds(note.parent_collection_id.as_deref()) => {
                Ok(note)
            }
            Ok(_) | Err(AppError::NotFound(_)) => {
                Err(AppError::NotFound(format!("there is no note {id}")))
            }
            Err(err) => Err(err),
        }
    }

    fn summary(&self, note: &NoteSummary) -> Value {
        let folder = note.parent_collection_id.as_ref();
        json!({
            "id": note.id,
            "title": note.title,
            "kind": note.note_kind,
            "folder_id": folder,
            "folder": folder.and_then(|id| self.paths.get(id)),
            "tags": note.tags,
            "created": note.created,
            "modified": note.modified,
            "editable": self.is_fixed(note).is_none(),
        })
    }

    /// The reason and the words for it if the note's content cannot change.
    fn is_fixed(&self, note: &NoteSummary) -> Option<(&'static str, &'static str)> {
        let fixed = self.text_is_fixed(note)?;
        (note.note_kind != NoteKind::Freeform || fixed.0 == REASON_READ_ONLY).then_some(fixed)
    }

    /// The same for its text.
    fn text_is_fixed(&self, note: &NoteSummary) -> Option<(&'static str, &'static str)> {
        if self.read_only_spaces.contains(&note.space_id) {
            Some((REASON_READ_ONLY, VIEW_ONLY))
        } else if note.folio {
            None
        } else if note.note_kind.is_markdown() {
            Some((
                REASON_NOT_EDITABLE,
                "the note is kept for the classic editor. To let programs edit its text, its \
                 owner turns on \"Folio editor for new notes\" in the app's settings and then \
                 picks \"Convert to Folio note\" in the note's menu",
            ))
        } else if note.note_kind == NoteKind::Freeform {
            Some((
                REASON_NOT_EDITABLE,
                "the note is a drawing. Change it with edit_drawing, which is PATCH \
                 /v1/drawings/{id} in the API",
            ))
        } else {
            Some((
                REASON_NOT_EDITABLE,
                "only the text of Markdown notes can be edited",
            ))
        }
    }

    fn writable(&self, space: &str) -> AppResult<()> {
        if self.read_only_spaces.contains(space) {
            return refused(REASON_READ_ONLY, VIEW_ONLY);
        }
        Ok(())
    }

    /// The folder something new goes to: the one named, or the only one a
    /// token is for. `None` is the top of the vault.
    fn target(&self, wanted: Option<&str>) -> AppResult<Option<String>> {
        let folder = match wanted {
            Some(id) => self.folder_by_id(id)?,
            None if self.whole_vault => return Ok(None),
            None => {
                let mut tops = self.folders.iter().filter(|f| self.parent(f).is_none());
                match (tops.next(), tops.next()) {
                    (Some(only), None) => only,
                    (None, _) => {
                        return Err(AppError::NotFound(
                            "the folders of this token are not in the vault, or in its trash"
                                .into(),
                        ))
                    }
                    _ => return invalid("name a folder, as this token is for more than one"),
                }
            }
        };
        self.writable(&folder.space_id)?;
        Ok(Some(folder.id.clone()))
    }

    /// What a list or a search looks through: the folder named and all in
    /// it, or everything in reach. `None` is the whole vault.
    fn within(&self, folder: Option<&str>) -> AppResult<Option<Vec<String>>> {
        let Some(top) = folder else {
            let all = || self.folders.iter().map(|f| f.id.clone()).collect();
            return Ok((!self.whole_vault).then(all));
        };
        let mut found = HashSet::from([self.folder_by_id(top)?.id.as_str()]);
        for folder in &self.folders {
            let parent = folder.parent_collection_id.as_deref();
            if parent.is_some_and(|id| found.contains(id)) {
                found.insert(&folder.id);
            }
        }
        Ok(Some(found.into_iter().map(String::from).collect()))
    }
}

fn create_folder(conn: &Connection, reach: &Reach, new: NewFolder) -> AppResult<Answer> {
    let name = title(&new.name)?;
    let parent_collection_id = reach.target(new.parent_id.as_deref())?;
    let above = parent_collection_id
        .as_ref()
        .and_then(|id| reach.paths.get(id));
    let path = above.map_or_else(|| name.clone(), |above| format!("{above}/{name}"));
    let input = CreateCollection {
        name,
        parent_collection_id: parent_collection_id.clone(),
    };
    let folder = collections::create(conn, input)?;
    let body = json!({
        "id": folder.id,
        "name": folder.name,
        "path": path,
        "parent_id": parent_collection_id,
        "can_write": true,
    });
    Ok(Answer::changed(StatusCode::CREATED, body, vec![]))
}

fn list(conn: &Connection, reach: &Reach, query: ListQuery) -> AppResult<Answer> {
    let within = reach.within(query.folder_id.as_deref())?;
    let limit = query.limit.unwrap_or(50).clamp(1, MAX_HITS);
    let offset = query.offset.unwrap_or(0);
    // A note at the top of the vault, or in a folder that is not in the trash.
    let folders = within.unwrap_or_else(|| reach.paths.keys().cloned().collect());
    let at_top = reach.whole_vault && query.folder_id.is_none();
    let mut ids: Vec<String> = conn
        .prepare(
            "SELECT n.id FROM notes n
              WHERE n.trashed_at IS NULL
                AND (n.parent_collection_id IN (SELECT value FROM json_each(:folders))
                     OR (:at_top AND n.parent_collection_id IS NULL))
                AND (:tag IS NULL OR EXISTS (
                    SELECT 1 FROM note_tags t WHERE t.note_id = n.id
                       AND (t.tag = :tag OR substr(t.tag, 1, length(:tag) + 1) = :tag || '/')))
                AND (:title IS NULL OR n.title = :title)
              ORDER BY n.modified DESC, n.id LIMIT :limit OFFSET :offset",
        )?
        .query_map(
            named_params! {
                ":folders": json!(folders).to_string(),
                ":at_top": at_top,
                ":tag": query.tag,
                ":title": query.title,
                ":limit": (limit + 1) as i64,
                ":offset": i64::try_from(offset).unwrap_or(i64::MAX),
            },
            |row| row.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?;
    let more = ids.len() > limit;
    ids.truncate(limit);
    let mut found = Vec::new();
    for id in &ids {
        found.push(reach.summary(&notes::summary(conn, id)?));
    }
    Ok(Answer::read(json!({
        "notes": found,
        "next_offset": more.then(|| offset + limit),
    })))
}

fn find(conn: &Connection, reach: &Reach, query: SearchQuery) -> AppResult<Answer> {
    let filters = SearchFilters {
        tags: query.tag.into_iter().collect(),
        folders: reach.within(query.folder_id.as_deref())?,
        ..Default::default()
    };
    let limit = query.limit.unwrap_or(20).clamp(1, MAX_HITS);
    let hits = search::search(conn, &query.q, &filters)?;
    let found: Vec<_> = hits
        .iter()
        .take(limit)
        .map(|hit| {
            let mut note = reach.summary(&hit.note);
            note["snippet"] = json!(hit.snippet);
            note
        })
        .collect();
    Ok(Answer::read(json!({
        "notes": found,
        "more": hits.len() > limit,
    })))
}

fn title(text: &str) -> AppResult<String> {
    // A line break would show in no place that draws a title.
    let title = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return invalid("the title or name is empty");
    }
    Ok(title)
}

fn tags(wanted: &[String]) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in wanted {
        let tag = tag.trim().trim_start_matches('#').to_string();
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    tags
}

fn changed_note(
    conn: &Connection,
    reach: &Reach,
    status: StatusCode,
    id: &str,
    content: bool,
) -> AppResult<Answer> {
    let note = notes::load(conn, id)?;
    let mut body = reach.summary(&note.summary);
    body["revision"] = json!(note.revision);
    let edited = content.then(|| id.to_string()).into_iter().collect();
    Ok(Answer::changed(status, body, edited))
}

fn create(conn: &Connection, reach: &Reach, new: NewNote) -> AppResult<Answer> {
    let parent_collection_id = reach.target(new.folder_id.as_deref())?;
    // As the editor writes it, so that the first text edit finds what a read
    // shows.
    let body = new.content.unwrap_or_default();
    let body = folio::body(&folio::seed(&body)).unwrap_or(body);
    let note = notes::create(
        conn,
        CreateNote {
            title: new.title.as_deref().map(title).transpose()?,
            body: Some(body),
            parent_collection_id,
            note_kind: None,
            tags: tags(&new.tags),
            plugin_data: None,
            folio: true,
        },
    )?;
    changed_note(conn, reach, StatusCode::CREATED, &note.summary.id, false)
}

fn change(
    conn: &mut Connection,
    reach: &Reach,
    own: &OwnEdits,
    id: &str,
    change: Change,
) -> AppResult<Answer> {
    reach.writable(&reach.note(conn, id)?.space_id)?;
    let folder = match &change.folder_id {
        None => None,
        Some(None) if !reach.whole_vault => {
            return invalid("this token does not reach the top of the vault")
        }
        Some(None) => Some(None),
        Some(Some(id)) => Some(reach.target(Some(id))?),
    };
    let edits_text = !change.edits.is_empty() || change.append.is_some();
    if change.content.is_some() && edits_text {
        return invalid("send either the whole content or edits to it");
    }
    let note = notes::load(conn, id)?;
    let (mut body, mut state) = (None, None);
    if change.content.is_some() || edits_text {
        if let Some((reason, why)) = reach.text_is_fixed(&note.summary) {
            return refused(reason, why);
        }
        let text = match change.content {
            Some(text) => {
                ensure_latest(change.revision, note.revision)?;
                text
            }
            None => edited(&note.body, &change.edits, change.append.as_deref())?,
        };
        let edited = folio::edit(&note.yrs_state, &text).ok_or_else(|| {
            AppError::InvalidArg("the note's content cannot be read or takes no such text".into())
        })?;
        body = folio::body(&edited);
        state = Some(edited);
    }
    let writes_text = state.is_some();
    if writes_text {
        keep_version(conn, own, id, note.revision)?;
    }
    let saved = notes::update(
        conn,
        UpdateNote {
            id: id.into(),
            title: change.title.as_deref().map(title).transpose()?,
            body,
            parent_collection_id: folder,
            position: None,
            tags: change.tags.as_deref().map(tags),
            yrs_state: state,
            base_revision: Some(note.revision),
            payload_schema: None,
        },
    )?;
    if let (true, Ok(mut own)) = (writes_text, own.0.lock()) {
        if let Some((revision, _)) = own.get_mut(id) {
            *revision = saved.revision;
        }
    }
    changed_note(conn, reach, StatusCode::OK, id, writes_text)
}

fn add_pdf(conn: &Connection, reach: &Reach, new: NewPdf, body: &[u8]) -> AppResult<Answer> {
    let parent_collection_id = reach.target(new.folder_id.as_deref())?;
    let bytes = files::sent(body)?;
    pdf::open(bytes.clone())?;
    let wanted: Vec<_> = new.tags.iter().flat_map(|tags| tags.split(',')).collect();
    let made = assets::import_pdf_note_inner(
        conn,
        ImportPdfNote {
            title: Some(title(new.title.as_deref().unwrap_or("PDF"))?),
            parent_collection_id,
            bytes,
            tags: tags(&wanted.into_iter().map(String::from).collect::<Vec<_>>()),
        },
    )?;
    changed_note(conn, reach, StatusCode::CREATED, &made.summary.id, false)
}

fn add_drawing(conn: &mut Connection, reach: &Reach, new: NewDrawing) -> AppResult<Answer> {
    let parent_collection_id = reach.target(new.folder_id.as_deref())?;
    if new.nodes.is_empty() {
        return invalid("a new drawing needs at least one node");
    }
    let mut scene = Scene::read(&[]);
    scene.edit(Edit {
        nodes: new.nodes,
        edges: new.edges,
        direction: new.direction,
        ..Default::default()
    })?;
    let note = notes::create(
        conn,
        CreateNote {
            title: Some(title(new.title.as_deref().unwrap_or("Drawing"))?),
            body: None,
            parent_collection_id,
            note_kind: Some(NoteKind::Freeform),
            tags: tags(&new.tags),
            plugin_data: None,
            folio: false,
        },
    )?;
    let id = &note.summary.id;
    save_drawing(conn, id, note.revision, scene.write(&[]))?;
    changed_note(conn, reach, StatusCode::CREATED, id, false)
}

fn edit_drawing(
    conn: &mut Connection,
    reach: &Reach,
    own: &OwnEdits,
    id: &str,
    edit: Edit,
) -> AppResult<Answer> {
    let summary = reach.note(conn, id)?;
    if summary.note_kind != NoteKind::Freeform {
        return invalid("the note is no drawing");
    }
    reach.writable(&summary.space_id)?;
    let note = notes::load(conn, id)?;
    let mut scene = Scene::read(&note.yrs_state);
    scene.edit(edit)?;
    keep_version(conn, own, id, note.revision)?;
    let revision = save_drawing(conn, id, note.revision, scene.write(&note.yrs_state))?;
    if let Ok(mut own) = own.0.lock() {
        if let Some((last, _)) = own.get_mut(id) {
            *last = revision;
        }
    }
    changed_note(conn, reach, StatusCode::OK, id, true)
}

fn save_drawing(conn: &mut Connection, id: &str, read: i64, state: Vec<u8>) -> AppResult<i64> {
    let change = UpdateNote {
        id: id.into(),
        title: None,
        body: None,
        parent_collection_id: None,
        position: None,
        tags: None,
        yrs_state: Some(state),
        base_revision: Some(read),
        payload_schema: None,
    };
    Ok(notes::update(conn, change)?.revision)
}

/// A drawing is one page.
fn draw(conn: &Connection, id: &str, page: &str, size: files::Size) -> AppResult<Answer> {
    if page != "1" {
        return invalid("a drawing has one page");
    }
    let state = notes::load(conn, id)?.yrs_state;
    let scene = Scene::read(&state);
    if scene.is_empty() {
        return invalid("the drawing is empty");
    }
    let mut images = HashMap::new();
    for (file, kept) in yrs_doc::map_as_json(&state, drawing::FILES) {
        let asset = kept["assetId"].as_str();
        let found = asset.map(|asset| assets::load_for_note(conn, id, asset));
        let data = match found {
            Some(Ok(asset)) => files::as_address(&asset.summary.mime_type, &asset.bytes),
            Some(Err(AppError::NotFound(_))) => continue,
            Some(Err(err)) => return Err(err),
            // From before a drawing's images were attachments.
            None => kept["dataURL"].as_str().unwrap_or_default().into(),
        };
        images.insert(file, data);
    }
    Ok(Answer::read_later(Value::Null, move |body| {
        let svg = scene.svg(&state, |file| images.get(file).cloned());
        *body = files::picture(svg.as_bytes(), "image/svg+xml", &size.or(PICTURE_SIDE))?;
        Ok(())
    }))
}

/// Before a search, have the text of the notes in reach that it cannot find
/// by their text yet. Gives how many are still without it.
pub fn index(db: &Db, token: &Token) -> AppResult<usize> {
    if !token.may(Permission::Read) {
        return Ok(0);
    }
    let missing = db.with_conn(|conn| -> AppResult<Vec<String>> {
        let mut missing = pdf_text::notes_missing_text(conn)?;
        if !missing.is_empty() {
            let reach = Reach::of(conn, token)?;
            missing.retain(|id| reach.note(conn, id).is_ok());
        }
        Ok(missing)
    })?;
    paper::index(db, &missing)
}

fn add_image(
    conn: &mut Connection,
    reach: &Reach,
    own: &OwnEdits,
    id: &str,
    new: NewImage,
    body: &[u8],
) -> AppResult<Answer> {
    let summary = reach.note(conn, id)?;
    if let Some((reason, why)) = reach.text_is_fixed(&summary) {
        return refused(reason, why);
    }
    let note = notes::load(conn, id)?;
    let after = new.after.as_deref().map(str::trim);
    let place = match after.filter(|after| !after.is_empty()) {
        None => None,
        Some(after) => {
            let end = passage(&note.body, after)? + after.len();
            let rest = note.body[end..].find("\n\n");
            Some(rest.map_or(note.body.len(), |rest| end + rest))
        }
    };
    let file = files::sent(body)?;
    let mime = files::image_type(&file)?;
    let image = assets::store_deduped(conn, id, mime, &file)?.id;
    let alt: String = new
        .alt
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['[', ']', '\\'], "");
    let markdown = format!("![{alt}](asset:mindstream/{image})");
    let change = match place {
        None => json!({ "append": markdown }),
        Some(at) => {
            let (above, below) = note.body.split_at(at);
            let content = format!("{}\n\n{markdown}{below}", above.trim_end());
            json!({ "content": content, "revision": note.revision })
        }
    };
    let mut answer = self::change(conn, reach, own, id, parse(change.to_string().as_bytes())?)?;
    answer.status = StatusCode::CREATED;
    answer.body["image_id"] = json!(image);
    Ok(answer)
}

/// Whole new content replaces what its writer has read, and nothing newer.
fn ensure_latest(read: Option<i64>, now: i64) -> AppResult<()> {
    match read {
        None => invalid("new content needs the revision of the note it was made from"),
        Some(read) if read != now => refused(
            REASON_STALE,
            "the note has changed since that revision; read it again",
        ),
        Some(_) => Ok(()),
    }
}

fn edited(body: &str, edits: &[TextEdit], append: Option<&str>) -> AppResult<String> {
    let mut text = body.to_string();
    for edit in edits {
        if edit.old_str.is_empty() {
            return invalid("an edit names no text to replace; use append to add text");
        }
        passage(&text, &edit.old_str)?;
        text = text.replacen(&edit.old_str, &edit.new_str, 1);
    }
    if let Some(append) = append {
        let above = text.trim_end_matches('\n');
        text = match above {
            "" => append.to_string(),
            above => format!("{above}\n\n{append}"),
        };
    }
    Ok(text)
}

/// Where the one place is that says `wanted`.
fn passage(text: &str, wanted: &str) -> AppResult<usize> {
    let mut found = text.match_indices(wanted);
    match (found.next(), found.count()) {
        (Some((at, _)), 0) => Ok(at),
        (None, _) => refused(
            REASON_TEXT_NOT_FOUND,
            format!("the note does not contain {wanted:?}"),
        ),
        (Some(_), more) => refused(
            REASON_TEXT_REPEATED,
            format!(
                "the note contains {wanted:?} {} times; include more of the text around it",
                more + 1
            ),
        ),
    }
}

/// Keep the note as it is in its history, before the API writes over what
/// somebody else wrote.
fn keep_version(conn: &Connection, own: &OwnEdits, id: &str, revision: i64) -> AppResult<()> {
    let Ok(mut own) = own.0.lock() else {
        return invalid("the API's list of edits is broken; restart the program");
    };
    own.retain(|_, (_, kept)| kept.elapsed() < VERSION_GAP);
    if own.get(id).is_some_and(|(last, _)| *last == revision) {
        return Ok(());
    }
    let (kind, snapshot) = history::current_note_snapshot(conn, id)?;
    if !snapshot.trim().is_empty() {
        history::capture(conn, id, kind, "edited", None, &snapshot)?;
    }
    own.insert(id.into(), (revision, Instant::now()));
    Ok(())
}

#[cfg(test)]
#[path = "notes_tests.rs"]
mod tests;
