//! The engine reached only through its seams, with no disk, as a browser runs
//! it. The app's suite in `src-tauri/src/import/tests.rs` covers each format in
//! depth.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{self, Cursor, Read};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use rusqlite::Connection;

use super::tar_files::TarFiles;
use super::*;
use crate::error::AppError;
use crate::migrations;

#[derive(Clone, Default)]
struct MemoryFiles(Rc<BTreeMap<String, Vec<u8>>>);

impl MemoryFiles {
    fn new(files: &[(&str, &[u8])]) -> Self {
        Self(Rc::new(
            files
                .iter()
                .map(|(path, bytes)| (path.to_string(), bytes.to_vec()))
                .collect(),
        ))
    }
}

impl ImportFiles for MemoryFiles {
    fn walk(&self, skip: &dyn Fn(&str) -> bool) -> Vec<ImportEntry> {
        walk_paths(self.0.keys().map(String::as_str), skip)
    }

    fn root_files(&self) -> io::Result<Vec<String>> {
        Ok(self
            .0
            .keys()
            .filter(|path| !path.contains('/'))
            .cloned()
            .collect())
    }

    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, path.to_string()))
    }

    fn read_range(&self, path: &str, start: u64, length: usize) -> io::Result<Vec<u8>> {
        let bytes = self.read(path)?;
        let start = (start as usize).min(bytes.len());
        let end = (start + length).min(bytes.len());
        Ok(bytes[start..end].to_vec())
    }

    fn stream(&self, path: &str) -> io::Result<Box<dyn Read>> {
        Ok(Box::new(Cursor::new(self.read(path)?)))
    }

    fn is_file(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }

    fn is_dir(&self, path: &str) -> bool {
        let prefix = format!("{path}/");
        self.0.keys().any(|entry| entry.starts_with(&prefix))
    }

    fn modified(&self, _path: &str) -> Option<String> {
        Some("2024-03-04T05:06:07+00:00".into())
    }
}

struct MemoryStore(RefCell<Connection>);

impl MemoryStore {
    fn new() -> Self {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        migrations::run(&mut conn).unwrap();
        Self(RefCell::new(conn))
    }

    fn note(&self, title: &str) -> (String, String) {
        self.0
            .borrow()
            .query_row(
                "SELECT id, body FROM notes WHERE title = ?1",
                [title],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }
}

impl ImportStore for MemoryStore {
    fn with_conn_mut<T>(
        &self,
        write: impl FnOnce(&mut Connection) -> AppResult<T>,
    ) -> AppResult<T> {
        write(&mut self.0.borrow_mut())
    }
}

fn options(kind: ImportSourceKind) -> ImportOptions {
    ImportOptions {
        source_path: String::new(),
        kind: Some(kind),
        destination_collection_id: None,
        create_folder_named: Some("Imported".into()),
        import_attachments: true,
        max_attachment_bytes: DEFAULT_MAX_ATTACHMENT_BYTES,
        unresolved_links: UnresolvedLinks::default(),
    }
}

fn run(
    store: &MemoryStore,
    kind: ImportSourceKind,
    files: Box<dyn ImportFiles>,
    file_name: &str,
) -> ImportReport {
    let mut source = build_source(kind, files, file_name);
    run_import(
        store,
        source.as_mut(),
        &options(kind),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap()
}

fn joplin_item(title: &str, body: &str, fields: &[(&str, &str)]) -> Vec<u8> {
    let meta: String = fields
        .iter()
        .map(|(key, value)| format!("{key}: {value}\n"))
        .collect();
    format!("{title}\n\n{body}\n\n{meta}").into_bytes()
}

const NOTE_A: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f9";
const NOTE_B: &str = "1b2c3d4e5f60718293a4b5c6d7e8f9a0";

fn jex_with(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (path, bytes) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_path(path).unwrap();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append(&header, bytes.as_slice()).unwrap();
    }
    builder.into_inner().unwrap()
}

#[test]
fn a_vault_imports_with_its_links_and_attachments() {
    let files = MemoryFiles::new(&[
        ("Index.md", b"See [[Other]] and ![[photo.png]]."),
        ("Sub/Other.md", b"# Other\n\nBack to [[Index]]."),
        ("pics/photo.png", &[137, 80, 78, 71]),
        (".obsidian/app.json", b"{}"),
        (".DS_Store", b"junk"),
    ]);
    assert_eq!(
        detect::detect_directory_kind(&files),
        ImportSourceKind::Obsidian
    );

    let store = MemoryStore::new();
    let report = run(&store, ImportSourceKind::Obsidian, Box::new(files), "");

    assert_eq!(report.notes_created, 2);
    assert_eq!(report.links_resolved, 2);
    assert_eq!(report.attachments_imported, 1);
    assert_eq!(report.errors, 0);
    let (other, _) = store.note("Other");
    let (_, index) = store.note("Index");
    assert!(index.contains(&other), "the link names the note: {index}");
    assert!(index.contains("asset:mindstream/"), "{index}");
}

/// The note's body with each stored attachment spelled as `{contents}`. The
/// tests below give every file its own path as contents, so this shows which
/// file a link reaches.
fn body_with_files(store: &MemoryStore, title: &str) -> String {
    let (_, mut body) = store.note(title);
    let conn = store.0.borrow();
    let mut assets = conn.prepare("SELECT id, bytes FROM assets").unwrap();
    let assets = assets
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
        })
        .unwrap();
    for asset in assets {
        let (id, bytes) = asset.unwrap();
        let contents = String::from_utf8(bytes).unwrap();
        body = body.replace(
            &format!("asset:mindstream/{id}"),
            &format!("{{{contents}}}"),
        );
    }
    body
}

/// Import one note, `Notes/Note.md`, next to `files`.
fn import_note(kind: ImportSourceKind, body: &str, files: &[&str]) -> (String, ImportReport) {
    let mut entries: Vec<(&str, &[u8])> = vec![("Notes/Note.md", body.as_bytes())];
    entries.extend(files.iter().map(|path| (*path, path.as_bytes())));
    let store = MemoryStore::new();
    let report = run(&store, kind, Box::new(MemoryFiles::new(&entries)), "");
    assert_eq!(report.errors, 0);
    (body_with_files(&store, "Note"), report)
}

const AWKWARD_NAMES: &[&str] = &[
    "Pasted image 20240101120000.png",
    "photo (1).png",
    "photo (1.png",
    "photo 1).png",
    "100%.png",
    "a%20b.png",
    "50% (a) b%20c.png",
    "shot [1].png",
    "shot [1.png",
    "shot 1].png",
    "a `b` c.png",
    "an \"odd\" one.png",
    "a <b> c.png",
    "Bildschirmfoto für Übung.png",
];

#[test]
fn an_embed_imports_its_file_whatever_the_name() {
    for name in AWKWARD_NAMES {
        let path = format!("attachments/{name}");
        for embed in [
            format!("![[{name}]]"),
            format!("![[{name}|300]]"),
            format!("![[{path}]]"),
        ] {
            let (body, report) = import_note(
                ImportSourceKind::Obsidian,
                &format!("{embed} end"),
                &[&path],
            );
            assert_eq!(report.attachments_imported, 1, "{embed}: {body}");
            // The text between the brackets may be escaped, never cut.
            let (alt, rest) = body.split_once("](").unwrap();
            assert_eq!(rest, format!("{{{path}}}) end"), "{embed}: {body}");
            let alt = alt.strip_prefix("![").unwrap().replace('\\', "");
            assert!(path.ends_with(&alt), "{embed}: {body}");
        }
    }
}

#[test]
fn a_markdown_link_imports_its_file_whatever_the_name() {
    let picture = "../files/Pasted image (1).png";
    for kind in [
        ImportSourceKind::Obsidian,
        ImportSourceKind::Gfm,
        ImportSourceKind::JoplinMarkdown,
    ] {
        for (target, title) in [
            (picture.to_string(), ""),
            (picture.to_string(), " \"A (long) title :)\""),
            (picture.to_string(), " 'Title'"),
            (format!("<{picture}>"), ""),
            (format!("<{picture}>"), " \"Title\""),
            (picture.to_string(), " (Title)"),
            ("../files/Pasted%20image%20(1).png".to_string(), ""),
            (
                "../files/Pasted%20image%20%281%29.png".to_string(),
                " (Title)",
            ),
            ("../files/Pasted%20image%20\\(1\\).png".to_string(), ""),
        ] {
            for bang in ["", "!"] {
                let link = |target: &str| format!("a {bang}[text]({target}{title}) b (c)");
                let (body, report) =
                    import_note(kind, &link(&target), &["files/Pasted image (1).png"]);
                assert_eq!(
                    report.attachments_imported, 1,
                    "{kind:?} {target}{title}: {body}"
                );
                assert_eq!(body, link("{files/Pasted image (1).png}"));
            }
        }
    }
}

#[test]
fn a_percent_sign_in_a_name_is_not_always_an_escape() {
    for (target, file) in [
        ("100%.png", "Notes/100%.png"),
        ("a%20b.png", "Notes/a%20b.png"),
        ("a%2520b.png", "Notes/a%20b.png"),
        ("C%23.png", "Notes/C#.png"),
        ("manual.pdf#page=3", "Notes/manual.pdf"),
        ("a (1 ).png", "Notes/a (1 ).png"),
        ("Plan v1 (2)", "Notes/Plan v1 (2)"),
    ] {
        let (body, _) = import_note(ImportSourceKind::Gfm, &format!("[x]({target})"), &[file]);
        assert_eq!(body, format!("[x]({{{file}}})"), "{target}");
    }
    // Both files exist: a Markdown link is encoded, an embed is not.
    let both = ["Notes/a b.png", "Notes/a%20b.png"];
    let (body, _) = import_note(ImportSourceKind::Obsidian, "![x](a%20b.png)", &both);
    assert_eq!(body, "![x]({Notes/a b.png})");
    let (body, _) = import_note(ImportSourceKind::Obsidian, "![[a%20b.png]]", &both);
    assert_eq!(body, "![a%20b.png]({Notes/a%20b.png})");
}

#[test]
fn a_name_with_a_space_is_found_by_name_only() {
    let file = "Deep/er/Pasted image 1.png";
    let (body, _) = import_note(
        ImportSourceKind::Obsidian,
        "![[Pasted image 1.png]] ![x](Pasted%20image%201.png) ![x](Pasted image 1.png)",
        &[file],
    );
    assert_eq!(
        body,
        format!("![Pasted image 1.png]({{{file}}}) ![x]({{{file}}}) ![x]({{{file}}})")
    );
}

#[test]
fn an_embed_in_a_table_imports_its_file() {
    let (body, _) = import_note(
        ImportSourceKind::Obsidian,
        "| a |\n| --- |\n| ![[my pic.png\\|100]] |\n",
        &["my pic.png"],
    );
    assert_eq!(body, "| a |\n| --- |\n| ![my pic.png]({my pic.png}) |\n");
}

#[test]
fn a_link_text_can_hold_escapes_code_and_a_picture() {
    let (body, _) = import_note(
        ImportSourceKind::Gfm,
        "![Shot \\[1\\]](a b.png) [`c d.pdf`](c d.pdf) [![small](a b.png)](c d.pdf)",
        &["Notes/a b.png", "Notes/c d.pdf"],
    );
    assert_eq!(
        body,
        "![Shot \\[1\\]]({Notes/a b.png}) [`c d.pdf`]({Notes/c d.pdf}) \
         [![small]({Notes/a b.png})]({Notes/c d.pdf})"
    );
}

#[test]
fn a_name_with_a_space_stays_as_it_is_in_code() {
    let code = "`![x](a b.png)` `![[a b.png]]` \\![x](a b.png)\n\n\
                ```md\n![x](a b.png)\n![[a b.png]]\n```\n\n    ![x](a b.png)\n";
    let (body, report) = import_note(ImportSourceKind::Obsidian, code, &["Notes/a b.png"]);
    assert_eq!(report.attachments_imported, 0);
    assert_eq!(body, code);
}

#[test]
fn a_stray_backtick_or_bracket_does_not_hide_a_later_picture() {
    let (body, _) = import_note(
        ImportSourceKind::Gfm,
        "A ` and a [ here.\n\n![x](a b.png)\n\nAnother `.",
        &["Notes/a b.png"],
    );
    assert_eq!(
        body,
        "A ` and a [ here.\n\n![x]({Notes/a b.png})\n\nAnother `."
    );
}

#[test]
fn a_file_that_is_not_in_the_source_is_counted() {
    for (kind, body, missing) in [
        (
            ImportSourceKind::Gfm,
            "![x](gone 1.png) ![x](<gone 1.png>)",
            1,
        ),
        (
            ImportSourceKind::Gfm,
            "![x](a.png) [x](b.pdf) ![x](no-extension)",
            3,
        ),
        (ImportSourceKind::Gfm, "`![x](a.png)` \\![x](a.png)", 0),
        (
            ImportSourceKind::Gfm,
            "![x](https://example.com/a.png) ![x](//example.com/a.png) \
             ![x](data:image/png;base64,AA) [x](example.com) [x](#a.png) \
             [x](mailto:a@example.com) [x](Gone.md) [x](Node.js)",
            0,
        ),
        (
            ImportSourceKind::Gfm,
            "![x](here.png) [x](../Notes/here.png)",
            0,
        ),
        (
            ImportSourceKind::Obsidian,
            "![[gone 1.png|300]] [[gone.pdf]]",
            2,
        ),
        (
            ImportSourceKind::Obsidian,
            "[a](gone.pdf#page=1) [b](./gone.pdf#page=2) [[gone.pdf]]",
            1,
        ),
        (
            ImportSourceKind::Obsidian,
            "[[https://example.com/gone.pdf]] ![x](//example.com/gone.png)",
            0,
        ),
        (
            ImportSourceKind::Obsidian,
            "![[here.png]] ![[Gone]] [[Node.js]]",
            0,
        ),
    ] {
        let (_, report) = import_note(kind, body, &["Notes/here.png"]);
        assert_eq!(report.attachments_missing, missing, "{body}");
    }
}

#[test]
fn a_missing_embed_keeps_its_name_and_makes_no_note() {
    let files = MemoryFiles::new(&[("Note.md", b"![[gone 1.png|300]] and [[Gone]]")]);
    let store = MemoryStore::new();
    let mut source = build_source(ImportSourceKind::Obsidian, Box::new(files), "");
    let report = run_import(
        &store,
        source.as_mut(),
        &ImportOptions {
            unresolved_links: UnresolvedLinks::CreatePlaceholder,
            ..options(ImportSourceKind::Obsidian)
        },
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(
        (report.placeholders_created, report.attachments_missing),
        (1, 1)
    );
    let (gone, _) = store.note("Gone");
    assert_eq!(
        store.note("Note").1,
        format!("gone 1.png and [Gone](mindstream://note/{gone})")
    );
}

#[test]
fn a_joplin_or_evernote_file_the_export_lacks_is_counted() {
    let body = format!("![](:/{NOTE_B}) [scan 1.pdf](:/{NOTE_B}0) [a note](:/{NOTE_B}1)");
    let item = joplin_item("Note", &body, &[("id", NOTE_A), ("type_", "1")]);
    // The export describes this file but does not hold it.
    let resource = joplin_item("pic.png", "", &[("id", NOTE_B), ("type_", "4")]);
    let files = MemoryFiles::new(&[
        (&format!("{NOTE_A}.md"), &item),
        (&format!("{NOTE_B}.md"), &resource),
    ]);
    let store = MemoryStore::new();
    let report = run(&store, ImportSourceKind::JoplinRaw, Box::new(files), "");
    assert_eq!(report.attachments_missing, 2);

    let enex = b"<en-export><note><title>Note</title><content><![CDATA[<en-note>\
        <en-media hash=\"00\" type=\"image/png\"/></en-note>]]></content></note></en-export>";
    let files = MemoryFiles::new(&[("x.enex", enex)]);
    let store = MemoryStore::new();
    let report = run(
        &store,
        ImportSourceKind::Evernote,
        Box::new(files),
        "x.enex",
    );
    assert_eq!(report.attachments_missing, 1);
}

#[test]
fn a_picture_in_a_nested_list_is_not_code() {
    for body in [
        "- a\n\t- ![[b.png]]",
        "- a\n\t- c\n\n\t\t![[b.png]]",
        "1. a\n    - ![[b.png]]",
        "1. a\n\n    ![[b.png]]",
        "> - a\n>     - ![[b.png]]",
        "Text\n    ![[b.png]]",
    ] {
        let (imported, _) = import_note(ImportSourceKind::Obsidian, body, &["b.png"]);
        assert_eq!(imported, body.replace("![[b.png]]", "![b.png]({b.png})"));
    }
    for code in [
        "Text\n\n    ![[b.png]]\n\n    ![[b.png]]",
        "Text\n\n\t![[b.png]]",
        "- a\n\nText\n\n    ![[b.png]]",
        "- a\n\n      ![[b.png]]",
        "- a\n\t- ```md\n\t  ![[b.png]]\n\t  ```",
        "## Heading\n    ![[b.png]]",
        "Title\n===\n    ![[b.png]]",
        "-     ![[b.png]]",
        "- a\n  - b\n\n  c\n\n      ![[b.png]]",
    ] {
        let (imported, _) = import_note(ImportSourceKind::Obsidian, code, &["b.png"]);
        assert_eq!(imported, code);
    }
}

#[test]
fn a_wikilink_to_a_file_imports_the_file() {
    let (body, report) = import_note(
        ImportSourceKind::Obsidian,
        "[[my plan.pdf]] [[my plan.pdf|the plan]] [[my plan.pdf#page=2]] [[Note]] \\[[my plan.pdf]]",
        &["files/my plan.pdf", "Note"],
    );
    let file = "{files/my plan.pdf}";
    assert!(
        body.starts_with(&format!(
            "[my plan.pdf]({file}) [the plan]({file}) [my plan.pdf#page=2]({file}) \
             [Note](mindstream://note/"
        )) && body.ends_with(" \\[[my plan.pdf]]"),
        "{body}"
    );
    assert_eq!((report.links_resolved, report.links_unresolved), (1, 0));
}

#[test]
fn a_file_link_reaches_the_file_it_names() {
    // The path the embed is written as exists below the note's folder too.
    let (body, _) = import_note(
        ImportSourceKind::Obsidian,
        "![[a.pdf]] ![[a%20b.pdf#page=1]]",
        &["Notes/a.pdf", "Notes/Notes/a.pdf", "Notes/a b.pdf"],
    );
    assert_eq!(
        body,
        "![a.pdf]({Notes/a.pdf}) ![a%20b.pdf#page=1]({Notes/a b.pdf})"
    );
    // An address is not the local file it ends in.
    let address = "![x](//example.com/a.png) ![[https://example.com/a.png]]";
    let (body, report) = import_note(ImportSourceKind::Obsidian, address, &["a.png"]);
    assert_eq!(report.attachments_imported, 0, "{body}");
}

#[test]
fn an_html_picture_imports_its_file() {
    for (html, markdown) in [
        (
            "a <img src=\"a b.png\" width=\"300\"> b",
            "a ![]({Notes/a b.png}) b",
        ),
        (
            "<IMG width=300 alt='My [old] pic' src='a%20b.png'/>",
            "![My \\[old\\] pic]({Notes/a b.png})",
        ),
        ("<img\n  src=c&amp;d.png\n>", "![]({Notes/c&d.png})"),
        ("| <img src=\"a b.png\"> |", "| ![]({Notes/a b.png}) |"),
        (
            "[<img src=\"a b.png\">](c&d.png)",
            "[![]({Notes/a b.png})]({Notes/c&d.png})",
        ),
        // Markdown inside an HTML block is text up to a blank line.
        (
            "<p align=\"center\">\n<img src=\"a b.png\">\n</p>",
            "<p align=\"center\">\n\n\n![]({Notes/a b.png})\n\n\n</p>",
        ),
    ] {
        for kind in [
            ImportSourceKind::Obsidian,
            ImportSourceKind::Gfm,
            ImportSourceKind::JoplinMarkdown,
        ] {
            let (body, report) = import_note(kind, html, &["Notes/a b.png", "Notes/c&d.png"]);
            assert_eq!((body.as_str(), report.attachments_missing), (markdown, 0));
        }
    }
    for untouched in [
        "`<img src=\"a b.png\">` \\<img src=\"a b.png\">\n\n```html\n<img src=\"a b.png\">\n```",
        "<img src=\"https://example.com/a%20b.png\" width=\"300\">",
        "<img alt=\"no source\"> <imgs src=\"a b.png\"> <img src=\"a b.png\"",
    ] {
        let (body, report) = import_note(ImportSourceKind::Gfm, untouched, &["Notes/a b.png"]);
        assert_eq!((body.as_str(), report.attachments_missing), (untouched, 0));
    }
    let (_, report) = import_note(ImportSourceKind::Gfm, "<img src=\"gone 1.png\">", &[]);
    assert_eq!(report.attachments_missing, 1);
}

#[test]
fn a_resized_joplin_picture_reaches_its_file() {
    let body =
        format!("<img src=\":/{NOTE_B}\" alt=\"scan\" width=\"300\" class=\"jop-noMdConv\">");
    let item = joplin_item("Note", &body, &[("id", NOTE_A), ("type_", "1")]);
    let resource = joplin_item(
        "pic.png",
        "",
        &[("id", NOTE_B), ("type_", "4"), ("file_extension", "png")],
    );
    let files = MemoryFiles::new(&[
        (&format!("{NOTE_A}.md"), &item),
        (&format!("{NOTE_B}.md"), &resource),
        (&format!("resources/{NOTE_B}.png"), b"bytes"),
    ]);
    let store = MemoryStore::new();
    let report = run(&store, ImportSourceKind::JoplinRaw, Box::new(files), "");
    assert_eq!(report.attachments_imported, 1);
    assert_eq!(body_with_files(&store, "Note").trim(), "![scan]({bytes})");
}

#[test]
fn a_reference_link_imports_its_file() {
    let file = "{Notes/a b.png}";
    for (body, imported) in [
        (
            "![x][Pic]\n\n[pic]: a%20b.png",
            format!("![x][Pic]\n\n[pic]: {file}"),
        ),
        (
            "[pic]: <a b.png> \"Title\"\n![pic]",
            format!("[pic]: {file} \"Title\"\n![pic]"),
        ),
        (
            "[x][pic]\n\n- [pic]: a b.png 'Title'",
            format!("[x][pic]\n\n- [pic]: {file} 'Title'"),
        ),
        (
            "![x][]\n\n> [y]: gone.md\n> [x]: a%20b.png",
            format!("![x][]\n\n> [y]: gone.md\n> [x]: {file}"),
        ),
        (
            "[x]:\n  a%20b.png\n\n![x]",
            format!("[x]:\n  {file}\n\n![x]"),
        ),
    ] {
        let (body, report) = import_note(ImportSourceKind::Obsidian, body, &["Notes/a b.png"]);
        assert_eq!(body, imported);
        assert_eq!(report.attachments_missing, 0);
    }
    let (body, _) = import_note(
        ImportSourceKind::Gfm,
        "[Anna]: see [x](a b.png)",
        &["Notes/a b.png"],
    );
    assert_eq!(body, format!("[Anna]: see [x]({file})"));
    for (body, missing) in [
        ("![x][a] [y][b]\n\n[a]: gone 1\n[b]: <gone 2.pdf>", 2),
        ("[a]: https://example.com/a%20b.png\n[b]: #a.png", 0),
        ("`[a]: a b.png`\n\n```\n[a]: a%20b.png\n```", 0),
        // Not definitions: a paragraph goes on, a footnote, a line of a chat.
        ("Text\n[a]: a%20b.png", 0),
        ("[^1]: gone.pdf\n\n[Anna]: I sent plan.pdf", 0),
    ] {
        let (after, report) = import_note(ImportSourceKind::Obsidian, body, &["Notes/a b.png"]);
        assert_eq!(
            (after.as_str(), report.attachments_missing),
            (body, missing)
        );
    }
}

#[test]
fn a_reference_link_reaches_a_note() {
    let files = MemoryFiles::new(&[
        ("Note.md", b"[x][o]\n\n[o]: <My other.md> \"Title\""),
        ("My other.md", b"x"),
    ]);
    let store = MemoryStore::new();
    let report = run(&store, ImportSourceKind::Gfm, Box::new(files), "");
    let (other, _) = store.note("My other");
    assert_eq!(
        store.note("Note").1,
        format!("[x][o]\n\n[o]: mindstream://note/{other} \"Title\"")
    );
    assert_eq!(report.links_resolved, 1);
}

/// macOS writes a file name's `ü` as `u` and a combining mark.
#[test]
fn a_name_is_found_in_either_unicode_form() {
    let (composed, decomposed) = ("\u{fc}", "u\u{308}");
    for (written, stored) in [(composed, decomposed), (decomposed, composed)] {
        let path = format!("files/{stored} 1.png");
        for (kind, link) in [
            (ImportSourceKind::Obsidian, format!("![[{written} 1.png]]")),
            (
                ImportSourceKind::Obsidian,
                format!("![x](../files/{written} 1.png)"),
            ),
            (
                ImportSourceKind::Gfm,
                format!("![x](../files/{written} 1.png)"),
            ),
        ] {
            let (body, report) = import_note(kind, &link, &[&path]);
            assert_eq!(report.attachments_missing, 0, "{link}");
            assert!(body.ends_with(&format!("({{{path}}})")), "{body}");
        }

        let note = format!("[[{written}ber]]");
        let files = MemoryFiles::new(&[
            ("Note.md", note.as_bytes()),
            (&format!("{stored}ber.md"), b"x"),
        ]);
        let store = MemoryStore::new();
        let report = run(&store, ImportSourceKind::Obsidian, Box::new(files), "");
        assert_eq!(report.links_resolved, 1, "{note}");
    }
}

#[test]
fn a_note_with_a_similar_title_takes_no_link() {
    let files = MemoryFiles::new(&[
        ("Note.md", b"[[foo.pdf]] [x](foo.pdf) [y](Foo#Bar)"),
        ("foopdf.md", b"x"),
        ("Foo.md", b"x"),
        ("FooBar.md", b"x"),
        ("foo.pdf", b"foo.pdf"),
    ]);
    let store = MemoryStore::new();
    run(&store, ImportSourceKind::Obsidian, Box::new(files), "");
    let (foo, _) = store.note("Foo");
    assert_eq!(
        body_with_files(&store, "Note"),
        format!("[foo.pdf]({{foo.pdf}}) [x]({{foo.pdf}}) [y](mindstream://note/{foo})")
    );
}

#[test]
fn a_backtick_in_a_title_or_a_name_opens_no_code() {
    let (body, _) = import_note(
        ImportSourceKind::Gfm,
        "![a](a.png \"a `\") `![b](b.png)`",
        &["Notes/a.png", "Notes/b.png"],
    );
    assert_eq!(body, "![a]({Notes/a.png} \"a `\") `![b](b.png)`");

    let (body, _) = import_note(ImportSourceKind::Obsidian, "![[a`b.png]] `c`", &["a`b.png"]);
    assert_eq!(body, "![a\\`b.png]({a`b.png}) `c`");
}

#[test]
fn links_between_notes_reach_names_with_spaces_and_brackets() {
    let body = "[a](My plan (2).md) [b](<My plan (2).md> \"Title\") [c](My%20plan%20(2).md#top) \
                [d](C%23 100%.md) [[My plan (2)]] [[My plan (2)\\|table]]";
    let files = MemoryFiles::new(&[
        ("Note.md", body.as_bytes()),
        ("My plan (2).md", b"x"),
        ("C# 100%.md", b"x"),
    ]);
    let store = MemoryStore::new();
    let report = run(&store, ImportSourceKind::Obsidian, Box::new(files), "");
    assert_eq!(report.links_resolved, 6);
    let (_, body) = imported_notes(&store).pop().unwrap();
    let plan = "mindstream://note/My plan (2)";
    assert_eq!(
        body,
        format!(
            "[a]({plan}) [b]({plan}) [c]({plan}) [d](mindstream://note/C# 100%) \
             [My plan (2)]({plan}) [table]({plan})"
        )
    );
}

#[test]
fn search_indexes_each_note_as_it_was_written() {
    let files = MemoryFiles::new(&[
        (
            "Tagged.md",
            b"---\ntags:\n  - beta\n  - alpha\n---\nAbout gardening, #gamma and [[Nowhere]].",
        ),
        ("Pictured.md", b"Look at ![[photo.png]] here."),
        ("pics/photo.png", &[137, 80, 78, 71]),
        (".obsidian/app.json", b"{}"),
    ]);
    let mut conn = migrated_memory_db();
    let mut source = build_source(ImportSourceKind::Obsidian, Box::new(files), "");
    let report = run_import_in_one_transaction(
        &mut conn,
        source.as_mut(),
        &ImportOptions {
            unresolved_links: UnresolvedLinks::CreatePlaceholder,
            ..options(ImportSourceKind::Obsidian)
        },
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!((report.notes_created, report.placeholders_created), (2, 1));

    // The body after its attachment was stored, and every tag.
    let indexed: Vec<(String, bool, String)> = conn
        .prepare(
            "SELECT n.title, s.title = n.title AND s.body = n.body, s.tags
             FROM notes n JOIN note_search s ON s.rowid = n.rowid ORDER BY n.title",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        indexed,
        [
            ("Nowhere".into(), true, String::new()),
            ("Pictured".into(), true, String::new()),
            ("Tagged".into(), true, "alpha beta gamma".into()),
        ]
    );
    // A note with tags has their state, so its first push adds nothing to it.
    let states: Vec<Option<Vec<u8>>> = conn
        .prepare("SELECT tags_state FROM notes ORDER BY title")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let tags = ["alpha", "beta", "gamma"].map(String::from);
    assert_eq!(states, [None, None, Some(crate::tags_crdt::init(&tags))]);
    let pictured: String = conn
        .query_row(
            "SELECT body FROM note_search WHERE note_search MATCH 'asset'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(pictured.contains("asset:mindstream/"), "{pictured}");
    conn.execute(
        "INSERT INTO note_search(note_search) VALUES ('integrity-check')",
        [],
    )
    .unwrap();

    // A note written after the import is indexed as usual.
    conn.execute(
        "INSERT INTO notes(id, title, body, position, created, modified)
         VALUES ('later', 'Later', 'written after the import', 0, 1, 1)",
        [],
    )
    .unwrap();
    crate::search::settle(&conn).unwrap();
    let later: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM note_search WHERE note_search MATCH 'after the import'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(later, 1);
}

/// Counts its reads, reads in groups when `group` is set, as the browser
/// does, and lists `vanished` though it can't be read.
struct CountedFiles {
    files: MemoryFiles,
    reads: Rc<RefCell<usize>>,
    group: bool,
    vanished: &'static str,
}

impl ImportFiles for CountedFiles {
    fn walk(&self, skip: &dyn Fn(&str) -> bool) -> Vec<ImportEntry> {
        let mut entries = self.files.walk(skip);
        entries.insert(
            entries.len() / 2,
            ImportEntry {
                path: self.vanished.into(),
                is_dir: false,
            },
        );
        entries
    }
    fn root_files(&self) -> io::Result<Vec<String>> {
        let mut names = self.files.root_files()?;
        names.insert(names.len() / 2, self.vanished.into());
        Ok(names)
    }
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        *self.reads.borrow_mut() += 1;
        self.files.read(path)
    }
    fn read_range(&self, path: &str, start: u64, length: usize) -> io::Result<Vec<u8>> {
        *self.reads.borrow_mut() += 1;
        self.files.read_range(path, start, length)
    }
    fn read_ahead(
        &self,
        paths: &[&str],
        limit: Option<usize>,
        budget: usize,
    ) -> Vec<io::Result<Vec<u8>>> {
        *self.reads.borrow_mut() += 1;
        let mut total = 0;
        let mut out = Vec::new();
        for path in paths {
            let bytes = match limit {
                Some(limit) => self.files.read_range(path, 0, limit),
                None => self.files.read(path),
            };
            total += bytes.as_ref().map_or(0, Vec::len);
            if !out.is_empty() && (!self.group || total > budget) {
                break;
            }
            out.push(bytes);
        }
        out
    }
    fn stream(&self, path: &str) -> io::Result<Box<dyn Read>> {
        self.files.stream(path)
    }
    fn is_file(&self, path: &str) -> bool {
        self.files.is_file(path)
    }
    fn is_dir(&self, path: &str) -> bool {
        self.files.is_dir(path)
    }
    fn modified(&self, path: &str) -> Option<String> {
        self.files.modified(path)
    }
}

/// Every note as its title and body, with each note link spelled as the
/// title it reaches, so two imports compare despite their random ids.
fn imported_notes(store: &MemoryStore) -> Vec<(String, String)> {
    let conn = store.0.borrow();
    let titles: Vec<(String, String)> = conn
        .prepare("SELECT id, title FROM notes")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut notes: Vec<(String, String)> = conn
        .prepare("SELECT title, body FROM notes")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(|row| {
            let (title, mut body): (String, String) = row.unwrap();
            for (id, target) in &titles {
                body = body.replace(id, target);
            }
            (title, body)
        })
        .collect();
    notes.sort();
    notes
}

#[test]
fn reading_files_in_groups_imports_the_same_notes() {
    // More than two groups of notes, and a file that can't be read in the
    // middle.
    let mut owned: Vec<(String, Vec<u8>)> = (0..150)
        .map(|i| {
            let body = format!(
                "---\ntitle: Note {i}\naliases: [Alias {i}]\n---\nNext is [[Alias {}]].",
                i + 1
            );
            (format!("{:02}/N{i}.md", i % 7), body.into_bytes())
        })
        .collect();
    owned.push((".obsidian/app.json".into(), b"{}".to_vec()));
    let files: Vec<(&str, &[u8])> = owned
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    let memory = MemoryFiles::new(&files);
    let import = |group: bool| {
        let reads = Rc::new(RefCell::new(0));
        let files = CountedFiles {
            files: memory.clone(),
            reads: Rc::clone(&reads),
            group,
            vanished: "03/N101b.md",
        };
        let store = MemoryStore::new();
        let report = run(&store, ImportSourceKind::Obsidian, Box::new(files), "");
        let reads = *reads.borrow();
        (report, imported_notes(&store), reads)
    };

    let (expected, expected_notes, one_by_one) = import(false);
    let (report, notes, grouped) = import(true);

    assert_eq!(report, expected);
    assert_eq!((report.notes_created, report.errors), (150, 1));
    assert_eq!(notes, expected_notes);
    assert!(
        grouped * 10 < one_by_one,
        "{grouped} grouped reads against {one_by_one} one by one"
    );
}

#[test]
fn joplin_exports_are_read_in_groups() {
    let id = |i: usize| format!("{i:032x}");
    let items: Vec<(String, Vec<u8>)> = (0..150)
        .map(|i| {
            let body = format!("Next is [it](:/{}).", id(i + 1));
            let fields = [("id", id(i)), ("type_", "1".to_string())];
            let fields = fields.each_ref().map(|(key, value)| (*key, value.as_str()));
            (
                format!("{}.md", id(i)),
                joplin_item(&format!("Note {i}"), &body, &fields),
            )
        })
        .collect();
    let raw: Vec<(&str, &[u8])> = items
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    let entries: Vec<(&str, Vec<u8>)> = items
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.clone()))
        .collect();
    // Backwards, so the archive's order is not the order notes are read in.
    let archive = jex_with(&entries.into_iter().rev().collect::<Vec<_>>());

    for (kind, files, name) in [
        (ImportSourceKind::JoplinRaw, MemoryFiles::new(&raw), ""),
        (
            ImportSourceKind::JoplinJex,
            MemoryFiles::new(&[("x.jex", &archive)]),
            "x.jex",
        ),
    ] {
        let reads = Rc::new(RefCell::new(0));
        let counted = CountedFiles {
            files,
            reads: Rc::clone(&reads),
            group: true,
            vanished: "00000000000000000000000000000050a.md",
        };
        let store = MemoryStore::new();
        let files = open_files(kind, Box::new(counted), name).unwrap();
        let report = run(&store, kind, files, name);

        assert_eq!((report.notes_created, report.errors), (150, 0));
        assert_eq!(report.links_resolved, 149);
        let notes = imported_notes(&store);
        assert_eq!(notes[1].0, "Note 1");
        assert!(notes[1].1.contains("Note 2"), "{}", notes[1].1);
        // Two passes over 150 notes.
        let reads = *reads.borrow();
        assert!(reads < 30, "{reads} reads for {kind:?}");
    }
}

#[test]
fn a_jex_archive_is_read_in_place() {
    let archive = jex_with(&[
        (
            &format!("{NOTE_A}.md"),
            joplin_item(
                "First note",
                &format!("Points at [Second note](:/{NOTE_B})."),
                &[("id", NOTE_A), ("type_", "1")],
            ),
        ),
        (
            &format!("{NOTE_B}.md"),
            joplin_item(
                "Second note",
                &format!("Back to [First note](:/{NOTE_A})."),
                &[("id", NOTE_B), ("type_", "1")],
            ),
        ),
    ]);
    let source = MemoryFiles::new(&[("export.jex", &archive)]);
    let files = TarFiles::new(Box::new(source), "export.jex".into()).unwrap();
    assert!(sources::joplin_raw::looks_like_raw_export(&files));

    let store = MemoryStore::new();
    let report = run(&store, ImportSourceKind::JoplinJex, Box::new(files), "");

    assert_eq!(report.notes_created, 2);
    assert_eq!(report.links_resolved, 2);
    let (second, _) = store.note("Second note");
    assert!(store.note("First note").1.contains(&second));
}

#[test]
fn a_jex_entry_cannot_climb_out_of_the_archive() {
    // set_path refuses `..`, so write the name into the header, as a hostile
    // archive would.
    let mut builder = tar::Builder::new(Vec::new());
    let payload = b"pwned";
    let mut header = tar::Header::new_gnu();
    let name = b"../escaped.md";
    header.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name);
    header.set_size(payload.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder.append(&header, &payload[..]).unwrap();
    let archive = builder.into_inner().unwrap();

    let source = MemoryFiles::new(&[("evil.jex", &archive)]);
    let files = TarFiles::new(Box::new(source), "evil.jex".into()).unwrap();

    assert!(files.walk(&|_| false).is_empty());
    assert!(!files.is_file("../escaped.md"));
}

#[test]
fn a_tar_entry_reads_only_its_own_bytes() {
    let archive = jex_with(&[("a.md", b"first".to_vec()), ("b.md", b"second".to_vec())]);
    let source = MemoryFiles::new(&[("x.jex", &archive)]);
    let files = TarFiles::new(Box::new(source), "x.jex".into()).unwrap();

    assert_eq!(files.read("b.md").unwrap(), b"second");
    assert_eq!(files.read_range("b.md", 2, 100).unwrap(), b"cond");
    assert_eq!(files.read_range("a.md", 9, 100).unwrap(), b"");
    assert_eq!(
        files.read("missing.md").unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(files.root_files().unwrap(), ["a.md", "b.md"]);
    let group = |paths: &[&str], budget| -> Vec<Option<Vec<u8>>> {
        let read = files.read_ahead(paths, None, budget);
        read.into_iter().map(Result::ok).collect()
    };
    let (first, second) = (Some(b"first".to_vec()), Some(b"second".to_vec()));
    assert_eq!(
        group(&["b.md", "a.md", "gone.md"], 4096),
        [second.clone(), first.clone()]
    );
    assert_eq!(group(&["a.md", "b.md"], 100), std::slice::from_ref(&first));
    assert_eq!(group(&["a.md", "a.md", "a.md"], 12), [first.clone(), first]);
    assert_eq!(group(&["gone.md", "a.md"], 4096), [None]);
    let mut text = String::new();
    files
        .stream("a.md")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "first");
    assert!(files.modified("a.md").is_none());
}

#[test]
fn an_evernote_export_is_read_by_byte_range() {
    let note = |title: &str, text: &str| {
        format!(
            "<note><title>{title}</title><content><![CDATA[<en-note>{text}</en-note>]]></content>\
             <created>20240102T101500Z</created></note>"
        )
    };
    let enex = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><en-export>{}{}</en-export>",
        note("Köln", "Am Dom"),
        note("Bonn", "Am Rhein")
    );
    let files = MemoryFiles::new(&[("export.enex", enex.as_bytes())]);

    let store = MemoryStore::new();
    let report = run(
        &store,
        ImportSourceKind::Evernote,
        Box::new(files),
        "export.enex",
    );

    assert_eq!(report.notes_created, 2);
    assert!(store.note("Köln").1.contains("Am Dom"));
    assert!(store.note("Bonn").1.contains("Am Rhein"));
}

#[test]
fn single_files_are_recognised_by_their_extension() {
    use detect::detect_file_kind;
    assert_eq!(
        detect_file_kind("Export.JEX"),
        Some(ImportSourceKind::JoplinJex)
    );
    assert_eq!(
        detect_file_kind("notes.enex"),
        Some(ImportSourceKind::Evernote)
    );
    assert_eq!(detect_file_kind("notes.zip"), None);
    assert_eq!(detect_file_kind("notes"), None);
}

#[test]
fn the_walk_sorts_each_directory_and_prunes_what_it_skips() {
    let paths = [
        "a-b/c.md",
        "a/b.md",
        "a.md",
        ".hidden/secret.md",
        "a/.DS_Store",
    ];
    let walked = walk_paths(paths.into_iter(), &|name| name.starts_with('.'));
    let order: Vec<(&str, bool)> = walked
        .iter()
        .map(|entry| (entry.path.as_str(), entry.is_dir))
        .collect();
    assert_eq!(
        order,
        [
            ("a", true),
            ("a/b.md", false),
            ("a-b", true),
            ("a-b/c.md", false),
            ("a.md", false),
        ]
    );
}

/// Items held in memory, so a test can choose which ones fail.
struct ScriptedSource {
    count: usize,
    folders: usize,
    failing_loads: Vec<usize>,
    failing_attachments: Vec<usize>,
    body: &'static str,
    attachments: bool,
    attachment_size: usize,
    /// Give each attachment its own bytes, so none is deduplicated.
    distinct_attachments: bool,
}

impl ScriptedSource {
    fn new(count: usize) -> Self {
        Self {
            count,
            folders: 0,
            failing_loads: Vec::new(),
            failing_attachments: Vec::new(),
            body: "body",
            attachments: false,
            attachment_size: 4,
            distinct_attachments: false,
        }
    }
}

impl source::ImportSource for ScriptedSource {
    fn index(&mut self) -> AppResult<model::SourceIndex> {
        let items = (0..self.count)
            .map(|i| model::ItemIndex {
                note_id: format!("{i:032x}"),
                title: format!("Note {i}"),
                folder_id: None,
                locator: i.to_string(),
                aliases: Vec::new(),
            })
            .collect();
        let folders = (0..self.folders)
            .map(|i| model::FolderIndex {
                id: format!("f{i:031x}"),
                parent_id: None,
                name: format!("Folder {i}"),
            })
            .collect();
        Ok(model::SourceIndex { folders, items })
    }

    fn load(&mut self, item: &model::ItemIndex) -> AppResult<source::LoadedItem> {
        let index: usize = item.locator.parse().unwrap();
        if self.failing_loads.contains(&index) {
            return Err(AppError::InvalidArg(format!("item {index} is unreadable")));
        }
        let attachments = if self.attachments {
            vec![model::AttachmentRef {
                locator: format!("{index}.png"),
                placeholder: format!("{index}.png"),
                mime_type: "image/png".into(),
            }]
        } else {
            Vec::new()
        };
        Ok(source::LoadedItem {
            note: model::StagedNote {
                note_id: item.note_id.clone(),
                title: item.title.clone(),
                folder_id: None,
                body: self.body.to_string(),
                tags: Vec::new(),
                created: None,
                modified: None,
                note_kind: crate::notes::NoteKind::Markdown,
            },
            attachments,
        })
    }

    fn attachment_bytes(&mut self, reference: &model::AttachmentRef) -> AppResult<Option<Vec<u8>>> {
        let index: usize = reference.locator.trim_end_matches(".png").parse().unwrap();
        if self.failing_attachments.contains(&index) {
            return Err(AppError::InvalidArg(format!("attachment {index} is gone")));
        }
        let mut bytes = vec![0; self.attachment_size];
        bytes[..4].copy_from_slice(&[137, 80, 78, 71]);
        if self.distinct_attachments {
            bytes[4..12].copy_from_slice(&(index as u64).to_le_bytes());
        }
        Ok(Some(bytes))
    }

    fn rewrite_options(&self) -> links::RewriteOptions {
        links::RewriteOptions {
            wikilinks: true,
            ..Default::default()
        }
    }
}

#[test]
fn progress_reports_committed_notes_apart_from_items_processed() {
    // Items 3 and 700 fail to load. Batches flush every 500 notes, so the
    // first ping lands after item 500 and the second after item 1001.
    let mut source = ScriptedSource::new(1200);
    source.folders = 2;
    source.failing_loads = vec![3, 700];
    let store = MemoryStore::new();
    let mut progress = Vec::new();

    let report = run_import(
        &store,
        &mut source,
        &options(ImportSourceKind::Obsidian),
        &AtomicBool::new(false),
        |p| progress.push(p),
    )
    .unwrap();

    assert_eq!(report.notes_created, 1198);
    assert_eq!(report.errors, 2);
    // `done` counts failed items. The snapshot counts only what committed.
    let pings: Vec<(usize, usize, usize)> = progress
        .iter()
        .filter(|p| p.phase == "importing")
        .map(|p| (p.done, p.committed.notes_created, p.committed.errors))
        .collect();
    assert_eq!(pings, [(501, 500, 1), (1002, 1000, 2)]);
    let folders = progress.iter().find(|p| p.phase == "folders").unwrap();
    assert_eq!(folders.committed.folders_created, 2);
    assert_eq!(folders.committed.notes_created, 0);
    let last = progress.last().unwrap();
    assert_eq!(last.phase, "done");
    assert_eq!(last.committed, report);
}

#[test]
fn a_batch_is_written_once_its_attachments_reach_the_byte_limit() {
    // Eight 8 MiB attachments fill a batch long before 500 notes do.
    let mut source = ScriptedSource::new(20);
    source.attachments = true;
    source.attachment_size = 8 * 1024 * 1024;
    let store = MemoryStore::new();
    let mut progress = Vec::new();

    let report = run_import(
        &store,
        &mut source,
        &options(ImportSourceKind::Obsidian),
        &AtomicBool::new(false),
        |p| progress.push(p),
    )
    .unwrap();

    assert_eq!(report.notes_created, 20);
    let pings: Vec<(usize, usize)> = progress
        .iter()
        .filter(|p| p.phase == "importing")
        .map(|p| (p.done, p.committed.notes_created))
        .collect();
    assert_eq!(pings, [(8, 8), (16, 16)]);
}

fn counts(conn: &Connection) -> (i64, i64, i64) {
    conn.query_row(
        "SELECT (SELECT COUNT(*) FROM notes),
                (SELECT COUNT(*) FROM collections),
                (SELECT COUNT(*) FROM assets)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .unwrap()
}

fn migrated_memory_db() -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    migrations::run(&mut conn).unwrap();
    conn
}

#[test]
fn a_one_transaction_import_lands_whole() {
    let mut conn = migrated_memory_db();
    let before = counts(&conn);
    let mut source = ScriptedSource::new(1200);
    source.folders = 2;
    source.attachments = true;
    let mut pings = Vec::new();

    let report = run_import_in_one_transaction(
        &mut conn,
        &mut source,
        &options(ImportSourceKind::Obsidian),
        &AtomicBool::new(false),
        |p| pings.push(p.committed),
    )
    .unwrap();

    assert_eq!(report.notes_created, 1200);
    assert!(conn.is_autocommit(), "the transaction is closed");
    let after = counts(&conn);
    // The notes, the source's two folders plus the folder the import makes,
    // and one attachment that all 1,200 notes share.
    assert_eq!(after, (before.0 + 1200, before.1 + 3, before.2 + 1));
    assert!(
        pings.iter().all(|c| *c == ImportReport::default()),
        "nothing counts as committed before the end"
    );
}

#[test]
fn a_cancelled_one_transaction_import_leaves_nothing() {
    let mut conn = migrated_memory_db();
    let before = counts(&conn);
    let mut source = ScriptedSource::new(1200);
    source.folders = 2;
    source.attachments = true;
    let cancelled = AtomicBool::new(false);

    let report = run_import_in_one_transaction(
        &mut conn,
        &mut source,
        &options(ImportSourceKind::Obsidian),
        &cancelled,
        |p| {
            // Stop once two batches are written.
            if p.phase == "importing" && p.done > 600 {
                cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        },
    )
    .unwrap();

    assert!(report.cancelled);
    assert_eq!(
        report,
        ImportReport {
            cancelled: true,
            ..ImportReport::default()
        }
    );
    assert!(conn.is_autocommit());
    assert_eq!(
        counts(&conn),
        before,
        "not even the import's own folder stays"
    );
}

#[test]
fn a_stop_during_the_last_batch_still_rolls_back() {
    let mut conn = migrated_memory_db();
    let before = counts(&conn);
    let mut source = ScriptedSource::new(300);
    let cancelled = AtomicBool::new(false);

    let report = run_import_in_one_transaction(
        &mut conn,
        &mut source,
        &options(ImportSourceKind::Obsidian),
        &cancelled,
        |p| {
            // The run has left its loop: no item checks the flag again.
            if p.phase == "done" {
                cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        },
    )
    .unwrap();

    assert!(report.cancelled);
    assert_eq!(counts(&conn), before);
}

#[test]
fn a_failed_write_rolls_back_the_whole_import() {
    let mut conn = migrated_memory_db();
    // A note already holds the id the source gives item 700, so the second
    // batch fails after the first was written.
    conn.execute(
        "INSERT INTO notes(id, title, body, position, created, modified)
         VALUES (?1, 'Existing', '', 0, 1, 1)",
        [format!("{:032x}", 700)],
    )
    .unwrap();
    let before = counts(&conn);
    let mut source = ScriptedSource::new(1200);
    source.folders = 2;

    let result = run_import_in_one_transaction(
        &mut conn,
        &mut source,
        &options(ImportSourceKind::Obsidian),
        &AtomicBool::new(false),
        |_| {},
    );

    assert!(result.is_err());
    assert!(conn.is_autocommit());
    assert_eq!(counts(&conn), before);
    let trigger: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE name = 'note_search_settle'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(trigger, 1, "the search trigger is back");
}

#[test]
fn a_full_database_is_reported_as_full() {
    let mut conn = migrated_memory_db();
    let pages: i64 = conn
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .unwrap();
    conn.pragma_update(None, "max_page_count", pages + 20)
        .unwrap();

    // Writing an attachment that does not fit makes SQLite roll the whole
    // transaction back itself, which brings the search trigger back before
    // the writer does.
    let mut source = ScriptedSource::new(2);
    source.attachments = true;
    source.attachment_size = 1024 * 1024;
    let error = run_import_in_one_transaction(
        &mut conn,
        &mut source,
        &options(ImportSourceKind::Obsidian),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap_err();

    assert!(error.to_string().contains("full"), "{error}");
}

/// SQLite's heap: what it holds now, and its peak since the last call.
fn sqlite_memory(reset_peak: bool) -> (i64, i64) {
    let (mut current, mut peak) = (0i64, 0i64);
    // SAFETY: both pointers are valid for the call, and the status counters
    // are safe to read from any thread.
    unsafe {
        rusqlite::ffi::sqlite3_status64(
            rusqlite::ffi::SQLITE_STATUS_MEMORY_USED,
            &mut current,
            &mut peak,
            reset_peak as i32,
        );
    }
    (current, peak)
}

#[test]
fn a_one_transaction_import_spills_to_disk_instead_of_memory() {
    // Set up as the browser worker's database is: a file with a rollback
    // journal and a 16 MiB page cache.
    let path = std::env::temp_dir().join(format!("import-{}.sqlite3", uuid::Uuid::new_v4()));
    let mut conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "journal_mode", "DELETE").unwrap();
    conn.pragma_update(None, "cache_size", -16384).unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    migrations::run(&mut conn).unwrap();

    // 40 notes with a 4 MiB attachment each: 160 MiB, in batches of 16.
    let mut source = ScriptedSource::new(40);
    source.attachments = true;
    source.distinct_attachments = true;
    source.attachment_size = 4 * 1024 * 1024;
    sqlite_memory(true);
    let report = run_import_in_one_transaction(
        &mut conn,
        &mut source,
        &options(ImportSourceKind::Obsidian),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let (_, peak) = sqlite_memory(false);
    drop(conn);
    for suffix in ["", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }

    assert_eq!(report.attachments_imported, 40);
    // Other tests share SQLite's counters, so this leaves them room. Held in
    // memory, the transaction alone would take 160 MiB.
    assert!(
        peak < 64 * 1024 * 1024,
        "SQLite peaked at {} MiB",
        peak / 1024 / 1024
    );
}

#[test]
fn a_cancelled_run_reports_the_last_committed_count() {
    let mut source = ScriptedSource::new(1200);
    source.folders = 2;
    let store = MemoryStore::new();
    let cancelled = AtomicBool::new(false);
    let mut last_committed: Option<ImportReport> = None;

    let report = run_import(
        &store,
        &mut source,
        &options(ImportSourceKind::Obsidian),
        &cancelled,
        |p| {
            if p.phase == "importing" {
                // Stop as soon as the first batch lands, the way a user would.
                cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            last_committed = Some(p.committed);
        },
    )
    .unwrap();

    assert!(report.cancelled);
    assert_eq!(report.notes_created, 500);
    let last = last_committed.unwrap();
    assert_eq!(last.notes_created, 500);
    assert_eq!(last.folders_created, 2);
    assert_eq!(last.errors, 0);
}

#[test]
fn a_failed_item_adds_no_link_or_attachment_counts() {
    // Item 0 reads its attachment after parsing its link, then fails. Its
    // unresolved link must not reach the report, since its note never lands.
    let mut source = ScriptedSource::new(2);
    source.body = "[[Missing]]";
    source.attachments = true;
    source.failing_attachments = vec![0];
    let store = MemoryStore::new();

    let report = run_import(
        &store,
        &mut source,
        &options(ImportSourceKind::Obsidian),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();

    assert_eq!(report.notes_created, 1);
    assert_eq!(report.errors, 1);
    assert_eq!(report.links_unresolved, 1);
    assert_eq!(report.attachments_imported, 1);
}
