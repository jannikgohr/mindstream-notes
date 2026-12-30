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

/// The names of the roots `state` has, `None` when it does not decode.
fn roots(state: &[u8]) -> Option<Vec<String>> {
    use yrs::updates::decoder::Decode;
    use yrs::{ReadTxn, Transact};
    let update = yrs::Update::decode_v1(state).ok()?;
    let doc = yrs::Doc::new();
    doc.transact_mut().apply_update(update).ok()?;
    let txn = doc.transact();
    Some(txn.root_refs().map(|(name, _)| name.to_string()).collect())
}

/// Whether `state` holds Folio's block tree rather than another editor's
/// document. Folio keeps its blocks in a map named `blocks` and their order
/// in an array named `root`. No other note layout has either.
pub fn is_layout(state: &[u8]) -> bool {
    roots(state).is_some_and(|names| names.iter().any(|n| n == "blocks" || n == "root"))
}

/// Whether `state` holds Folio's block tree and the classic editor's
/// document both: what an editor of one saves after taking in the other's.
pub fn is_mixed(state: &[u8]) -> bool {
    roots(state).is_some_and(|names| {
        names.iter().any(|n| n == "blocks" || n == "root")
            && names.iter().any(|n| n == "prosemirror")
    })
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
    fn a_folio_state_is_told_from_an_editor_fragment() {
        assert!(is_layout(&seed("text\n")));
        assert!(!is_layout(&crate::yrs_doc::editor_state_for_tests("text")));
        assert!(!is_layout(&crate::yrs_doc::seed("note", "text")));
        assert!(!is_layout(&[]));
        let mixed = crate::yrs_doc::merge_remote(
            &crate::yrs_doc::editor_state_for_tests("text"),
            &seed("text\n"),
        );
        assert!(is_mixed(&mixed));
        assert!(!is_mixed(&seed("text\n")));
        assert!(!is_mixed(&crate::yrs_doc::editor_state_for_tests("text")));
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
