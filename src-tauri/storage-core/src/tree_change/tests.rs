use super::*;
use crate::collections::CreateCollection;
use crate::notes::CreateNote;
use serde_json::Value;
use std::collections::BTreeMap;

type Rows = BTreeMap<String, Value>;

/// Every folder and note by id, as `load_tree` gives them.
fn rows(conn: &Connection) -> Rows {
    let folders = collections::list(conn).unwrap();
    let notes = notes::list(conn, true).unwrap();
    let folders = folders.iter().map(|f| (f.id.clone(), json(f)));
    folders
        .chain(notes.iter().map(|n| (n.id.clone(), json(n))))
        .collect()
}

fn json(row: &impl Serialize) -> Value {
    serde_json::to_value(row).unwrap()
}

impl TreeChange {
    fn apply(&self, rows: &mut Rows) {
        for id in self.removed.collections.iter().chain(&self.removed.notes) {
            rows.remove(id);
        }
        for folder in &self.changed.collections {
            rows.insert(folder.id.clone(), json(folder));
        }
        for note in &self.changed.notes {
            rows.insert(note.id.clone(), json(note));
        }
    }
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % sides
    }
}

fn folder(conn: &Connection, parent: Option<&str>) -> String {
    let input = CreateCollection {
        name: "Folder".into(),
        parent_collection_id: parent.map(Into::into),
    };
    collections::create(conn, input).unwrap().id
}

/// A note, a Folio one if `folio`.
fn note(conn: &Connection, parent: Option<&str>, synced: bool, folio: bool) -> String {
    let input = CreateNote {
        title: Some("Note".into()),
        body: None,
        parent_collection_id: parent.map(Into::into),
        note_kind: None,
        tags: vec!["b".into(), "a".into()],
        plugin_data: None,
        folio,
    };
    let id = notes::create(conn, input).unwrap().summary.id;
    if synced {
        crate::sync_items::live_for_tests(conn, "notes", &id, &format!("uid-{id}"), "etag");
        crate::favourites::set(conn, &id, true).unwrap();
    }
    id
}

fn share(conn: &Connection, id: &str, role: &str, by_me: bool) {
    let owner = (!by_me).then_some("them");
    crate::spaces::share_for_tests(conn, id, Some(role), owner, by_me).unwrap();
    crate::sharing::rehome_folder_subtree(conn, id, Some(id)).unwrap();
    conn.execute(
        "UPDATE collections SET anchor = 1 WHERE id = ?1",
        params![id],
    )
    .unwrap();
}

#[test]
fn the_rows_a_change_names_are_all_that_a_reload_would_show_differently() {
    // How often each action went through, a purge took a folder's contents
    // and a move took a folder to another space.
    let mut done = [0; 6];
    for seed in 0..12 {
        let mut dice = Dice(seed);
        let db = crate::db::open_memory_for_tests();
        let mut conn = db.lock();
        let mut folders: Vec<String> = (0..4).map(|_| folder(&conn, None)).collect();
        for _ in 0..12 {
            let parent = folders[dice.roll(folders.len())].clone();
            folders.push(folder(&conn, Some(&parent)));
        }
        // The dice pick by the order the rows were made in. The order of their
        // random ids would make every run a different one.
        let mut made = folders.clone();
        for n in 0..30 {
            let parent = folders.get(dice.roll(folders.len() + 2));
            made.push(note(
                &conn,
                parent.map(String::as_str),
                n % 3 == 0,
                n % 2 == 0,
            ));
        }
        share(&conn, &folders[0], "admin", true);
        share(&conn, &folders[1], "read_write", false);
        share(&conn, &folders[2], "read_only", false);

        let mut shown = rows(&conn);
        for _ in 0..60 {
            let ids: Vec<&String> = made.iter().filter(|id| shown.contains_key(*id)).collect();
            if ids.is_empty() {
                break;
            }
            let items: Vec<TreeItemRef> = (0..1 + dice.roll(3))
                .map(|_| {
                    let id = ids[dice.roll(ids.len())].clone();
                    if shown[&id].get("title").is_some() {
                        TreeItemRef::Note { id }
                    } else {
                        TreeItemRef::Folder { id }
                    }
                })
                .collect();
            let action = [0, 0, 1, 1, 2, 2, 2, 2, 3][dice.roll(9)];
            let change = match action {
                0 => trash_many(&mut conn, items.clone()),
                1 => restore_many(&mut conn, items.clone()),
                2 => {
                    let at = dice.roll(ids.len());
                    let target = Some(ids[at])
                        .filter(|id| shown[*id].get("name").is_some())
                        .cloned();
                    move_many(&mut conn, items.clone(), target)
                }
                _ => purge_many(&mut conn, items.clone()),
            };
            // A refused action changes nothing.
            if let Ok(change) = change {
                done[action] += 1;
                done[4] += usize::from(change.removed.notes.len() > items.len());
                done[5] += usize::from(change.changed.notes.len() > items.len());
                change.apply(&mut shown);
            }
            assert_eq!(shown, rows(&conn), "seed {seed}, {action}: {items:?}");
        }
    }
    assert!(done.iter().all(|&n| n >= 5), "{done:?}");
}

#[test]
fn moving_a_folder_inside_its_space_names_only_the_folder() {
    let db = crate::db::open_memory_for_tests();
    let mut conn = db.lock();
    let (from, to) = (folder(&conn, None), folder(&conn, None));
    note(&conn, Some(&from), false, false);
    let change = move_many(
        &mut conn,
        vec![TreeItemRef::Folder { id: from.clone() }],
        Some(to.clone()),
    )
    .unwrap();
    assert!(change.changed.notes.is_empty());
    assert_eq!(change.changed.collections.len(), 1);
    assert_eq!(change.changed.collections[0].parent_collection_id, Some(to));
}
