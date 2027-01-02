//! The commands for notes and folders. They are calls to the local API: with a
//! token by its port like any program, without one as the vault's owner.

use std::io::Read;
use std::path::Path;

use base64::prelude::{Engine, BASE64_STANDARD};
use mindstream_host::admin::Request;
use mindstream_host::api::client::{path, Client};
use mindstream_host::api::DEFAULT_PORT;
use mindstream_host::error::{AppError, AppResult};
use serde_json::{json, Value};

use crate::args::{FolderCommand, NoteCommand, Text, Within};
use crate::{print, prompt, Answer, Vault};

pub enum Api {
    Token(Client),
    Owner(Vault),
}

/// What calls the local API with a token, from this file or the environment.
/// `None` without one.
pub fn client(token_file: Option<&Path>, port: Option<u16>) -> AppResult<Option<Client>> {
    let token = match token_file {
        Some(file) => std::fs::read_to_string(file)
            .map_err(|err| AppError::InvalidArg(format!("{}: {err}", file.display())))?,
        None => std::env::var("MINDSTREAM_TOKEN").unwrap_or_default(),
    };
    let token = token.trim();
    if token.is_empty() {
        return Ok(None);
    }
    let port = match (port, std::env::var("MINDSTREAM_PORT")) {
        (Some(port), _) => port,
        (None, Ok(port)) => port
            .parse()
            .map_err(|_| AppError::InvalidArg(format!("MINDSTREAM_PORT is {port:?}")))?,
        (None, Err(_)) => DEFAULT_PORT,
    };
    Ok(Some(Client::new(port, token.into())))
}

impl Api {
    /// With the token in the environment, if there is one.
    pub fn by_token() -> AppResult<Option<Self>> {
        Ok(client(None, None)?.map(Self::Token))
    }

    async fn ask(&self, method: &str, path: String, body: Value) -> AppResult<Value> {
        match self {
            Self::Token(client) => client.ask(method, &path, &body).await,
            Self::Owner(vault) => {
                let method = method.into();
                vault.run(Request::Notes { method, path, body }).await
            }
        }
    }

    async fn get(&self, segments: &[&str], query: &[(&str, String)]) -> AppResult<Value> {
        self.ask("GET", path(segments, query), Value::Null).await
    }

    /// The ID of the folder named by ID or path.
    async fn folder(&self, wanted: &str) -> AppResult<Value> {
        let all = self.get(&["folders"], &[]).await?;
        let path = json!(wanted.trim_matches('/'));
        let named = |folder: &&Value| folder["id"] == json!(wanted) || folder["path"] == path;
        let found = list(&all, "folders").iter().filter(named).collect();
        Ok(only(found, "folder", wanted)?["id"].clone())
    }

    async fn folder_if(&self, wanted: Option<String>) -> AppResult<Value> {
        match wanted {
            Some(wanted) => self.folder(&wanted).await,
            None => Ok(Value::Null),
        }
    }

    /// The note named by ID, title or path.
    async fn note(&self, wanted: &str) -> AppResult<Value> {
        // An ID has no such characters, and two dots would be another path.
        let may_be_id = !wanted.is_empty() && !wanted.contains(['/', '.', ' ']);
        if may_be_id {
            match self.get(&["notes", wanted], &[]).await {
                Err(err) if is_missing(&err) => {}
                found => return found,
            }
        }
        let titled = |title: &str| {
            let query = [("title", title.to_string()), ("limit", "200".to_string())];
            async move { self.get(&["notes"], &query).await }
        };
        let mut found = titled(wanted).await?;
        let mut notes: Vec<&Value> = list(&found, "notes").iter().collect();
        if notes.is_empty() {
            if let Some((folder, title)) = wanted.trim_start_matches('/').rsplit_once('/') {
                found = titled(title).await?;
                let inside = |note: &&Value| note["folder"] == json!(folder);
                notes = list(&found, "notes").iter().filter(inside).collect();
            }
        }
        let id = only(notes, "note", wanted)?["id"].clone();
        self.get(&["notes", id.as_str().unwrap_or_default()], &[])
            .await
    }

    async fn note_id(&self, wanted: &str) -> AppResult<String> {
        let note = self.note(wanted).await?;
        Ok(note["id"].as_str().unwrap_or_default().into())
    }

    async fn change(&self, id: &str, change: Value) -> AppResult<Answer> {
        let changed = self.ask("PATCH", path(&["notes", id], &[]), change).await?;
        Ok((changed, |note| print::note("Changed", note)))
    }

    pub async fn notes(&self, command: NoteCommand) -> AppResult<Answer> {
        match command {
            NoteCommand::List {
                within,
                limit,
                offset,
            } => {
                let mut query = self.within(within).await?;
                query.extend(limit.map(|limit| ("limit", limit.to_string())));
                query.extend(offset.map(|offset| ("offset", offset.to_string())));
                Ok((self.get(&["notes"], &query).await?, print::notes))
            }
            NoteCommand::Search {
                query: words,
                within,
                limit,
            } => {
                let mut query = self.within(within).await?;
                query.push(("q", words));
                query.extend(limit.map(|limit| ("limit", limit.to_string())));
                Ok((self.get(&["search"], &query).await?, print::notes))
            }
            NoteCommand::Read { note, from_page } => {
                let mut found = self.note(&note).await?;
                if let Some(page) = from_page {
                    let id = found["id"].as_str().unwrap_or_default();
                    let query = [("from_page", page.to_string())];
                    found = self.get(&["notes", id], &query).await?;
                }
                Ok((found, print::content))
            }
            NoteCommand::Create {
                title,
                titled,
                text,
                folder,
                tags,
            } => {
                let new = json!({
                    "title": title.or(titled),
                    "content": content(text)?,
                    "folder_id": self.folder_if(folder).await?,
                    "tags": tags,
                });
                let made = self.ask("POST", path(&["notes"], &[]), new).await?;
                Ok((made, |note| print::note("Created", note)))
            }
            NoteCommand::Append { note, text } => {
                let Some(text) = content(text)? else {
                    return Err(no_change("pass the text with --content or --file"));
                };
                let id = self.note_id(&note).await?;
                self.change(&id, json!({ "append": text })).await
            }
            NoteCommand::Edit {
                note,
                find,
                replace,
                text,
                revision,
                title,
                tags,
            } => {
                let mut change = json!({});
                if let (Some(old), Some(new)) = (find, replace) {
                    change["edits"] = json!([{ "old_str": old, "new_str": new }]);
                }
                let text = content(text)?;
                let note = self.note(&note).await?;
                if let Some(text) = text {
                    change["content"] = json!(text);
                    change["revision"] =
                        revision.map_or_else(|| note["revision"].clone(), |read| json!(read));
                }
                if let Some(title) = title {
                    change["title"] = json!(title);
                }
                if let Some(tags) = tags {
                    change["tags"] = json!(tags);
                }
                if change == json!({}) {
                    return Err(no_change(
                        "pass --find and --replace, --content, --file, --title or --tags",
                    ));
                }
                self.change(note["id"].as_str().unwrap_or_default(), change)
                    .await
            }
            NoteCommand::Attach {
                note,
                file,
                alt,
                after,
            } => {
                let data = BASE64_STANDARD.encode(bytes(&file)?);
                let id = self.note_id(&note).await?;
                let query: Vec<_> = [("alt", alt), ("after", after)]
                    .into_iter()
                    .filter_map(|(name, value)| Some((name, value?)))
                    .collect();
                let to = path(&["notes", &id, "images"], &query);
                let changed = self.ask("POST", to, json!({ "data": data })).await?;
                Ok((changed, |note| print::note("Changed", note)))
            }
            NoteCommand::AddPdf {
                file,
                title,
                folder,
                tags,
            } => {
                let data = BASE64_STANDARD.encode(bytes(&file)?);
                let name = file.file_stem().and_then(|name| name.to_str());
                let title = title.or_else(|| name.filter(|name| *name != "-").map(String::from));
                let folder = self.folder_if(folder).await?;
                let query: Vec<_> = [
                    ("title", title),
                    ("folder_id", folder.as_str().map(String::from)),
                    ("tags", Some(tags.join(","))),
                ]
                .into_iter()
                .filter_map(|(name, value)| Some((name, value?)))
                .collect();
                let to = path(&["pdfs"], &query);
                let made = self.ask("POST", to, json!({ "data": data })).await?;
                Ok((made, |note| print::note("Created", note)))
            }
            NoteCommand::CreateDrawing {
                title,
                file,
                folder,
                tags,
            } => {
                let mut new = json_file(&file)?;
                new["title"] = json!(title);
                new["folder_id"] = self.folder_if(folder).await?;
                new["tags"] = json!(tags);
                let made = self.ask("POST", path(&["drawings"], &[]), new).await?;
                Ok((made, |note| print::note("Created", note)))
            }
            NoteCommand::EditDrawing { note, file } => {
                let change = json_file(&file)?;
                let id = self.note_id(&note).await?;
                let to = path(&["drawings", &id], &[]);
                let changed = self.ask("PATCH", to, change).await?;
                Ok((changed, |note| print::note("Changed", note)))
            }
            NoteCommand::SaveImage {
                note,
                image,
                page,
                output,
            } => {
                let id = self.note_id(&note).await?;
                let (kind, which) = match (image, page) {
                    (Some(image), _) => ("images", image),
                    (None, page) => ("pages", page.unwrap_or(1).to_string()),
                };
                let which = which.rsplit('/').next().unwrap_or_default();
                let found = self.get(&["notes", &id, kind, which], &[]).await?;
                let file = BASE64_STANDARD
                    .decode(found["data"].as_str().unwrap_or_default())
                    .map_err(|err| AppError::InvalidArg(err.to_string()))?;
                let failed = |err| AppError::InvalidArg(format!("{}: {err}", output.display()));
                std::fs::write(&output, &file).map_err(failed)?;
                let saved = json!({ "path": output, "mime_type": found["mime_type"] });
                Ok((saved, |file| {
                    format!("Saved {}", print::plain(&file["path"]))
                }))
            }
            NoteCommand::Move { note, folder, to } => {
                let folder = folder.or(to).unwrap_or_default();
                let folder = match folder.as_str() {
                    "/" => Value::Null,
                    folder => self.folder(folder).await?,
                };
                let id = self.note_id(&note).await?;
                self.change(&id, json!({ "folder_id": folder })).await
            }
            NoteCommand::Rename { note, title } => {
                let id = self.note_id(&note).await?;
                self.change(&id, json!({ "title": title })).await
            }
            NoteCommand::Delete { note } => {
                let id = self.note_id(&note).await?;
                let gone = self
                    .ask("DELETE", path(&["notes", &id], &[]), Value::Null)
                    .await?;
                Ok((gone, |_| "Moved to the trash.".into()))
            }
        }
    }

    pub async fn folders(&self, command: FolderCommand) -> AppResult<Answer> {
        match command {
            FolderCommand::List => Ok((self.get(&["folders"], &[]).await?, print::folders)),
            FolderCommand::Create { path: wanted } => {
                let (parent, name) = match wanted.trim_matches('/').rsplit_once('/') {
                    Some((parent, name)) => (self.folder(parent).await?, name),
                    None => (Value::Null, wanted.trim_matches('/')),
                };
                let new = json!({ "name": name, "parent_id": parent });
                let made = self.ask("POST", path(&["folders"], &[]), new).await?;
                Ok((made, |folder| format!("Created {}", print::folder(folder))))
            }
        }
    }

    async fn within(&self, within: Within) -> AppResult<Vec<(&'static str, String)>> {
        let mut query = Vec::new();
        if let Some(folder) = &within.folder {
            let id = self.folder(folder).await?;
            query.push(("folder_id", id.as_str().unwrap_or_default().into()));
        }
        query.extend(within.tag.map(|tag| {
            let tag = tag.trim_start_matches('#').to_string();
            ("tag", tag)
        }));
        Ok(query)
    }
}

fn no_change(what: &str) -> AppError {
    AppError::InvalidArg(what.into())
}

fn is_missing(err: &AppError) -> bool {
    match err {
        AppError::NotFound(_) => true,
        AppError::ServerRefused { reason, .. } => reason == "not_found",
        _ => false,
    }
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

/// The one thing meant by `wanted`, or what there is to choose from.
fn only<'a>(found: Vec<&'a Value>, what: &str, wanted: &str) -> AppResult<&'a Value> {
    match found[..] {
        [one] => Ok(one),
        [] => Err(AppError::NotFound(format!("there is no {what} {wanted:?}"))),
        _ => {
            let ids: Vec<_> = found.iter().filter_map(|one| one["id"].as_str()).collect();
            Err(AppError::InvalidArg(format!(
                "more than one {what} is called {wanted:?}; use one of these IDs: {}",
                ids.join(", ")
            )))
        }
    }
}

fn content(text: Text) -> AppResult<Option<String>> {
    let Some(file) = text.file else {
        return Ok(text.content);
    };
    if file.as_os_str() == "-" {
        return prompt::everything().map(Some);
    }
    let read = std::fs::read_to_string(&file);
    read.map(Some)
        .map_err(|err| AppError::InvalidArg(format!("{}: {err}", file.display())))
}

fn json_file(file: &Path) -> AppResult<Value> {
    let wrong = |why: String| AppError::InvalidArg(format!("{}: {why}", file.display()));
    match serde_json::from_slice(&bytes(file)?) {
        Ok(found @ Value::Object(_)) => Ok(found),
        Ok(_) => Err(wrong("the JSON is no object".into())),
        Err(err) => Err(wrong(err.to_string())),
    }
}

fn bytes(file: &Path) -> AppResult<Vec<u8>> {
    if file.as_os_str() == "-" {
        let mut all = Vec::new();
        std::io::stdin().read_to_end(&mut all)?;
        return Ok(all);
    }
    std::fs::read(file).map_err(|err| AppError::InvalidArg(format!("{}: {err}", file.display())))
}
