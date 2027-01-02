use super::*;
use crate::api_tokens::TokenFolder;
use crate::db::{open_memory_for_tests, Db};

struct Vault {
    db: Db,
}

impl Vault {
    fn new() -> Self {
        Self {
            db: open_memory_for_tests(),
        }
    }

    fn folder(&self, name: &str, parent: Option<&str>) -> String {
        let input = CreateCollection {
            name: name.into(),
            parent_collection_id: parent.map(String::from),
        };
        self.db
            .with_conn(|conn| collections::create(conn, input))
            .unwrap()
            .id
    }

    fn note(&self, title: &str, folder: Option<&str>, body: &str, folio: bool) -> String {
        let input = serde_json::from_value(json!({
            "title": title, "parent_collection_id": folder, "body": body, "folio": folio,
        }));
        self.db
            .with_conn(|conn| notes::create(conn, input.unwrap()))
            .unwrap()
            .summary
            .id
    }

    fn call(&self, token: &Token, method: Method, path: &str, body: Value) -> AppResult<Answer> {
        self.send(token, method, path, body.to_string().as_bytes())
    }

    fn send(&self, token: &Token, method: Method, path: &str, body: &[u8]) -> AppResult<Answer> {
        let call = Call {
            method,
            uri: path.parse().unwrap(),
            body: Bytes::copy_from_slice(body),
        };
        run(&self.db, token, &call)
    }

    fn get(&self, token: &Token, path: &str) -> Value {
        self.call(token, Method::GET, path, Value::Null)
            .unwrap()
            .body
    }

    fn patch(&self, token: &Token, note: &str, body: Value) -> AppResult<Answer> {
        self.call(token, Method::PATCH, &format!("/v1/notes/{note}"), body)
    }

    fn versions(&self, note: &str) -> Vec<String> {
        let load = |conn: &mut Connection| -> AppResult<Vec<String>> {
            let versions = history::list(conn, note)?;
            let bodies = versions.iter().map(|v| history::load(conn, &v.id));
            Ok(bodies
                .collect::<AppResult<Vec<_>>>()?
                .into_iter()
                .map(|v| v.body)
                .collect())
        };
        self.db.with_conn_mut(load).unwrap()
    }
}

fn token(folders: Option<&[&str]>, permissions: &[Permission]) -> Token {
    Token {
        id: "t".into(),
        name: "Agent".into(),
        vault_id: "v".into(),
        folders: folders.map(|ids| {
            let folder = |id: &&str| TokenFolder {
                id: id.to_string(),
                name: String::new(),
            };
            ids.iter().map(folder).collect()
        }),
        permissions: permissions.to_vec(),
        created: 0,
        expires: None,
        last_used: None,
    }
}

const ALL: &[Permission] = &[Permission::Read, Permission::Write, Permission::Trash];

fn titles(found: &Value) -> Vec<&str> {
    let notes = found["notes"].as_array().unwrap();
    let mut titles: Vec<_> = notes.iter().map(|n| n["title"].as_str().unwrap()).collect();
    titles.sort();
    titles
}

fn reason<T>(result: AppResult<T>) -> &'static str {
    match result {
        Err(AppError::Refused { reason, .. }) => reason,
        Err(AppError::NotFound(_)) => "not_found",
        Err(AppError::InvalidArg(_)) => "invalid",
        Err(err) => panic!("{err}"),
        Ok(_) => "went through",
    }
}

#[test]
fn a_token_for_a_folder_sees_nothing_outside_it() {
    let vault = Vault::new();
    let private = vault.folder("Private", None);
    let shared = vault.folder("Shared", Some(&private));
    let inner = vault.folder("Inner", Some(&shared));
    let bin = vault.folder("Bin", Some(&shared));
    vault.note("Top", None, "needle", true);
    let diary = vault.note("Diary", Some(&private), "needle", true);
    vault.note("Plan", Some(&shared), "needle", true);
    let deep = vault.note("Deep", Some(&inner), "needle", true);
    let binned = vault.note("Binned", Some(&bin), "needle", true);
    let gone = vault.note("Gone", Some(&shared), "needle", true);
    vault
        .db
        .with_conn_mut(|conn| -> AppResult<()> {
            notes::trash(conn, &gone)?;
            mindstream_storage_core::tree_batch::trash_row(conn, "collections", &bin, 1)
        })
        .unwrap();

    let agent = token(Some(&[&shared]), ALL);
    let folders = vault.get(&agent, "/v1/folders");
    let paths: Vec<_> = folders["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["path"].as_str().unwrap(), f["parent_id"].as_str()))
        .collect();
    assert_eq!(paths, [("Shared", None), ("Shared/Inner", Some(&*shared))]);
    assert_eq!(titles(&vault.get(&agent, "/v1/notes")), ["Deep", "Plan"]);
    assert_eq!(
        titles(&vault.get(&agent, "/v1/search?q=needle")),
        ["Deep", "Plan"]
    );
    let within = format!("/v1/search?q=needle&folder_id={inner}");
    assert_eq!(titles(&vault.get(&agent, &within)), ["Deep"]);

    for hidden in [&diary, &binned, &gone] {
        let path = format!("/v1/notes/{hidden}");
        for method in [Method::GET, Method::PATCH, Method::DELETE] {
            let answer = vault.call(&agent, method, &path, json!({ "title": "x" }));
            assert_eq!(reason(answer), "not_found");
        }
    }
    for folder in [&private, &bin] {
        for path in ["notes?", "search?q=needle&"] {
            let path = format!("/v1/{path}folder_id={folder}");
            let answer = vault.call(&agent, Method::GET, &path, Value::Null);
            assert_eq!(reason(answer), "not_found");
        }
        let new = json!({ "title": "x", "folder_id": folder });
        let answer = vault.call(&agent, Method::POST, "/v1/notes", new);
        assert_eq!(reason(answer), "not_found");
        let moved = vault.patch(&agent, &deep, json!({ "folder_id": folder }));
        assert_eq!(reason(moved), "not_found");
    }
    let to_top = vault.patch(&agent, &deep, json!({ "folder_id": null }));
    assert_eq!(reason(to_top), "invalid");

    let everything = token(None, ALL);
    assert_eq!(
        titles(&vault.get(&everything, "/v1/notes")),
        ["Deep", "Diary", "Plan", "Top"]
    );
    assert_eq!(
        titles(&vault.get(&everything, "/v1/search?q=needle")),
        ["Deep", "Diary", "Plan", "Top"]
    );
}

#[test]
fn each_permission_lets_through_what_it_says() {
    let vault = Vault::new();
    let folder = vault.folder("Folder", None);
    let id = vault.note("Note", Some(&folder), "text", true);
    let note = format!("/v1/notes/{id}");
    let calls = [
        (Method::GET, "/v1/folders", Value::Null, "r"),
        (Method::GET, "/v1/notes", Value::Null, "r"),
        (Method::GET, "/v1/search?q=text", Value::Null, "r"),
        (Method::GET, &*note, Value::Null, "r"),
        (Method::POST, "/v1/folders", json!({ "name": "New" }), "w"),
        (Method::POST, "/v1/notes", json!({ "title": "New" }), "w"),
        (Method::PATCH, &*note, json!({ "append": "more" }), "rw"),
        (Method::DELETE, &*note, Value::Null, "t"),
    ];
    for given in ["", "r", "w", "rw", "t"] {
        let permissions: Vec<_> = given
            .chars()
            .map(|c| match c {
                'r' => Permission::Read,
                'w' => Permission::Write,
                _ => Permission::Trash,
            })
            .collect();
        let token = token(Some(&[&folder]), &permissions);
        for (method, path, body, needed) in &calls {
            let allowed = needed.chars().all(|c| given.contains(c));
            let answer = vault.call(&token, method.clone(), path, body.clone());
            assert_eq!(
                reason(answer) != REASON_PERMISSION,
                allowed,
                "{method} {path} with {given:?}"
            );
        }
    }
}

#[test]
fn a_note_is_made_read_and_edited() {
    let vault = Vault::new();
    let folder = vault.folder("Folder", None);
    let agent = token(Some(&[&folder]), ALL);
    let new =
        json!({ "title": " A\nplan ", "content": "one\n\ntwo", "tags": ["#todo", "todo", " "] });
    let made = vault.call(&agent, Method::POST, "/v1/notes", new).unwrap();
    assert_eq!(made.status, StatusCode::CREATED);
    let id = made.body["id"].as_str().unwrap();
    let path = format!("/v1/notes/{id}");
    let note = vault.get(&agent, &path);
    assert_eq!(note["title"], json!("A plan"));
    assert_eq!(note["content"], json!("one\n\ntwo\n"));
    assert_eq!(note["folder"], json!("Folder"));
    assert_eq!(note["tags"], json!(["todo"]));
    assert_eq!(note["editable"], json!(true));
    assert_eq!(note["revision"], made.body["revision"]);

    let edits =
        json!({ "edits": [{ "old_str": "two", "new_str": "2" }], "append": "three", "tags": [] });
    let edited = vault.patch(&agent, id, edits).unwrap();
    assert_eq!(edited.edited.as_deref(), Some(&[id.to_string()][..]));
    let now = vault.get(&agent, &path);
    assert_eq!(now["content"], json!("one\n\n2\n\nthree\n"));
    assert_eq!(now["tags"], json!([]));

    let refuse = |change: Value| reason(vault.patch(&agent, id, change));
    let edit = |old: &str| json!({ "edits": [{ "old_str": old, "new_str": "" }] });
    assert_eq!(refuse(edit("two")), REASON_TEXT_NOT_FOUND);
    assert_eq!(refuse(edit("e")), REASON_TEXT_REPEATED);
    assert_eq!(refuse(edit("")), "invalid");
    assert_eq!(refuse(json!({ "content": "new" })), "invalid");
    assert_eq!(
        refuse(json!({ "content": "new", "revision": note["revision"] })),
        REASON_STALE
    );
    assert_eq!(refuse(json!({ "text": "a typo" })), "invalid");
    assert_eq!(vault.get(&agent, &path)["content"], now["content"]);
    vault
        .patch(
            &agent,
            id,
            json!({ "content": "new", "revision": now["revision"] }),
        )
        .unwrap();
    assert_eq!(vault.get(&agent, &path)["content"], json!("new\n"));

    vault
        .call(&agent, Method::DELETE, &path, Value::Null)
        .unwrap();
    assert_eq!(titles(&vault.get(&agent, "/v1/notes")), [""; 0]);
}

#[test]
fn what_others_wrote_is_in_the_history_before_it_is_written_over() {
    let vault = Vault::new();
    let id = vault.note("Note", None, "mine\n", true);
    let agent = token(None, ALL);
    let edit = |old: &str, new: &str| {
        let edits = json!({ "edits": [{ "old_str": old, "new_str": new }] });
        vault.patch(&agent, &id, edits).unwrap();
    };
    edit("mine", "first");
    edit("first", "second");
    edit("second", "third");
    assert_eq!(vault.versions(&id), ["mine\n"]);

    // Somebody else, then the program again.
    let state = folio::seed("other\n");
    let update = serde_json::from_value(json!({ "id": id, "body": "other\n", "yrs_state": state }));
    vault
        .db
        .with_conn_mut(|conn| notes::update(conn, update.unwrap()))
        .unwrap();
    edit("other", "fourth");
    assert_eq!(vault.versions(&id), ["other\n", "mine\n"]);
}

#[test]
fn only_folio_notes_in_folders_to_edit_take_text() {
    let vault = Vault::new();
    let classic = vault.note("Classic", None, "text", false);
    let agent = token(None, ALL);
    let path = format!("/v1/notes/{classic}");
    assert_eq!(vault.get(&agent, &path)["editable"], json!(false));
    let why = vault.get(&agent, &path)["not_editable_because"].clone();
    assert!(why.as_str().unwrap().contains("Convert to Folio note"));
    let append = json!({ "append": "more" });
    assert_eq!(
        reason(vault.patch(&agent, &classic, append.clone())),
        REASON_NOT_EDITABLE
    );
    vault
        .patch(&agent, &classic, json!({ "title": "Renamed" }))
        .unwrap();
    assert_eq!(vault.get(&agent, &path)["title"], json!("Renamed"));

    let folder = vault.folder("Received", None);
    let note = vault.note("Theirs", Some(&folder), "text", true);
    vault
        .db
        .with_conn(|conn| -> AppResult<()> {
            spaces::share_for_tests(conn, "s", Some("read_only"), Some("them"), false)?;
            conn.execute_batch(
                "UPDATE collections SET space_id = 's', anchor = 1;
                 UPDATE notes SET space_id = 's' WHERE title = 'Theirs';",
            )?;
            Ok(())
        })
        .unwrap();
    let folders = vault.get(&agent, "/v1/folders");
    assert_eq!(folders["folders"][0]["can_write"], json!(false));
    let theirs = vault.get(&agent, &format!("/v1/notes/{note}"));
    assert_eq!(theirs["editable"], json!(false));
    assert!(theirs["not_editable_because"]
        .as_str()
        .unwrap()
        .contains("view only"));
    for answer in [
        vault.patch(&agent, &note, append),
        vault.call(
            &agent,
            Method::POST,
            "/v1/notes",
            json!({ "folder_id": folder }),
        ),
        vault.call(
            &agent,
            Method::DELETE,
            &format!("/v1/notes/{note}"),
            Value::Null,
        ),
    ] {
        assert_eq!(reason(answer), REASON_READ_ONLY);
    }
}

#[test]
fn a_long_list_comes_in_parts() {
    let vault = Vault::new();
    for n in 0..5 {
        vault.note(&format!("Note {n}"), None, "", true);
    }
    let agent = token(None, ALL);
    let first = vault.get(&agent, "/v1/notes?limit=3");
    assert_eq!(first["next_offset"], json!(3));
    let rest = vault.get(&agent, "/v1/notes?limit=3&offset=3");
    assert_eq!(rest["next_offset"], Value::Null);
    let mut all = titles(&first);
    all.extend(titles(&rest));
    all.sort();
    assert_eq!(all, ["Note 0", "Note 1", "Note 2", "Note 3", "Note 4"]);
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut file = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(width, height, |x, _| image::Rgb([(x % 256) as u8, 90, 20]))
        .write_to(&mut file, image::ImageFormat::Png)
        .unwrap();
    file.into_inner()
}

/// The type and the sides of an image in an answer.
fn shown(answer: &Value) -> (&str, u32, u32) {
    let file = files::sent(json!({ "data": answer["data"] }).to_string().as_bytes()).unwrap();
    let image = image::load_from_memory(&file).unwrap();
    let mime = answer["mime_type"].as_str().unwrap();
    (mime, image.width(), image.height())
}

#[test]
fn an_image_goes_where_it_was_asked_to_and_comes_back() {
    let vault = Vault::new();
    let all = token(None, ALL);
    let note = vault.note("Trip", None, "First day\n\nSecond day\nin the rain", true);
    let to = |query: &str| format!("/v1/notes/{note}/images{query}");
    let large = png(3000, 30);

    let made = vault
        .send(
            &all,
            Method::POST,
            &to("?alt=The%20%5Bold%5D%20map&after=First"),
            &large,
        )
        .unwrap();
    assert_eq!(made.status, StatusCode::CREATED);
    assert_eq!(made.edited, Some(vec![note.clone()]));
    let map = made.body["image_id"].as_str().unwrap().to_string();
    let data = format!(
        "data:image/png;base64,{}",
        vault.get(&all, &to(&format!("/{map}")))["data"]
            .as_str()
            .unwrap()
    );
    let end = vault
        .call(&all, Method::POST, &to(""), json!({ "data": data }))
        .unwrap();
    // The same file is kept once.
    assert_eq!(end.body["image_id"], json!(map));
    assert_eq!(
        vault.get(&all, &format!("/v1/notes/{note}"))["content"],
        json!(format!(
            "First day\n\n![The old map](asset:mindstream/{map})\n\nSecond day\nin the rain\n\n\
             ![](asset:mindstream/{map})\n"
        ))
    );

    // Below an empty note and one that ends in code, nothing else changes.
    for (text, above) in [("", ""), ("    code  ", "```\ncode  \n```\n\n")] {
        let note = vault.note("Other", None, text, true);
        let to = format!("/v1/notes/{note}/images");
        vault.send(&all, Method::POST, &to, &large).unwrap();
        let text = vault.get(&all, &format!("/v1/notes/{note}"))["content"].take();
        let text = text.as_str().unwrap();
        assert!(text.starts_with(&format!("{above}![](asset:")), "{text:?}");
    }

    let whole = vault.get(&all, &to(&format!("/{map}")));
    assert_eq!(shown(&whole), ("image/png", 3000, 30));
    let small = vault.get(&all, &to(&format!("/{map}?max_size=1500")));
    assert_eq!(shown(&small), ("image/jpeg", 1500, 15));
    let fits = vault.get(&all, &to(&format!("/{map}?max_size=3000")));
    assert_eq!(shown(&fits), ("image/png", 3000, 30));

    for (query, file, why) in [
        ("?after=Third", &large[..], REASON_TEXT_NOT_FOUND),
        ("?after=day", &large, REASON_TEXT_REPEATED),
        ("", &large[..200], "invalid"),
        ("", b"{\"data\": \"bm8gaW1hZ2U=\"}", "invalid"),
        ("", b"", "invalid"),
    ] {
        let sent = vault.send(&all, Method::POST, &to(query), file);
        assert_eq!(reason(sent), why, "{query}");
    }
}

#[test]
fn images_stay_within_the_token() {
    let vault = Vault::new();
    let shared = vault.folder("Shared", None);
    let all = token(None, ALL);
    let private = vault.note("Private", None, "x", true);
    let open = vault.note("Open", Some(&shared), "x", true);
    let classic = vault.note("Classic", Some(&shared), "x", false);
    let to = |note: &str| format!("/v1/notes/{note}/images");
    let file = png(4, 4);
    let made = vault
        .send(&all, Method::POST, &to(&private), &file)
        .unwrap();
    let image = made.body["image_id"].as_str().unwrap();

    let agent = token(Some(&[&shared]), ALL);
    let look = |note: &str| {
        vault.call(
            &agent,
            Method::GET,
            &format!("{}/{image}", to(note)),
            Value::Null,
        )
    };
    assert_eq!(reason(look(&private)), "not_found");
    // Of the same space, but not in this note.
    assert_eq!(reason(look(&open)), "not_found");
    for (token, note, why) in [
        (&agent, &private, "not_found"),
        (&agent, &classic, REASON_NOT_EDITABLE),
        (&token(None, &[Permission::Read]), &open, REASON_PERMISSION),
    ] {
        assert_eq!(
            reason(vault.send(token, Method::POST, &to(note), &file)),
            why
        );
    }
}

#[test]
fn a_handwritten_note_shows_its_text_and_its_pages() {
    use mindstream_storage_core::{handwriting, yrs_doc};
    let vault = Vault::new();
    let all = token(None, ALL);
    let note = vault.note("Sketch", None, "", false);
    let line = vec![(10.0, 10.0), (200.0, 40.0)];
    let state =
        yrs_doc::ink_note_for_tests(&[("a", vec![line.clone()]), ("b", vec![line]), ("c", vec![])]);
    let read = |conn: &mut Connection| -> AppResult<()> {
        conn.execute(
            "UPDATE notes SET note_kind = 'ink', yrs_state = ?2 WHERE id = ?1",
            rusqlite::params![note, state],
        )?;
        handwriting::set_active_recognizer(conn, Some("reader"))?;
        let signature = handwriting::subject(conn, "reader", &note, None)?
            .unwrap()
            .pages[0]
            .signature
            .clone();
        handwriting::set_recognized_text(conn, "reader", &note, "a", &signature, "Buy milk\n")?;
        Ok(())
    };
    vault.db.with_conn_mut(read).unwrap();

    let path = format!("/v1/notes/{note}");
    let found = vault.get(&all, &path);
    let text = found["content"].as_str().unwrap();
    assert!(text.starts_with("Page 1\n\nBuy milk\n\nPage 2 ("), "{text}");
    assert!(text.ends_with("Page 3 (blank)"), "{text}");
    assert_eq!(
        (&found["pages"], &found["editable"]),
        (&json!(3), &json!(false))
    );

    let page = vault.get(&all, &format!("{path}/pages/2?max_size=100"));
    assert_eq!(shown(&page).1, 100);
    let look = |path: String| reason(vault.call(&all, Method::GET, &path, Value::Null));
    assert_eq!(look(format!("{path}/pages/3")), "invalid");
    for number in ["0", "4", "x"] {
        assert_eq!(look(format!("{path}/pages/{number}")), "not_found");
    }
    let typed = vault.note("Typed", None, "x", true);
    assert_eq!(look(format!("/v1/notes/{typed}/pages/1")), "invalid");
}

/// A PDF with a page for each of `pages`, whose lines it has, and on the
/// first one a field to fill in.
fn pdf(pages: &[&[&str]]) -> Vec<u8> {
    let count = pages.len();
    let kids: Vec<_> = (0..count).map(|at| format!("{} 0 R", 5 + at * 2)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!(
            "<< /Type /Pages /Count {count} /Kids [{}] >>",
            kids.join(" ")
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /Rect [72 100 200 120] >>".into(),
    ];
    for (at, lines) in pages.iter().enumerate() {
        let drawn: Vec<_> = lines.iter().map(|line| format!("({line}) Tj T*")).collect();
        let drawn = format!("BT /F 12 Tf 14 TL 72 700 Td {} ET", drawn.join(" "));
        let fields = if at == 0 { "/Annots [4 0 R]" } else { "" };
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents {} 0 R \
             /Resources << /Font << /F 3 0 R >> >> {fields} >>",
            6 + at * 2
        ));
        objects.push(format!(
            "<< /Length {} >> stream\n{drawn}\nendstream",
            drawn.len()
        ));
    }
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut places = Vec::new();
    for (at, object) in objects.iter().enumerate() {
        places.push(file.len());
        file.extend(format!("{} 0 obj\n{object}\nendobj\n", at + 1).into_bytes());
    }
    let table = file.len();
    let size = objects.len() + 1;
    file.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").into_bytes());
    for place in places {
        file.extend(format!("{place:010} 00000 n \n").into_bytes());
    }
    file.extend(
        format!("trailer << /Size {size} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF").into_bytes(),
    );
    file
}

fn pixel(answer: &Value, x: u32, y: u32) -> [u8; 3] {
    let file = files::from_base64(answer["data"].as_str().unwrap()).unwrap();
    image::load_from_memory(&file)
        .unwrap()
        .into_rgb8()
        .get_pixel(x, y)
        .0
}

#[test]
fn a_pdf_is_added_found_and_read_with_its_marks() {
    let vault = Vault::new();
    let all = token(None, ALL);
    let file = pdf(&[&["The quick brown fox", "jumps over"], &["Second page"]]);
    let made = vault
        .send(
            &all,
            Method::POST,
            "/v1/pdfs?title=Report&tags=work,%23home",
            &file,
        )
        .unwrap();
    assert_eq!(made.status, StatusCode::CREATED);
    assert_eq!(
        (&made.body["kind"], &made.body["tags"]),
        (&json!("pdf"), &json!(["home", "work"]))
    );
    let id = made.body["id"].as_str().unwrap().to_string();
    let path = format!("/v1/notes/{id}");

    let found = vault.get(&all, "/v1/search?q=fox");
    assert_eq!(titles(&found), ["Report"]);
    assert_eq!(found["not_searched_yet"], Value::Null);

    let read = vault.get(&all, &path);
    let plain = "Page 1\n\nThe quick brown fox\njumps over\n\nPage 2\n\nSecond page";
    assert_eq!(read["content"], json!(plain));
    assert_eq!(
        (&read["pages"], &read["next_page"]),
        (&json!(2), &Value::Null)
    );
    let rest = vault.get(&all, &format!("{path}?from_page=2"));
    assert_eq!(rest["content"], json!("Page 2\n\nSecond page"));

    // Yellow over "quick", a comment that is done, one that was deleted.
    let marks = json!({
        "a": { "type": "highlight", "pageIndex": 0, "color": "#ffff00", "opacity": 0.5,
               "rects": [{ "x": 94.0, "y": 697.0, "width": 32.0, "height": 12.0 }] },
        "b": { "type": "comment", "pageIndex": 0, "color": "#ff0000", "opacity": 0.2,
               "rects": [{ "x": 300.0, "y": 300.0, "width": 50.0, "height": 50.0 }],
               "body": "Why?", "resolved": true },
        "c": { "type": "comment", "pageIndex": 0, "color": "#ff0000", "opacity": 0.2,
               "rects": [], "body": "Gone", "deletedAt": "2027-01-01" },
        "d": { "type": "ink", "pageIndex": 1, "color": "#0000ff", "opacity": 1.0, "rects": [],
               "strokes": [{ "width": 20.0, "color": "#0000ff",
                             "points": [{ "x": 100.0, "y": 400.0 }, { "x": 500.0, "y": 400.0 }] }] },
    });
    let form = json!({ "4R": { "value": "Ada" } });
    let state = mindstream_storage_core::yrs_doc::maps_for_tests(&[
        ("pdf_annotations", marks),
        ("pdf_form_values", form),
    ]);
    let sql = "UPDATE notes SET yrs_state = ?2 WHERE id = ?1";
    vault
        .db
        .with_conn(|conn| Ok(conn.execute(sql, rusqlite::params![id, state])?))
        .unwrap();
    let read = vault.get(&all, &path);
    let marked = "- Highlight on \"quick\"\n- Comment (resolved): Why?\n\
                  - The field \"Name\" is filled in with \"Ada\"";
    assert_eq!(
        read["content"],
        json!(format!(
            "Page 1\n\nThe quick brown fox\njumps over\n\nMarked on this page:\n{marked}\n\n\
             Page 2\n\nSecond page\n\nMarked on this page:\n\
             - Drawn or written by hand; see the picture of the page"
        ))
    );

    let first = vault.get(&all, &format!("{path}/pages/1?max_size=800"));
    assert_eq!(shown(&first), ("image/png", 600, 800));
    assert_eq!(first["marked"], json!(marked));
    assert_eq!(pixel(&first, 125, 92), [255, 255, 128]);
    assert_eq!(pixel(&first, 20, 20), [255; 3]);
    assert_eq!(pixel(&first, 325, 475), [255, 204, 204]);
    let second = vault.get(&all, &format!("{path}/pages/2?max_size=400"));
    assert_eq!(shown(&second).1, 300);
    assert_eq!(pixel(&second, 150, 200), [0, 0, 255]);

    let no_pdf = vault.send(&all, Method::POST, "/v1/pdfs", b"%PDF-1.7 and then nothing");
    assert_eq!(reason(no_pdf), "invalid");
    let past = vault.call(
        &all,
        Method::GET,
        &format!("{path}?from_page=3"),
        Value::Null,
    );
    assert_eq!(reason(past), "not_found");

    vault
        .db
        .with_conn(|conn| Ok(conn.execute("DELETE FROM assets", [])?))
        .unwrap();
    let read = vault.get(&all, &path)["content"].take();
    assert!(read.as_str().unwrap().contains("not come to this device"));
}

#[test]
fn a_drawing_is_made_shown_and_changed() {
    let vault = Vault::new();
    let (mine, shared) = (vault.folder("Mine", None), vault.folder("Shared", None));
    let all = [Permission::Read, Permission::Write];
    let agent = token(Some(&[&mine]), &all);
    let new = json!({
        "title": "Flow",
        "tags": ["#work"],
        "nodes": [{ "id": "a", "text": "Begin", "color": "red" }, { "id": "b", "text": "End" }],
        "edges": [{ "from": "a", "to": "b", "text": "go" }],
    });
    let post =
        |token: &Token, body: &Value| vault.call(token, Method::POST, "/v1/drawings", body.clone());
    let made = post(&agent, &new).unwrap();
    assert_eq!(made.status, StatusCode::CREATED);
    let id = made.body["id"].as_str().unwrap().to_string();
    assert_eq!(
        (
            &made.body["kind"],
            &made.body["folder_id"],
            &made.body["tags"]
        ),
        (&json!("freeform"), &json!(mine), &json!(["work"]))
    );
    assert!(post(&agent, &json!({ "nodes": [] })).is_err());
    assert_eq!(
        reason(post(&token(Some(&[&mine]), &all[..1]), &new)),
        REASON_PERMISSION
    );

    let note = format!("/v1/notes/{id}");
    let read = vault.get(&agent, &note);
    assert_eq!(read["content"], json!("Begin\nEnd\ngo"));
    assert_eq!(read["drawing"]["edges"][0]["to"], json!("b"));
    let page = vault.get(&agent, &format!("{note}/pages/1?max_size=400"));
    assert_eq!(shown(&page).2, 400);
    assert_eq!(pixel(&page, 2, 2), [255; 3]);

    // A change keeps the drawing from before in the history.
    let to = format!("/v1/drawings/{id}");
    let change = json!({ "change": [{ "id": "a", "text": "Start" }], "remove": ["b"] });
    let changed = vault.call(&agent, Method::PATCH, &to, change).unwrap();
    assert_eq!(changed.edited, Some(vec![id.clone()]));
    assert_eq!(vault.versions(&id).len(), 1);
    let kept: Value = serde_json::from_str(&vault.versions(&id)[0]).unwrap();
    let kept = files::from_base64(kept["data"].as_str().unwrap()).unwrap();
    assert!(Scene::read(&kept).all_text().contains("Begin"));
    let read = vault.get(&agent, &note);
    assert_eq!(
        read["drawing"]["nodes"],
        json!([{ "id": "a", "text": "Start", "shape": "rectangle", "color": "red" }])
    );
    assert_eq!(read["drawing"]["edges"], json!([]));
    vault
        .call(&agent, Method::PATCH, &to, json!({ "remove": ["a"] }))
        .unwrap();
    assert_eq!(vault.versions(&id).len(), 1);
    let blank = vault.call(&agent, Method::GET, &format!("{note}/pages/1"), Value::Null);
    assert!(blank.is_err());

    let other = token(Some(&[&shared]), &all);
    let change = json!({ "arrange": true });
    let refused = vault.call(&other, Method::PATCH, &to, change.clone());
    assert!(matches!(refused, Err(AppError::NotFound(_))));
    let words = vault.note("Words", Some(&mine), "x", true);
    let to = format!("/v1/drawings/{words}");
    assert!(vault.call(&agent, Method::PATCH, &to, change).is_err());
}

#[test]
fn a_long_pdf_comes_in_parts() {
    let vault = Vault::new();
    let all = token(None, ALL);
    let page = vec!["A line of the book, which goes on and on like this"; 300];
    let file = pdf(&[&page, &page, &page, &page]);
    let made = vault.send(&all, Method::POST, "/v1/pdfs", &file).unwrap();
    let path = format!("/v1/notes/{}", made.body["id"].as_str().unwrap());
    let part = vault.get(&all, &path);
    assert_eq!((&part["pages"], &part["next_page"]), (&json!(4), &json!(3)));
    let rest = vault.get(&all, &format!("{path}?from_page=3"));
    assert_eq!(rest["next_page"], Value::Null);
    assert!(rest["content"].as_str().unwrap().starts_with("Page 3\n"));
}

#[test]
fn handwriting_over_a_pdf_or_a_picture_is_shown_on_it() {
    let vault = Vault::new();
    let all = token(None, ALL);
    let note = vault.note("Worksheet", None, "", false);
    let red = image::RgbImage::from_pixel(50, 100, image::Rgb([250, 0, 0]));
    let mut picture = std::io::Cursor::new(Vec::new());
    red.write_to(&mut picture, image::ImageFormat::Png).unwrap();
    let fill = |conn: &mut Connection| -> AppResult<()> {
        let keep = |mime: &str, file: &[u8]| assets::store_deduped(conn, &note, mime, file);
        let printed = keep("application/pdf", &pdf(&[&["Front"], &["Solve this"]]))?.id;
        let red = keep("image/png", picture.get_ref())?.id;
        let page = |id: &str, background: Value| json!({ "id": id, "width": 1200, "height": 1600, "background": background });
        let scan = json!({ "kind": "image", "assetId": red, "pageIndex": 0, "text": "A scan" });
        let pages = json!({
            "a": page("a", json!({ "assetId": printed, "pageIndex": 1 })),
            "b": page("b", scan),
            "c": page("c", json!({ "assetId": "asset_gone", "pageIndex": 0 })),
        });
        let state = mindstream_storage_core::yrs_doc::maps_for_tests(&[
            ("ink:pages", pages),
            ("ink:pageOrder", json!({ "a": 1, "b": 2, "c": 3 })),
        ]);
        conn.execute(
            "UPDATE notes SET note_kind = 'ink', yrs_state = ?2 WHERE id = ?1",
            rusqlite::params![note, state],
        )?;
        Ok(())
    };
    vault.db.with_conn_mut(fill).unwrap();
    assert_eq!(index(&vault.db, &all).unwrap(), 0);
    assert_eq!(
        titles(&vault.get(&all, "/v1/search?q=solve")),
        ["Worksheet"]
    );

    let path = format!("/v1/notes/{note}");
    let content = vault.get(&all, &path)["content"].take();
    let content = content.as_str().unwrap();
    assert!(
        content.starts_with(
            "Page 1\n\nSolve this\n\nHandwriting (none)\n\n\
             Page 2\n\nA scan\n\nHandwriting (none)\n\nPage 3"
        ),
        "{content}"
    );
    let first = vault.get(&all, &format!("{path}/pages/1?max_size=800"));
    assert_eq!(shown(&first), ("image/png", 600, 800));
    let second = vault.get(&all, &format!("{path}/pages/2?max_size=400"));
    assert_eq!(shown(&second).1, 300);
    assert_eq!(pixel(&second, 150, 200), [250, 0, 0]);
    let gone = vault.call(&all, Method::GET, &format!("{path}/pages/3"), Value::Null);
    assert_eq!(reason(gone), "invalid");
}
