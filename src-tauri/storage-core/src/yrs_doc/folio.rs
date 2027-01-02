//! Markdown notes of payload schema 3 keep their content as a Folio block
//! tree, not as y-prosemirror's `prosemirror` fragment. Folio's crates read
//! and write that tree, with the inline syntax its web editor uses, so a body
//! rendered here is the one the editor saves.

use std::sync::Arc;

use folio_editor::Syntax;
use folio_model::{Doc, Schema};

/// Mindstream writes a mention as a link, `[@name](mindstream://user/name)`,
/// so a typed `@name` is text. The editor reads notes the same way.
fn syntax() -> Syntax {
    folio_editor::note_syntax(false)
}

fn empty() -> Doc {
    Doc::new(Arc::new(Schema::core()))
}

fn load(state: &[u8]) -> Option<Doc> {
    let mut doc = empty();
    doc.apply_update(state).ok()?;
    Some(doc)
}

/// Which editors' documents a state holds, by the names of its roots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layouts {
    /// Folio's block tree: a map named `blocks`, their order in `root`.
    folio: bool,
    /// The classic editor's `prosemirror` fragment.
    classic: bool,
}

/// What a note's state holds, as a save tells it apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Folio's block tree and nothing of the classic editor.
    Folio,
    /// Folio's block tree and the classic editor's document both.
    Mixed,
    /// No Folio tree, or bytes that are no state.
    Other,
}

/// The kind of `state`. Every save asks, so a long classic note must stay
/// cheap: an item names its root as the bytes 1, the name's length and the
/// name (lib0 writes no longer varuints), and a state without such bytes for
/// `blocks` or `root` has no Folio tree. Only a state that has them is built.
pub fn kind(state: &[u8]) -> Kind {
    let named = |name: &[u8]| memchr::memmem::find(state, name).is_some();
    if !named(b"\x01\x06blocks") && !named(b"\x01\x04root") {
        return Kind::Other;
    }
    match layouts(state) {
        Some(Layouts {
            folio: true,
            classic: true,
        }) => Kind::Mixed,
        Some(Layouts { folio: true, .. }) => Kind::Folio,
        _ => Kind::Other,
    }
}

/// The layouts of the document `state` builds, `None` when it does not.
fn layouts(state: &[u8]) -> Option<Layouts> {
    use yrs::updates::decoder::Decode;
    use yrs::{ReadTxn, Transact};
    let doc = yrs::Doc::new();
    doc.transact_mut()
        .apply_update(yrs::Update::decode_v1(state).ok()?)
        .ok()?;
    let txn = doc.transact();
    let names: Vec<String> = txn.root_refs().map(|(name, _)| name.to_string()).collect();
    Some(Layouts {
        folio: names.iter().any(|n| n == "blocks" || n == "root"),
        classic: names.iter().any(|n| n == "prosemirror"),
    })
}

/// Whether `state` holds Folio's block tree rather than another editor's
/// document. No other note layout has a root named `blocks` or `root`.
pub fn is_layout(state: &[u8]) -> bool {
    kind(state) != Kind::Other
}

/// The first state of a Folio note with `markdown`, the same bytes on every
/// device with this Folio version, as the web editor's `seedUpdate`.
pub fn seed(markdown: &str) -> Vec<u8> {
    folio_editor::seed_update(markdown, &syntax())
}

/// The Markdown of a Folio state, as the editor saves it. `None` for bytes
/// that are not a state.
pub fn body(state: &[u8]) -> Option<String> {
    let doc = load(state)?;
    Some(syntax().export(&doc.tree().to_blocks()))
}

/// `state` with `markdown` as its content. Blocks that stay the same stay the
/// blocks they are, so that an edit made elsewhere in them still merges.
/// `None` for bytes that are not a state.
pub fn edit(state: &[u8], markdown: &str) -> Option<Vec<u8>> {
    let mut editor = folio_editor::Editor::with_syntax(load(state)?, syntax());
    editor.sync_markdown(markdown).ok()?;
    editor.into_doc().encode_update(None).ok()
}

/// Whether `state` holds at least one block.
pub fn has_content(state: &[u8]) -> bool {
    load(state).is_some_and(|doc| !doc.tree().to_blocks().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seeded_note_renders_its_markdown() {
        let markdown = "# Title\n\nSome **bold** text and ![a](asset:mindstream/abc).\n";
        let state = seed(markdown);
        assert!(has_content(&state));
        assert_eq!(body(&state).as_deref(), Some(markdown));
    }

    #[test]
    fn a_body_seeds_alike_on_every_device() {
        assert_eq!(seed("Text\n"), seed("Text\n"));
        let merged = crate::yrs_doc::merge_remote(&seed("Text\n"), &seed("Text\n"));
        assert_eq!(body(&merged).as_deref(), Some("Text\n"));
    }

    #[test]
    fn a_typed_name_after_an_at_sign_stays_text() {
        let markdown = "Ask @ada or [@bob](mindstream://user/bob)\n";
        assert_eq!(body(&seed(markdown)).as_deref(), Some(markdown));
    }

    #[test]
    fn two_states_merge_into_one_body() {
        let a = seed("one\n");
        let b = seed("two\n");
        let merged = crate::yrs_doc::merge_remote(&a, &b);
        let rendered = body(&merged).unwrap();
        assert!(rendered.contains("one") && rendered.contains("two"));
    }

    #[test]
    fn an_edit_merges_with_one_made_elsewhere() {
        let base = seed("one\n\ntwo\n\nthree\n");
        let here = edit(&base, "one\n\ntwo\n\nthree, changed\n").unwrap();
        assert_eq!(
            body(&here).as_deref(),
            Some("one\n\ntwo\n\nthree, changed\n")
        );
        let there = edit(&base, "one, changed\n\ntwo\n\nthree\n").unwrap();
        let merged = crate::yrs_doc::merge_remote(&here, &there);
        assert_eq!(
            body(&merged).as_deref(),
            Some("one, changed\n\ntwo\n\nthree, changed\n")
        );
        assert_eq!(edit(&[1, 2, 3], "text"), None);
    }

    #[test]
    fn a_folio_state_is_told_from_an_editor_fragment() {
        assert!(is_layout(&seed("text\n")));
        assert!(!is_layout(&crate::yrs_doc::editor_state_for_tests("text")));
        assert!(!is_layout(&crate::yrs_doc::seed("note", "text")));
        assert!(!is_layout(&[]));
        let mixed = crate::yrs_doc::merge_remote(
            &crate::yrs_doc::editor_state_for_tests("text"),
            &seed("text\n"),
        );
        assert_eq!(kind(&mixed), Kind::Mixed);
        assert_eq!(kind(&seed("text\n")), Kind::Folio);
        assert_eq!(
            kind(&crate::yrs_doc::editor_state_for_tests("text")),
            Kind::Other
        );
    }

    fn built_kind(state: &[u8]) -> Kind {
        match layouts(state) {
            Some(Layouts {
                folio: true,
                classic: true,
            }) => Kind::Mixed,
            Some(Layouts { folio: true, .. }) => Kind::Folio,
            _ => Kind::Other,
        }
    }

    #[test]
    fn a_kind_read_from_the_bytes_is_the_built_documents() {
        use yrs::types::text::Text;
        use yrs::types::xml::{XmlFragment, XmlTextPrelim};
        use yrs::updates::decoder::Decode;
        use yrs::{Array, Doc, Map, ReadTxn, StateVector, Transact, XmlElementPrelim};
        let mut seed = 7u64;
        let mut next = move |n: u32| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) % u64::from(n)) as u32
        };
        for round in 0..200 {
            let docs = [Doc::with_client_id(1), Doc::with_client_id(2)];
            let roots = next(8);
            for step in 0..next(40) {
                let doc = &docs[(step % 2) as usize];
                let (blocks, order) = (
                    doc.get_or_insert_map("blocks"),
                    doc.get_or_insert_array("root"),
                );
                let fragment = doc.get_or_insert_xml_fragment("prosemirror");
                let other = doc.get_or_insert_text("other");
                let mut txn = doc.transact_mut();
                match next(4) {
                    0 if roots & 1 != 0 => {
                        let key = format!("b{}", next(5));
                        if next(3) == 0 {
                            blocks.remove(&mut txn, &key);
                        } else {
                            blocks.insert(&mut txn, key, format!("v{step}"));
                        }
                    }
                    1 if roots & 2 != 0 => {
                        let len = order.len(&txn);
                        if len > 0 && next(3) == 0 {
                            order.remove(&mut txn, next(len));
                        } else {
                            order.insert(&mut txn, next(len + 1), format!("b{step}"));
                        }
                    }
                    2 if roots & 4 != 0 => {
                        let len = fragment.len(&txn);
                        if len > 0 && next(3) == 0 {
                            fragment.remove_range(&mut txn, next(len), 1);
                        } else {
                            let at = next(len + 1);
                            let paragraph =
                                fragment.insert(&mut txn, at, XmlElementPrelim::empty("paragraph"));
                            let text = paragraph.insert(&mut txn, 0, XmlTextPrelim::new("words"));
                            text.insert(&mut txn, next(5), "more");
                        }
                    }
                    _ => {
                        other.push(&mut txn, "x");
                    }
                }
                drop(txn);
                if next(3) == 0 {
                    let [a, b] = &docs;
                    let to_b = a
                        .transact()
                        .encode_state_as_update_v1(&b.transact().state_vector());
                    let to_a = b
                        .transact()
                        .encode_state_as_update_v1(&a.transact().state_vector());
                    b.transact_mut()
                        .apply_update(yrs::Update::decode_v1(&to_b).unwrap())
                        .unwrap();
                    a.transact_mut()
                        .apply_update(yrs::Update::decode_v1(&to_a).unwrap())
                        .unwrap();
                }
            }
            for doc in &docs {
                let state = doc
                    .transact()
                    .encode_state_as_update_v1(&StateVector::default());
                assert_eq!(kind(&state), built_kind(&state), "round {round}");
            }
        }
        // Items a built document leaves out: waiting on an earlier clock,
        // empty, and under a parent that is no type.
        let waiting = [
            1, 1, 1, 1, 0x28, 1, 6, b'b', b'l', b'o', b'c', b'k', b's', 2, b'b', b'1', 1, 119, 1,
            b'v', 0,
        ];
        let empty = [
            1, 1, 1, 0, 4, 1, 6, b'b', b'l', b'o', b'c', b'k', b's', 0, 0,
        ];
        let no_type = [
            1, 2, 1, 0, 4, 1, 6, b'b', b'l', b'o', b'c', b'k', b's', 1, b'a', 4, 0, 1, 0, 1, b'b',
            0,
        ];
        let classic = crate::yrs_doc::editor_state_for_tests("text");
        for state in [&waiting[..], &empty, &no_type, &classic, &[1, 2, 3]] {
            assert_eq!(kind(state), built_kind(state));
        }
        assert_eq!(kind(&waiting), Kind::Other);
    }

    #[test]
    fn readers_of_a_markdown_note_take_a_folio_state() {
        let state = seed("![a](asset:mindstream/abc)\n");
        assert_eq!(
            crate::yrs_doc::markdown_body(&state).as_deref(),
            Some("![a](asset:mindstream/abc)\n")
        );
        assert!(crate::yrs_doc::live_strings(&state).contains("asset:mindstream/abc"));
        assert!(crate::yrs_doc::has_editor_content(&state));
    }

    #[test]
    fn bytes_that_are_no_state_have_no_body() {
        assert_eq!(body(&[1, 2, 3]), None);
        assert!(!has_content(&[]));
    }
}
