use super::*;
use crate::collections::{self, CreateCollection, UpdateCollection};
use crate::notes::{self, CreateNote, UpdateNote};
use serde_json::Value;
use std::collections::HashMap;

const CASES: &str = include_str!("cases.json");

struct Vault {
    conn: Connection,
    ids: HashMap<String, String>,
}

impl Vault {
    fn id(&self, name: &str) -> String {
        self.ids[name].clone()
    }

    fn parent_of(&self, table: &str, name: &str) -> Option<String> {
        self.conn
            .query_row(
                &format!("SELECT parent_collection_id FROM {table} WHERE id = ?1"),
                params![self.id(name)],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn space_of(&self, table: &str, name: &str) -> String {
        self.conn
            .query_row(
                &format!("SELECT space_id FROM {table} WHERE id = ?1"),
                params![self.id(name)],
                |r| r.get(0),
            )
            .unwrap()
    }
}

/// The folders and notes of `cases.json`, with each `share` folder made the
/// top of a share: one this account shares, or one shared with it.
fn vault() -> Vault {
    let fixture: Value = serde_json::from_str(CASES).unwrap();
    let mut conn = Connection::open_in_memory().unwrap();
    crate::migrations::run(&mut conn).unwrap();
    let mut ids: HashMap<String, String> = HashMap::new();
    let folders = fixture["folders"].as_array().unwrap();
    for folder in folders {
        let parent = folder["parent"].as_str().map(|p| ids[p].clone());
        let made = collections::create(
            &conn,
            CreateCollection {
                name: folder["id"].as_str().unwrap().into(),
                parent_collection_id: parent,
            },
        )
        .unwrap();
        ids.insert(folder["id"].as_str().unwrap().to_string(), made.id);
    }
    for note in fixture["notes"].as_array().unwrap() {
        let parent = note["parent"].as_str().map(|p| ids[p].clone());
        let made = notes::create(
            &conn,
            CreateNote {
                title: Some(note["id"].as_str().unwrap().into()),
                body: None,
                parent_collection_id: parent,
                note_kind: None,
                tags: Vec::new(),
                plugin_data: None,
                folio: false,
            },
        )
        .unwrap();
        ids.insert(note["id"].as_str().unwrap().to_string(), made.summary.id);
    }
    for folder in folders {
        let Some(share) = folder["share"].as_str() else {
            continue;
        };
        let id = &ids[folder["id"].as_str().unwrap()];
        let (role, owner, by_me) = match share {
            "mine" => ("admin", None, true),
            role => (role, Some("them"), false),
        };
        crate::spaces::share_for_tests(&conn, id, Some(role), owner, by_me).unwrap();
        crate::sharing::rehome_folder_subtree(&conn, id, Some(id)).unwrap();
        conn.execute(
            "UPDATE collections SET anchor = 1 WHERE id = ?1",
            params![id],
        )
        .unwrap();
    }
    Vault { conn, ids }
}

fn reason(result: AppResult<()>) -> Option<&'static str> {
    match result {
        Ok(()) => None,
        Err(AppError::Refused { reason, .. }) => Some(reason),
        Err(other) => panic!("refused without a reason: {other}"),
    }
}

#[test]
fn moves_are_allowed_as_the_shared_cases_say() {
    let vault = vault();
    let fixture: Value = serde_json::from_str(CASES).unwrap();
    let mut wrong = Vec::new();
    for case in fixture["cases"].as_array().unwrap() {
        let items: Vec<TreeItemRef> = case["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                let id = vault.id(item[1].as_str().unwrap());
                match item[0].as_str().unwrap() {
                    "note" => TreeItemRef::Note { id },
                    _ => TreeItemRef::Folder { id },
                }
            })
            .collect();
        let target = case["target"].as_str().map(|t| vault.id(t));
        let got = reason(ensure_move_allowed(&vault.conn, &items, target.as_deref()));
        let want = case["storage"].as_str();
        if got != want {
            wrong.push(format!(
                "{}: got {got:?}, want {want:?}",
                case["name"].as_str().unwrap()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_move_path_refuses_my_share_inside_one_shared_with_me_and_changes_nothing() {
    let mut vault = vault();
    let mine = vault.id("mine");
    let target = vault.id("theirs_sub");

    let batch = crate::tree_batch::move_many_items(
        &mut vault.conn,
        vec![TreeItemRef::Folder { id: mine.clone() }],
        Some(target.clone()),
    );
    assert_eq!(reason(batch.map(|_| ())), Some("move_nested_share"));

    let tx = vault.conn.transaction().unwrap();
    let single = collections::update(
        &tx,
        UpdateCollection {
            id: mine.clone(),
            name: Some("Renamed".into()),
            parent_collection_id: Some(Some(target.clone())),
            position: None,
        },
    );
    assert_eq!(reason(single.map(|_| ())), Some("move_nested_share"));
    let (name, parent): (String, Option<String>) = tx
        .query_row(
            "SELECT name, parent_collection_id FROM collections WHERE id = ?1",
            params![mine],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((name.as_str(), parent), ("mine", None));
    drop(tx);

    assert_eq!(vault.parent_of("collections", "mine"), None);
    assert_eq!(vault.space_of("collections", "mine"), mine);
    assert_eq!(vault.space_of("collections", "mine_sub"), mine);
    assert_eq!(vault.space_of("notes", "n_mine"), mine);
}

#[test]
fn a_refused_batch_moves_none_of_its_items() {
    let mut vault = vault();
    let items = vec![
        TreeItemRef::Note {
            id: vault.id("n_home"),
        },
        TreeItemRef::Folder {
            id: vault.id("theirs"),
        },
    ];
    let target = vault.id("home_sub");
    let refused = crate::tree_batch::move_many_items(&mut vault.conn, items, Some(target));
    assert_eq!(reason(refused.map(|_| ())), Some("move_share_top"));
    assert_eq!(vault.parent_of("notes", "n_home"), None);
    assert_eq!(vault.parent_of("collections", "theirs"), None);
}

#[test]
fn a_note_saved_into_a_read_only_folder_is_refused_with_a_reason() {
    let mut vault = vault();
    let input: UpdateNote = serde_json::from_value(serde_json::json!({
        "id": vault.id("n_home"),
        "parent_collection_id": vault.id("ro_sub"),
    }))
    .unwrap();
    let saved = notes::update(&mut vault.conn, input);
    assert_eq!(reason(saved.map(|_| ())), Some("move_read_only"));
    assert_eq!(vault.parent_of("notes", "n_home"), None);
}
