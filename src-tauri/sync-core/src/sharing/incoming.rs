//! The receiving side of a share: listing the invitations that wait for an
//! answer, and giving one.
//!
//! Listing reads and nothing else. An invitation carries the collection's
//! key for its recipient, and the server sends the collection's own item
//! along, so the folder's name can be shown without accepting anything.

use super::*;

/// What the UI is told about an invitation, or `None` when the invitation
/// is not to a shared folder. Nothing else this app makes is ever shared, so
/// an invitation to another kind of collection comes from another program
/// and is not ours to show or answer.
pub(super) fn incoming_share(preview: &InvitationPreview) -> Option<IncomingShare> {
    is_shared_folder(preview.collection_type(), preview.collection_uid()).then(|| IncomingShare {
        invitation_id: preview.uid().to_string(),
        collection_uid: preview.collection_uid().to_string(),
        name: preview
            .collection_name()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string),
        sender_username: preview.sender_username().map(str::to_string),
        access_level: preview.access_level().into(),
        sender_key: None,
    })
}

/// The key an invitation came from, held against the one remembered for its
/// sender. `None` for an invitation that names no sender: there is nobody
/// to remember a key for.
fn sender_key(
    conn: &Connection,
    server_url: &str,
    invitation: &SignedInvitation,
) -> AppResult<Option<UserKey>> {
    invitation
        .sender_username()
        .map(|sender| user_key(conn, server_url, sender, invitation.sender_pubkey()))
        .transpose()
}

/// Every invitation waiting for this account, with what could be read of it.
/// One that cannot be opened is left out: without its content there is
/// neither a type to recognise it by nor a key to accept it with.
#[maybe_async::maybe_async]
async fn incoming_previews(
    manager: &CollectionInvitationManager,
) -> AppResult<Vec<(SignedInvitation, InvitationPreview)>> {
    let mut pages = Pages::default();
    let mut incoming = Vec::new();
    while let Some(cursor) = pages.cursor() {
        let page = manager.list_incoming(Some(&page_options(&cursor))).await;
        pages.read("incoming invitations", page, &mut incoming)?;
    }
    Ok(incoming
        .into_iter()
        .filter_map(|invitation| match manager.preview(&invitation) {
            Ok(preview) => Some((invitation, preview)),
            Err(e) => {
                log::warn!(
                    "[sharing] invitation {} cannot be read: {e}",
                    invitation.uid()
                );
                None
            }
        })
        .collect())
}

/// The invitation to a shared folder with this id, if it is still waiting.
#[maybe_async::maybe_async]
async fn find_incoming_share(
    manager: &CollectionInvitationManager,
    invitation_id: &str,
) -> AppResult<Option<SignedInvitation>> {
    Ok(incoming_previews(manager)
        .await?
        .into_iter()
        .find(|(invitation, preview)| {
            invitation.uid() == invitation_id && incoming_share(preview).is_some()
        })
        .map(|(invitation, _)| invitation))
}

/// The invitations to shared folders that wait for an answer.
#[maybe_async::maybe_async]
pub async fn list_incoming_shares(session: &Session<'_>) -> AppResult<Vec<IncomingShare>> {
    let Session {
        db,
        account,
        server_url,
        ..
    } = *session;
    let manager = account
        .invitation_manager()
        .map_err(|e| AppError::InvalidArg(format!("invitation_manager: {e}")))?;
    let mut shares = Vec::new();
    for (invitation, preview) in incoming_previews(&manager).await? {
        let Some(mut share) = incoming_share(&preview) else {
            continue;
        };
        share.sender_key = db.with_conn(|conn| sender_key(conn, server_url, &invitation))?;
        shares.push(share);
    }
    Ok(shares)
}

/// Accept an invitation to a shared folder. That is the whole of joining:
/// the next sync finds the collection among this account's and pulls the
/// folder in, with the sender's own ids for its folders and notes.
///
/// An invitation is as good as the key it came from. One from a key that is
/// not the one remembered for its sender is refused unless
/// `trust_changed_key` says the user has seen that and wants to go on.
#[maybe_async::maybe_async]
pub async fn accept_share(
    session: &Session<'_>,
    invitation_id: &str,
    trust_changed_key: bool,
) -> AppResult<()> {
    let Session {
        db,
        account,
        server_url,
        ..
    } = *session;
    let manager = account
        .invitation_manager()
        .map_err(|e| AppError::InvalidArg(format!("invitation_manager: {e}")))?;
    let invitation = find_incoming_share(&manager, invitation_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("invitation {invitation_id}")))?;

    let sender = invitation.sender_username().map(str::to_string);
    if let Some(sender) = sender.as_deref() {
        check_key(
            db,
            server_url,
            sender,
            invitation.sender_pubkey(),
            trust_changed_key,
        )?;
    }

    manager
        .accept(&invitation)
        .await
        .map_err(|e| crate::error::from_server("accept invitation", e))?;

    // Accepting is relying on the key, so this is when it is kept.
    if let Some(sender) = sender.as_deref() {
        db.with_conn(|conn| remember_key(conn, server_url, sender, invitation.sender_pubkey()))?;
    }
    Ok(())
}

/// Turn an invitation to a shared folder down. One that is already gone,
/// because the sender withdrew it or another device answered, is as turned
/// down as it can be.
#[maybe_async::maybe_async]
pub async fn decline_share(session: &Session<'_>, invitation_id: &str) -> AppResult<()> {
    let manager = session
        .account
        .invitation_manager()
        .map_err(|e| AppError::InvalidArg(format!("invitation_manager: {e}")))?;
    if let Some(invitation) = find_incoming_share(&manager, invitation_id).await? {
        manager
            .reject(&invitation)
            .await
            .map_err(|e| crate::error::from_server("decline invitation", e))?;
    }
    Ok(())
}
