//! A native sync client for the browser conformance tests, built from the
//! same engine as the app: what it writes, the browser has to read, and the
//! other way round.
//!
//! ```sh
//! native_client <server> <user> <password> <database> <command> [args]
//! ```
//!
//! Commands: `signup`, `folder <name>`, `note <title> <body> [folder] [tag]`,
//! `notes <count>`, `purge <prefix>`, which deletes notes for good by title,
//! `share <folder> <username>`, `link <folder>`, which prints an invite link,
//! `accept`, which takes every invitation to a
//! shared folder, `sync`, and `dump`, which prints the vault as JSON.

use etebase::{Account, User};
use mindstream_storage_core::collections::{self, CreateCollection};
use mindstream_storage_core::db::Db;
use mindstream_storage_core::notes::{self, CreateNote};
use mindstream_sync_core::session::Session;
use mindstream_sync_core::sharing::{
    self, CreateShareLinkInput, InviteCollectionInput, ShareAccessLevel,
};
use mindstream_sync_core::{server, sync};
use rusqlite::Connection;
use serde_json::json;

fn main() {
    if let Err(err) = run() {
        eprintln!("native_client: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [server_url, username, password, path, command, rest @ ..] = args.as_slice() else {
        return Err("usage: native_client <server> <user> <password> <database> <command>".into());
    };
    let mut conn = Connection::open(path)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    mindstream_storage_core::migrations::run(&mut conn)?;
    let db = Db::new(conn);
    let client = || server::client_for(server_url, "Mindstream Notes (conformance)");

    match (command.as_str(), rest) {
        ("signup", []) => {
            let user = User::new(username, &format!("{username}@example.com"));
            Account::signup(client()?, &user, password)?;
        }
        ("folder", [name]) => {
            db.with_conn(|c| {
                collections::create(
                    c,
                    CreateCollection {
                        name: name.clone(),
                        parent_collection_id: None,
                    },
                )
            })?;
        }
        ("note", [title, body, more @ ..]) => {
            let folder = match more.first().filter(|name| !name.is_empty()) {
                Some(name) => Some(folder_id(&db, name)?),
                None => None,
            };
            db.with_conn(|c| {
                notes::create(
                    c,
                    CreateNote {
                        title: Some(title.clone()),
                        body: Some(body.clone()),
                        parent_collection_id: folder,
                        note_kind: None,
                        tags: more.get(1).cloned().into_iter().collect(),
                        plugin_data: None,
                        folio: false,
                    },
                )
            })?;
        }
        ("notes", [count]) => {
            for number in 1..=count.parse::<usize>()? {
                let note = CreateNote {
                    title: Some(format!("Note {number}")),
                    body: None,
                    parent_collection_id: None,
                    note_kind: None,
                    tags: Vec::new(),
                    plugin_data: None,
                    folio: false,
                };
                db.with_conn(|c| notes::create(c, note))?;
            }
        }
        ("purge", [prefix]) => {
            db.with_conn(|c| {
                let mut all = notes::list(c, true)?;
                all.retain(|note| note.title.starts_with(prefix));
                all.iter().try_for_each(|note| notes::purge(c, &note.id))
            })?;
        }
        ("share", [folder, recipient]) => {
            let account = Account::login(client()?, username, password)?;
            let session = Session {
                db: &db,
                account: &account,
                server_url,
                username,
            };
            sharing::invite_collection(
                &session,
                InviteCollectionInput {
                    collection_id: folder_id(&db, folder)?,
                    username: recipient.clone(),
                    access_level: ShareAccessLevel::ReadWrite,
                    trust_changed_key: false,
                },
            )?;
        }
        ("link", [folder]) => {
            let account = Account::login(client()?, username, password)?;
            let session = Session {
                db: &db,
                account: &account,
                server_url,
                username,
            };
            let created = sharing::create_share_link(
                &session,
                CreateShareLinkInput {
                    collection_id: folder_id(&db, folder)?,
                    access_level: ShareAccessLevel::ReadWrite,
                    max_uses: None,
                    expires_in_days: None,
                    allow_signup: false,
                },
            )?;
            println!("{}", created.link);
        }
        ("accept", []) => {
            let account = Account::login(client()?, username, password)?;
            let session = Session {
                db: &db,
                account: &account,
                server_url,
                username,
            };
            for share in sharing::list_incoming_shares(&session)? {
                sharing::accept_share(&session, &share.invitation_id, false)?;
            }
        }
        ("sync", []) => {
            let account = Account::login(client()?, username, password)?;
            db.with_conn(|c| sync::sign_in(c, server_url, username))?;
            let report = match sync::run(&db, &account, Some(username), None, &|_| {}) {
                Ok(delta) => delta.report,
                Err(sync::RunError::Unreachable(detail)) => return Err(detail.into()),
                Err(sync::RunError::Failed(err)) => return Err(err.into()),
            };
            println!("{}", serde_json::to_string(&report)?);
        }
        ("dump", []) => {
            let dump = db.with_conn(|c| {
                let folders = collections::list(c)?;
                let notes = notes::list(c, true)?
                    .into_iter()
                    .map(|summary| notes::load(c, &summary.id))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(json!({
                    "folders": folders.iter().map(|f| json!({
                        "id": f.id, "name": f.name, "parent": f.parent_collection_id,
                    })).collect::<Vec<_>>(),
                    "notes": notes.iter().map(|n| json!({
                        "id": n.summary.id, "title": n.summary.title, "body": n.body,
                        "folder": n.summary.parent_collection_id, "tags": n.summary.tags,
                        "trashed": n.summary.trashed,
                    })).collect::<Vec<_>>(),
                }))
            })?;
            println!("{dump}");
        }
        _ => return Err(format!("unknown command {command}").into()),
    }
    Ok(())
}

fn folder_id(db: &Db, name: &str) -> Result<String, Box<dyn std::error::Error>> {
    let folders = db.with_conn(collections::list)?;
    folders
        .into_iter()
        .find(|folder| folder.name == name)
        .map(|folder| folder.id)
        .ok_or_else(|| format!("no folder named {name}").into())
}
