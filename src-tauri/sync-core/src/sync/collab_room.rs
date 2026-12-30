//! Live-collab rooms: what the `note_room_info` and `note_room_ticket`
//! commands answer.
//!
//! A room is a note's item on the sync server. The server knows who belongs
//! to the item's collection and with what access, so getting in takes a
//! ticket that only a member can ask for, and the server drops document
//! changes from members who may only read. What is left to do here is name
//! the room, fetch the ticket, and derive the key the frames are encrypted
//! under. The server relays those frames and never sees the key.

use super::*;

/// What the live-collab editor needs to connect to a note's room. `None` in
/// place of the whole record means the note has no room to join yet:
/// typically it has not been pushed (no uid), or carries no per-note key.
#[derive(Debug, Serialize)]
pub struct RoomInfo {
    /// Where the room socket connects: the sync server's own address.
    pub url: String,
    /// The collection and item that name the room on the server. The editor
    /// hands them back to `note_room_ticket` when it has to reconnect.
    pub collection: String,
    pub item: String,
    /// A pass into the room, good for one socket and about half a minute.
    /// It is what goes to the webview in place of the session token.
    pub ticket: String,
    /// 32-byte AES-GCM secret, base64 (URL-safe) so it survives JSON IPC
    /// without ballooning into a number array.
    pub key_b64: String,
}

/// The AES-GCM key a note's room encrypts its frames under, derived with
/// HKDF from the key the note carries. It is not that key itself: one key
/// for what is stored and for what goes over the wire would let a break of
/// either take both.
///
/// The same for a note in the vault and for one in a shared folder. Whoever
/// holds the note holds its room's key, and nothing changes it when a member
/// of the folder is removed. Keeping them out of the room is the server's
/// job, which it does by refusing them the ticket and closing their sockets.
/// A folder once gave its rooms a salt that was changed on removal. It was
/// stored under the folder's own key, which a removed member keeps, so it
/// hid nothing from them that the server did not already withhold.
pub(super) fn room_key(note_uid: &str, note_key: &[u8]) -> Result<[u8; 32], String> {
    let hkdf = Hkdf::<Sha256>::new(None, note_key);
    let mut derived_key = [0_u8; 32];
    let mut info = Vec::with_capacity(LIVE_COLLAB_KEY_INFO.len() + note_uid.len());
    info.extend_from_slice(LIVE_COLLAB_KEY_INFO);
    info.extend_from_slice(note_uid.as_bytes());
    hkdf.expand(&info, &mut derived_key)
        .map_err(|e| format!("derive live-collab key: {e}"))?;
    Ok(derived_key)
}

/// Whether the server's answer means "you may not enter this room", as
/// opposed to "try again". Not a member, the note gone, or the session over:
/// asking again gets the same answer, so the editor stops asking.
pub(super) fn room_entry_refused(error: &EtebaseError) -> bool {
    matches!(
        error,
        EtebaseError::NotFound(_)
            | EtebaseError::Unauthorized(_)
            | EtebaseError::PermissionDenied(_)
            // The space is at another format than this app's, see
            // `sync::format`.
            | EtebaseError::Refused { status: 426, .. }
    )
}

pub fn valid_room_uid(uid: &str) -> bool {
    (1..=64).contains(&uid.len())
        && uid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A fresh ticket for a room the editor already knows, for reconnecting.
/// `None` means the server will not let this account in, and trying again
/// will not change that. An error is worth retrying.
#[maybe_async::maybe_async]
pub async fn room_ticket(
    account: &Account,
    collection: &str,
    item: &str,
) -> Result<Option<String>, String> {
    match account.mindstream().room_ticket(collection, item).await {
        Ok(ticket) => Ok(Some(ticket.ticket().to_string())),
        Err(e) if room_entry_refused(&e) => Ok(None),
        Err(e) => Err(format!("room ticket: {e}")),
    }
}

/// The key a note carries and the revision it was read off, as the server has
/// the note. `None` where there is no room to be had: the collection or the
/// note is gone or cannot be fetched, or the note is from before live sessions
/// and has no key.
#[maybe_async::maybe_async]
async fn fetch_note_key(
    account: &Account,
    col_uid: &str,
    note_uid: &str,
) -> Result<Option<(Vec<u8>, String)>, String> {
    let cm = account
        .collection_manager()
        .map_err(|e| format!("collection_manager: {e}"))?;
    let col = match cm.fetch(col_uid, None).await {
        Ok(c) if !c.is_deleted() => c,
        Ok(_) => return Ok(None),
        Err(e) => {
            log::warn!("[room_info] fetch the note's collection failed: {e}");
            return Ok(None);
        }
    };
    let im = cm
        .item_manager(&col)
        .map_err(|e| format!("item_manager: {e}"))?;
    let item = match im.fetch(note_uid, None).await {
        Ok(it) => it,
        Err(e) => {
            log::warn!("[room_info] fetch note item {note_uid} failed: {e}");
            return Ok(None);
        }
    };
    if item.is_deleted() || item.is_missing_content() {
        return Ok(None);
    }
    let raw = item.content().map_err(|e| format!("item content: {e}"))?;
    let payload: NotePayload = match rmp_serde::from_slice(&raw) {
        Ok(p) => p,
        Err(e) => {
            log::warn!("[room_info] payload decode failed: {e}");
            return Ok(None);
        }
    };
    // Empty for a note from before live sessions. No room, rather than a
    // key made of nothing.
    Ok((!payload.crypto_key.is_empty()).then(|| (payload.crypto_key, item.etag().to_string())))
}

/// Where the note `id` lives on the server: its item uid and the
/// collection it is an item of. `None` when it has not been pushed, and for a
/// note of a version this app cannot write, whose room it must not join.
pub fn room_of(db: &Db, id: &str) -> AppResult<Option<(String, String)>> {
    db.with_conn(|c| {
        if !mindstream_storage_core::note_schema::content_writable(c, id)? {
            return Ok(None);
        }
        let note_lookup: Option<(Option<String>, Option<String>)> = c
            .query_row(
                &format!(
                    "SELECT {}, space_id FROM notes WHERE id = ?1",
                    live_uid_sql("note", "notes.id")
                ),
                params![id],
                |r| Ok((r.get::<_, Option<String>>(0)?, spaces::scope(r.get(1)?))),
            )
            .optional()?;
        let Some((Some(note_uid), scope)) = note_lookup else {
            return Ok(None);
        };
        // The collection the note is an item of: the vault, or for a note
        // in a shared folder the folder's collection, whose uid is the scope.
        let Some(col_uid) = scope.or(spaces::vault_collection(c)?) else {
            return Ok(None);
        };
        Ok(Some((col_uid, note_uid)))
    })
}

/// What the editor needs to join the room of the note `note_id`, which is
/// the item `note_uid` of the collection `col_uid`, see [`room_of`].
#[maybe_async::maybe_async]
pub async fn room_info(
    db: &Db,
    account: &Account,
    seal: Option<&room_keys::Seal>,
    note_id: &str,
    col_uid: String,
    note_uid: String,
) -> Result<Option<RoomInfo>, String> {
    // The note's key, from what the last sync kept. Then the ticket below is
    // the only request. A key that is not kept, or that this session cannot
    // open, is fetched as it always was, and kept for next time.
    let kept = match seal {
        Some(seal) => db
            .with_conn(|conn| match sync_items::live(conn, "note", note_id)? {
                Some((uid, etag)) if uid == note_uid => {
                    room_keys::load_revision(conn, seal, note_id, &uid, &etag)
                }
                _ => Ok(None),
            })
            .map_err(|e| format!("read the kept room key: {e}"))?,
        None => None,
    };
    let note_key = match kept {
        Some(key) => key,
        None => {
            let Some((key, etag)) = fetch_note_key(account, &col_uid, &note_uid).await? else {
                return Ok(None);
            };
            let mut learned = room_keys::Learned::default();
            learned.note(note_id, &key, &note_uid, &etag);
            if let Err(err) = room_keys::keep(db, seal, learned) {
                log::warn!("[room_info] could not keep the room key: {err}");
            }
            key
        }
    };
    let key = room_key(&note_uid, &note_key)?;

    // A member who may only read gets a ticket like anyone else. The server
    // lets them watch and drops what they send.
    let rooms = account.mindstream();
    let ticket = match rooms.room_ticket(&col_uid, &note_uid).await {
        Ok(ticket) => ticket,
        Err(e) if room_entry_refused(&e) => return Ok(None),
        Err(e) => {
            // Most likely a server without rooms, or one that is
            // unreachable. The editor works without live collab.
            log::warn!("[room_info] room ticket for {note_uid} failed: {e}");
            return Ok(None);
        }
    };
    Ok(Some(RoomInfo {
        url: rooms.room_url().map_err(|e| format!("room url: {e}"))?,
        collection: col_uid,
        item: note_uid,
        ticket: ticket.ticket().to_string(),
        key_b64: etebase::utils::to_base64(&key).map_err(|e| format!("encode key: {e}"))?,
    }))
}
