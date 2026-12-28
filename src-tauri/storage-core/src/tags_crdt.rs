//! CRDT-backed tag set for note metadata.
//!
//! Tags are edited through Rust IPC as whole string lists, not directly in JS.
//! We translate each full-list save into Y.Array insert/delete operations so
//! concurrent edits can merge without one side replacing the other's list.

use std::collections::BTreeSet;

use sha2::{Digest, Sha256};
use yrs::updates::decoder::Decode;
use yrs::{Array, Doc, ReadTxn, StateVector, Transact, Update};

const TAGS_KEY: &str = "tags";

/// The state of a tag list that has none yet. Each tag is the same insertion
/// on every device (client id from the tag, clock 0), so two devices that
/// start the same list share it, and a removal on one holds on the other.
pub fn init(tags: &[String]) -> Vec<u8> {
    let doc = Doc::new();
    {
        let mut txn = doc.transact_mut();
        for tag in canonical_tags(tags) {
            let one = Doc::with_client_id(client_for(&tag));
            let one_ref = one.get_or_insert_array(TAGS_KEY);
            one_ref.push_back(&mut one.transact_mut(), tag);
            if let Ok(update) = Update::decode_v1(&encode_state(&one)) {
                let _ = txn.apply_update(update);
            }
        }
    }
    encode_state(&doc)
}

/// Within the 53 bits a random Yjs client id takes. Two tags, or a tag and a
/// device, that land on one id would lose an insertion: as unlikely as two
/// devices drawing the same random id.
fn client_for(tag: &str) -> u64 {
    let hash = Sha256::digest(format!("mindstream tag\0{tag}").as_bytes());
    let mut first = [0; 8];
    first.copy_from_slice(&hash[..8]);
    u64::from_le_bytes(first) & ((1 << 53) - 1)
}

pub fn apply_full_list(state: &[u8], old_tags: &[String], new_tags: &[String]) -> Vec<u8> {
    let base = if state.is_empty() {
        init(old_tags)
    } else {
        state.to_vec()
    };
    let doc = load(&base);
    let tags_ref = doc.get_or_insert_array(TAGS_KEY);
    let target: BTreeSet<String> = canonical_tags(new_tags).into_iter().collect();
    {
        let mut txn = doc.transact_mut();
        let current_entries = array_entries(&tags_ref, &txn);
        let current: BTreeSet<String> = current_entries.iter().map(|(_, t)| t.clone()).collect();

        let mut remove_indices = Vec::new();
        for (idx, tag) in current_entries {
            if !target.contains(&tag) {
                remove_indices.push(idx);
            }
        }
        for idx in remove_indices.into_iter().rev() {
            tags_ref.remove(&mut txn, idx);
        }

        for tag in target.difference(&current) {
            tags_ref.push_back(&mut txn, tag.clone());
        }
    }
    encode_state(&doc)
}

pub fn merge(local_state: &[u8], remote_state: &[u8]) -> Vec<u8> {
    let doc = load(local_state);
    {
        let mut txn = doc.transact_mut();
        if let Ok(update) = Update::decode_v1(remote_state) {
            let _ = txn.apply_update(update);
        }
    }
    encode_state(&doc)
}

pub fn tags(state: &[u8]) -> Vec<String> {
    let doc = load(state);
    let tags_ref = doc.get_or_insert_array(TAGS_KEY);
    let txn = doc.transact();
    canonical_tags(
        &array_entries(&tags_ref, &txn)
            .into_iter()
            .map(|(_, tag)| tag)
            .collect::<Vec<_>>(),
    )
}

fn load(state: &[u8]) -> Doc {
    let doc = Doc::new();
    if state.is_empty() {
        return doc;
    }
    let mut txn = doc.transact_mut();
    if let Ok(update) = Update::decode_v1(state) {
        let _ = txn.apply_update(update);
    }
    drop(txn);
    doc
}

fn encode_state(doc: &Doc) -> Vec<u8> {
    let txn = doc.transact();
    txn.encode_state_as_update_v1(&StateVector::default())
}

fn canonical_tags(tags: &[String]) -> Vec<String> {
    tags.iter()
        .map(|tag| tag.trim())
        .filter(|tag| !tag.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(str::to_string)
        .collect()
}

fn array_entries<T: ReadTxn>(tags_ref: &yrs::ArrayRef, txn: &T) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for idx in 0..tags_ref.len(txn) {
        if let Ok(tag) = tags_ref.get_as::<_, String>(txn, idx) {
            let tag = tag.trim();
            if !tag.is_empty() {
                out.push((idx, tag.to_string()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(tags: &[&str]) -> Vec<String> {
        tags.iter().map(|tag| tag.to_string()).collect()
    }

    #[test]
    fn full_list_edit_round_trips() {
        let base = init(&s(&["work"]));
        let edited = apply_full_list(&base, &s(&["work"]), &s(&["personal", "urgent"]));
        assert_eq!(tags(&edited), s(&["personal", "urgent"]));
    }

    #[test]
    fn concurrent_adds_survive_merge() {
        let base = init(&s(&["base"]));
        let a = apply_full_list(&base, &s(&["base"]), &s(&["base", "a"]));
        let b = apply_full_list(&base, &s(&["base"]), &s(&["base", "b"]));
        let merged = merge(&a, &b);
        assert_eq!(tags(&merged), s(&["a", "b", "base"]));
    }

    #[test]
    fn concurrent_remove_and_add_converge() {
        let base = init(&s(&["drop", "keep"]));
        let a = apply_full_list(&base, &s(&["drop", "keep"]), &s(&["keep"]));
        let b = apply_full_list(&base, &s(&["drop", "keep"]), &s(&["drop", "keep", "new"]));
        let merged_ab = merge(&a, &b);
        let merged_ba = merge(&b, &a);
        assert_eq!(tags(&merged_ab), tags(&merged_ba));
        assert_eq!(tags(&merged_ab), s(&["keep", "new"]));
    }

    #[test]
    fn two_devices_starting_from_the_same_list_share_its_insertions() {
        let here = init(&s(&["drop", "keep"]));
        let there = apply_full_list(
            &init(&s(&["drop", "keep"])),
            &s(&["drop", "keep"]),
            &s(&["keep"]),
        );
        assert_eq!(tags(&merge(&here, &there)), s(&["keep"]));
        assert_eq!(tags(&merge(&there, &here)), s(&["keep"]));
    }

    /// These bytes must never change. Two devices that give the same note its
    /// first state each make it on their own, and what makes a tag one
    /// insertion on both is the client id in here. With another one, the tag
    /// is there twice and removing it on one device leaves the other's. A
    /// `yrs` update can do that: up to 0.24 it cut the ids to 32 bits.
    #[test]
    fn the_state_made_for_a_tag_list_never_changes() {
        for (list, bytes) in [
            (&[][..], "0000"),
            (
                &["work"],
                "0101ffc8a0afe5e1b10d0008010474616773017704776f726b00",
            ),
            (
                &["work", "home", "a"],
                "0301ffc8a0afe5e1b10d0008010474616773017704776f726b01cfc2d1cbd7bba6060008010474\
                 616773017704686f6d6501bff4b9bfc5e9a50200080104746167730177016100",
            ),
            (
                &["project/alpha/beta", "project"],
                "0201e79aff9aa087b60d000801047461677301771270726f6a6563742f616c7068612f62657461\
                 01b687a5d389e2b90b000801047461677301770770726f6a65637400",
            ),
            (
                &[
                    "\u{e9}",
                    "e\u{301}",
                    "na\u{ef}ve",
                    "\u{65e5}\u{672c}",
                    "\u{1f389}",
                ],
                "0501bee9e6d4d0ecfa0e0008010474616773017706e697a5e69cac01cce7c696aacaca09000801\
                 04746167730177066e61c3af766501e1b382c6fbfde306000801047461677301770365cc8101f1\
                 9a85e6bfd6f4020008010474616773017704f09f8e8901b0b8fbf7aeeeef010008010474616773\
                 017702c3a900",
            ),
        ] {
            let mut list = s(list);
            for _ in 0..2 {
                let made: String = init(&list).iter().map(|b| format!("{b:02x}")).collect();
                assert_eq!(made, bytes, "{list:?}");
                list.reverse();
            }
        }
    }

    #[test]
    fn empty_states_and_tag_lists_are_canonicalised() {
        assert!(tags(&[]).is_empty());

        let state = init(&s(&[" work ", "", "urgent", "work"]));
        assert_eq!(tags(&state), s(&["urgent", "work"]));
    }
}
