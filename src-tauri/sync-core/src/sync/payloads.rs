//! Wire formats for the Etebase items this sync loop reads and writes.
//!
//! Every payload carries our own local `id` so a pulled item correlates
//! back to an existing SQLite row even before this device knows the item
//! (e.g. the row was created on another device). Times are integer
//! milliseconds, as in a row. What shape the payloads of a space have is the
//! space's format to say, not the items'.

use super::*;
use mindstream_storage_core::moves::MoveKey;
use std::collections::BTreeMap;

/// The fields of a pulled payload or item metadata that this version does
/// not know, as they came. A newer version adds optional fields; whatever
/// this one writes back carries them unchanged, so an edit here does not
/// strip them for everyone (`docs/internal/server-design.md`).
pub(super) type Unknown = BTreeMap<String, rmpv::Value>;

/// [`Unknown`] as a row keeps it: NULL when there is none.
pub(super) fn unknown_column(unknown: &Unknown) -> AppResult<Option<Vec<u8>>> {
    if unknown.is_empty() {
        return Ok(None);
    }
    rmp_serde::to_vec_named(unknown)
        .map(Some)
        .map_err(|e| AppError::InvalidArg(format!("encode unknown fields: {e}")))
}

/// What a row's `unknown_fields` column holds. A value this version wrote
/// always reads; anything else counts as none.
pub(super) fn unknown_from_column(raw: Option<Vec<u8>>) -> Unknown {
    raw.and_then(|raw| rmp_serde::from_slice(&raw).ok())
        .unwrap_or_default()
}

/// A time a pulled item carries, if it can stand in a row. The rows' CHECKs
/// take only positive times.
pub(super) fn wire_time(ms: i64) -> Option<i64> {
    (ms > 0).then_some(ms)
}

/// What ends up in `Item::content` for a note. We keep our own `id`
/// (the local SQLite UUID) inside the payload so we can correlate
/// pulled items back to existing local rows even if this device does not
/// know the item yet (e.g. created on another device).
///
/// `note_kind` names the shape of `yrs_state`: the editor's y-prosemirror
/// fragment for Markdown, a Y.Text `body` for plugin documents. Empty for a
/// Markdown note no editor has opened yet; its `body` is then the note.
/// `body` is the rendered Markdown snapshot. A pull writes it again from the
/// merged fragment (`yrs_doc::markdown_body`) and keeps a sent one only when
/// it cannot render the fragment. `crypto_key` is the AES-GCM secret of the live collab room.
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
    /// What plugins keep on the note, a Yjs document (see `plugin_data`).
    /// Optional, so an app without it carries it as an unknown key.
    #[serde(default, with = "serde_bytes", skip_serializing_if = "Vec::is_empty")]
    pub(super) plugin_data_state: Vec<u8>,
    /// None means not trashed.
    pub(super) trashed_at: Option<i64>,
    /// yrs-encoded Doc state — see sync/yrs_doc.rs.
    #[serde(with = "serde_bytes")]
    pub(super) yrs_state: Vec<u8>,
    pub(super) body: String,
    #[serde(with = "serde_bytes")]
    pub(super) crypto_key: Vec<u8>,
    pub(super) note_kind: String,
    pub(super) order: MoveKey,
    pub(super) came_from: Option<Link>,
    #[serde(flatten)]
    pub(super) unknown: Unknown,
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
    pub(super) order: MoveKey,
    pub(super) came_from: Option<Link>,
    #[serde(flatten)]
    pub(super) unknown: Unknown,
}

/// Wire format for a drawing-asset Etebase Item.
///
/// `id` is the same client-generated UUID the SQLite row uses and that
/// drawing records can refer to via `mindstream-asset://<id>` — stable across
/// devices. The item uid doesn't appear here because Etebase already
/// owns it (it's the Item.uid()); this device keeps it in `sync_items`.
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
    #[serde(flatten)]
    pub(super) unknown: Unknown,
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
    #[serde(flatten)]
    pub(super) unknown: Unknown,
}

/// What ends up in `Item::content` for a favourite: the id of the note the
/// account marked. A favourite lives in the vault whatever space the note is
/// in, so the members of a shared folder each keep their own. Unmarking
/// deletes the item.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct FavouritePayload {
    pub(super) id: String,
    pub(super) created: i64,
    #[serde(flatten)]
    pub(super) unknown: Unknown,
}

/// A payload that keeps the fields this version does not know.
pub(super) trait CarriesUnknown {
    fn unknown(&mut self) -> &mut Unknown;
    fn into_unknown(self) -> Unknown;
}

macro_rules! carries_unknown {
    ($($payload:ty),*) => {$(
        impl CarriesUnknown for $payload {
            fn unknown(&mut self) -> &mut Unknown {
                &mut self.unknown
            }
            fn into_unknown(self) -> Unknown {
                self.unknown
            }
        }
    )*};
}
carries_unknown!(
    FolderPayload,
    AssetPayload,
    SignaturePayload,
    FavouritePayload
);

impl NotePayload {
    /// A note as another device sent it, its move order bounded, see
    /// [`MoveKey::pulled`].
    pub(super) fn pulled(raw: &[u8]) -> AppResult<NotePayload> {
        let mut payload: NotePayload = rmp_serde::from_slice(raw)
            .map_err(|e| AppError::InvalidArg(format!("note msgpack: {e}")))?;
        payload.order = payload.order.pulled();
        Ok(payload)
    }
}

impl FolderPayload {
    /// [`NotePayload::pulled`] for a folder.
    pub(super) fn pulled(raw: &[u8]) -> AppResult<FolderPayload> {
        let mut payload: FolderPayload = rmp_serde::from_slice(raw)
            .map_err(|e| AppError::InvalidArg(format!("folder msgpack: {e}")))?;
        payload.order = payload.order.pulled();
        Ok(payload)
    }
}

/// One item of one space: the collection's uid and the item's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Link {
    pub(super) space: String,
    pub(super) uid: String,
}

/// The metadata of an item, as this app writes it. A deleted note or folder
/// keeps it, encrypted and signed like the content was: `moved_to` names
/// the item the row went on as, `None` for a delete for good, `order`
/// is the move's and `row` the note or folder it was, see `mindstream_storage_core::moves`. Other readers see
/// the type, name and time they expect.
///
/// `came_from` is the payload's own, written on every note and folder
/// revision so that the deleted one still has it (`quarantine` reads it).
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct ItemMeta {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub(super) item_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) mtime: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) moved_to: Option<Link>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) order: Option<MoveKey>,
    /// The note or folder the item was, so that a delete can be told to be
    /// that row's without its content.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) row: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) came_from: Option<Link>,
    #[serde(flatten)]
    pub(super) unknown: Unknown,
}

impl ItemMeta {
    pub(super) fn of(item: &Item) -> ItemMeta {
        item.meta_raw()
            .ok()
            .and_then(|raw| rmp_serde::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    /// The metadata a revision goes up with: what this device says of the
    /// item, and the fields it does not know as `over` had them. `over` is
    /// the revision it replaces, or the item a move leaves.
    pub(super) fn revision(
        item_type: &str,
        name: &str,
        came_from: Option<Link>,
        over: Option<&Item>,
    ) -> ItemMeta {
        ItemMeta {
            item_type: Some(item_type.to_string()),
            name: Some(name.to_string()),
            mtime: Some(now_unix_ms()),
            came_from,
            unknown: over.map(|item| Self::of(item).unknown).unwrap_or_default(),
            ..ItemMeta::default()
        }
    }

    /// The metadata a delete of `item` goes up with: what it had, under the
    /// type of the row it was. A revision whose metadata does not read, or
    /// names a type no device knows, would make a delete no device applies.
    pub(super) fn for_delete(item: &Item, item_type: &str) -> ItemMeta {
        let mut meta = Self::of(item);
        meta.item_type = Some(item_type.to_string());
        meta
    }

    pub(super) fn set_on(&self, item: &mut Item) -> AppResult<()> {
        let raw = rmp_serde::to_vec_named(self)
            .map_err(|e| AppError::InvalidArg(format!("encode item meta: {e}")))?;
        item.set_meta_raw(&raw)
            .map_err(|e| AppError::InvalidArg(format!("set item meta: {e}")))
    }
}
