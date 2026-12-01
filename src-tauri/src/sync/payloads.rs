//! Wire formats for the Etebase items this sync loop reads and writes.
//!
//! Every payload carries our own local `id` so a pulled item correlates
//! back to an existing SQLite row even before its `etebase_uid` has been
//! persisted (e.g. the row was created on another device). Times are integer
//! milliseconds, as in a row. What shape the payloads of a space have is the
//! space's format to say, not the items'.

use super::*;

/// A time a pulled item carries, if it can stand in a row. The rows' CHECKs
/// take only positive times.
pub(super) fn wire_time(ms: i64) -> Option<i64> {
    (ms > 0).then_some(ms)
}

/// What ends up in `Item::content` for a note. We keep our own `id`
/// (the local SQLite UUID) inside the payload so we can correlate
/// pulled items back to existing local rows even if the etebase_uid
/// hasn't been persisted yet (e.g. created on another device).
///
/// `note_kind` names the shape of `yrs_state`: the editor's y-prosemirror
/// fragment for Markdown, a Y.Text `body` for plugin documents. Empty for a
/// Markdown note no editor has opened yet; its `body` is then the note.
/// `body` is the rendered markdown snapshot, which Rust cannot render from
/// the fragment. `crypto_key` is the AES-GCM secret of the live collab room.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct NotePayload {
    pub(super) id: String,
    pub(super) parent_folder_id: Option<String>,
    pub(super) title: String,
    pub(super) position: i64,
    pub(super) created: i64,
    pub(super) modified: i64,
    /// The note's tags, a Yjs document (see `tags_crdt`). `note_tags` is
    /// the local projection of it.
    #[serde(with = "serde_bytes")]
    pub(super) tags_state: Vec<u8>,
    /// None means not trashed.
    pub(super) trashed_at: Option<i64>,
    /// yrs-encoded Doc state — see sync/yrs_doc.rs.
    #[serde(with = "serde_bytes")]
    pub(super) yrs_state: Vec<u8>,
    pub(super) body: String,
    #[serde(with = "serde_bytes")]
    pub(super) crypto_key: Vec<u8>,
    pub(super) favourite: bool,
    pub(super) note_kind: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct FolderPayload {
    pub(super) id: String,
    pub(super) parent_folder_id: Option<String>,
    pub(super) name: String,
    pub(super) position: i64,
    pub(super) created: i64,
    pub(super) modified: i64,
    /// None means not trashed.
    pub(super) trashed_at: Option<i64>,
}

/// Wire format for a drawing-asset Etebase Item.
///
/// `id` is the same client-generated UUID the SQLite row uses and that
/// drawing records can refer to via `mindstream-asset://<id>` — stable across
/// devices. `etebase_uid` doesn't appear here because Etebase already
/// owns it (it's the Item.uid()); we only need it on the local row for
/// dirty-tracking and tombstone routing.
///
/// `owning_note_id` carries the FK back to the note so a fresh device
/// can stitch pulled assets to their drawings. If the note hasn't been
/// pulled yet (small race window between notes-pull and assets-pull),
/// apply_asset skips the row without advancing the stoken — the next
/// sync retries it once the note exists locally.
///
/// `bytes` are the raw file payload. Etebase encrypts the whole item
/// content end-to-end with the collection key, so the relay only sees
/// ciphertext — same E2EE story as notes.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct AssetPayload {
    pub(super) id: String,
    pub(super) owning_note_id: String,
    pub(super) mime_type: String,
    #[serde(with = "serde_bytes")]
    pub(super) bytes: Vec<u8>,
    pub(super) size: i64,
    pub(super) created: i64,
    pub(super) modified: i64,
}

/// What ends up in `Item::content` for a signature. `data` is the opaque
/// JSON geometry blob (see signatures/mod.rs); we keep our own `id` inside
/// so pulled items correlate back to local rows. Etebase E2E-encrypts the
/// whole content, same as notes/assets.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct SignaturePayload {
    pub(super) id: String,
    pub(super) data: String,
    pub(super) created: i64,
    pub(super) modified: i64,
}

/// What ends up in `Item::content` for a placement record, see
/// `mindstream_storage_core::placements`. `id` is the note or folder it is
/// for, and one row has one record.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct PlacementPayload {
    pub(super) id: String,
    /// The shared folder's scope, or `None` for the vault.
    pub(super) scope: Option<String>,
    pub(super) moved_at: i64,
    pub(super) carried_at: i64,
    pub(super) depth: i64,
    pub(super) gen: i64,
    pub(super) deleted: bool,
    pub(super) nonce: String,
}
