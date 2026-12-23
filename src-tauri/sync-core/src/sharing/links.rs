//! Invite links to a shared folder: making, listing and removing them, and
//! joining by one.
//!
//! A link invites whoever holds it, where an invitation invites a user by
//! name. Its secret is in its text and nowhere else, so a link can be shown
//! once, when it is made, and the server can be asked about it but never
//! for it. See the client library's `mindstream::links` for how that works.

use etebase::{InviteLink, LinkInfo, LinkOptions};
use url::Url;

use super::*;
use crate::error::from_server;

/// The text is not an invite link, or leads to something that is not a
/// shared folder.
const REASON_NOT_A_LINK: &str = "link_invalid";
/// The link is for a server this device is not signed in to.
const REASON_OTHER_SERVER: &str = "link_other_server";
const REASON_NOT_SIGNED_IN: &str = "not_signed_in";

const SECS_PER_DAY: u64 = 24 * 3600;

#[derive(Debug, Clone, Deserialize)]
pub struct CreateShareLinkInput {
    pub collection_id: String,
    pub access_level: ShareAccessLevel,
    /// How many people the link lets in. The server's default is one.
    #[serde(default)]
    pub max_uses: Option<u32>,
    /// How long it lasts. The server's default is a week.
    #[serde(default)]
    pub expires_in_days: Option<u32>,
    /// Whether it may create an account for someone who has none. Only a
    /// server whose signup setting is `invite` allows that.
    #[serde(default)]
    pub allow_signup: bool,
}

/// A link that was just made. `link` is the only copy of its secret.
#[derive(Debug, Clone, Serialize)]
pub struct CreatedShareLink {
    pub link: String,
    pub uid: String,
}

/// A link as the people who manage a folder see it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ShareLink {
    pub uid: String,
    pub access_level: ShareAccessLevel,
    pub max_uses: u32,
    pub uses: u32,
    pub allows_signup: bool,
    /// Seconds since 1970.
    pub expires_at: i64,
    pub created_at: i64,
    pub sender_username: String,
}

impl From<&LinkInfo> for ShareLink {
    fn from(info: &LinkInfo) -> Self {
        Self {
            uid: info.uid().to_string(),
            access_level: info.access_level().into(),
            max_uses: info.max_uses(),
            uses: info.uses(),
            allows_signup: info.allows_signup(),
            expires_at: info.expires_at(),
            created_at: info.created_at(),
            sender_username: info.sender_username().to_string(),
        }
    }
}

/// What a link leads to, for someone deciding whether to join.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ShareLinkPreview {
    /// The server the link belongs to.
    pub server_url: String,
    pub collection_uid: String,
    pub name: Option<String>,
    pub sender_username: String,
    pub access_level: ShareAccessLevel,
    /// The link can still create an account on its server.
    pub can_signup: bool,
    /// This device is signed in to the link's server, so it can join.
    pub signed_in: bool,
    /// The folder is on this device already.
    pub already_member: bool,
}

/// What a link's maker may ask for. A link gives read or write access and
/// never the power to remove everyone else.
pub(super) fn link_options(input: &CreateShareLinkInput) -> AppResult<LinkOptions> {
    if matches!(input.access_level, ShareAccessLevel::Admin) {
        return Err(AppError::InvalidArg(
            "an invite link can let people view or edit, not manage the folder".into(),
        ));
    }
    let mut options = LinkOptions::new().allow_signup(input.allow_signup);
    if let Some(people) = input.max_uses {
        options = options.max_uses(people);
    }
    if let Some(days) = input.expires_in_days {
        options = options.expires_in(u64::from(days) * SECS_PER_DAY);
    }
    Ok(options)
}

/// Whether two addresses name the same server. A link is only good on the
/// server that made it, and the two may be written a little differently:
/// with or without a trailing slash, a default port, or capitals in the
/// host.
pub fn same_server(one: &str, other: &str) -> bool {
    fn parts(text: &str) -> Option<(String, String, Option<u16>, String)> {
        let url = Url::parse(text.trim()).ok()?;
        Some((
            url.scheme().to_string(),
            url.host_str()?.to_ascii_lowercase(),
            url.port_or_known_default(),
            url.path().trim_end_matches('/').to_string(),
        ))
    }
    match (parts(one), parts(other)) {
        (Some(one), Some(other)) => one == other,
        _ => false,
    }
}

fn not_a_link() -> AppError {
    AppError::Refused {
        reason: REASON_NOT_A_LINK,
        message: "that is not an invite link".into(),
    }
}

fn parse_link(text: &str) -> AppResult<InviteLink> {
    InviteLink::parse(text).map_err(|_| not_a_link())
}

/// Refuse `link` unless it is an invite link for `server_url`, the server
/// this device is signed in to, if any.
pub fn check_link_server(server_url: Option<&str>, link: &str) -> AppResult<()> {
    let link = parse_link(link)?;
    let Some(server_url) = server_url else {
        return Err(AppError::Refused {
            reason: REASON_NOT_SIGNED_IN,
            message: "not signed in".into(),
        });
    };
    if !same_server(server_url, link.server_url().as_str()) {
        return Err(AppError::Refused {
            reason: REASON_OTHER_SERVER,
            message: format!("this link is for {}", link.server_url()),
        });
    }
    Ok(())
}

/// The session, if it is on the server `link` is for.
fn session_for<'a>(session: Option<&'a Session<'a>>, link: &InviteLink) -> Option<&'a Session<'a>> {
    session.filter(|session| same_server(session.server_url, link.server_url().as_str()))
}

#[maybe_async::maybe_async]
async fn open_link(link: &InviteLink, client_name: &str) -> AppResult<etebase::LinkPreview> {
    let client = crate::server::client_for(link.server_url().as_str(), client_name)?;
    let preview = link
        .open(&client)
        .await
        .map_err(|e| from_server("open the invite link", e))?;
    // Only a shared folder is something this app joins, for the reason an
    // invitation to anything else is not shown: its maker would be putting a
    // collection of their choosing among the user's.
    if !is_shared_folder(preview.collection_type(), preview.collection_uid()) {
        return Err(not_a_link());
    }
    Ok(preview)
}

/// Make an invite link to a folder, sharing the folder first if it is not
/// shared yet. The link comes back once and cannot be shown again. No sync
/// may run meanwhile: it must not write the folder's space while the folder
/// moves into its share.
#[maybe_async::maybe_async]
pub async fn create_share_link(
    session: &Session<'_>,
    input: CreateShareLinkInput,
) -> AppResult<CreatedShareLink> {
    let Session {
        db,
        account,
        username,
        ..
    } = *session;
    let options = link_options(&input)?;
    let collection_id = input.collection_id.as_str();
    let folder = db.with_conn(|conn| crate::collections::get(conn, collection_id))?;

    let cm = account
        .collection_manager()
        .map_err(|e| AppError::InvalidArg(format!("collection_manager: {e}")))?;
    let existing_scope = db.with_conn(|conn| collection_scope(conn, collection_id))?;
    let (collection, created) =
        resolve_or_create_space(&cm, &folder, existing_scope.as_deref()).await?;

    // Recorded before the link is made. If making it fails, the folder is
    // shared with nobody yet and the next try finds its collection.
    // Recording afterwards would leave a collection nothing points to, and
    // make another on every try.
    db.with_conn(|conn| {
        move_into_space(
            conn,
            collection_id,
            collection.uid(),
            created,
            Some(username),
        )
    })?;

    let link = account
        .create_invite_link(&collection, input.access_level.into(), &options)
        .await
        .map_err(|e| from_server("make an invite link", e))?;

    Ok(CreatedShareLink {
        uid: link.uid().to_string(),
        link: link.to_string(),
    })
}

/// The links into a folder that have not run out of time. One that is used
/// up stays listed until then, so that its maker sees it was used. Empty
/// for a folder that is not shared.
#[maybe_async::maybe_async]
pub async fn list_share_links(
    session: &Session<'_>,
    collection_id: &str,
) -> AppResult<Vec<ShareLink>> {
    let Session { db, account, .. } = *session;
    let Some(scope) = db.with_conn(|conn| collection_scope(conn, collection_id))? else {
        return Ok(Vec::new());
    };
    let cm = account
        .collection_manager()
        .map_err(|e| AppError::InvalidArg(format!("collection_manager: {e}")))?;
    let Some(collection) = open_space(&cm, &scope).await? else {
        return Ok(Vec::new());
    };
    let links = account
        .invite_links(&collection)
        .await
        .map_err(|e| from_server("list invite links", e))?;
    Ok(links.iter().map(ShareLink::from).collect())
}

/// Remove a link, so that it lets nobody else in. Whoever it already let in
/// stays.
#[maybe_async::maybe_async]
pub async fn revoke_share_link(account: &Account, uid: &str) -> AppResult<()> {
    account
        .revoke_invite_link(uid)
        .await
        .map_err(|e| from_server("remove the invite link", e))
}

/// Look at what a pasted link leads to. Joins nothing and needs no account.
/// `session` is the signed-in one, if any.
#[maybe_async::maybe_async]
pub async fn open_share_link(
    db: &Db,
    session: Option<&Session<'_>>,
    client_name: &str,
    link: &str,
) -> AppResult<ShareLinkPreview> {
    let link = parse_link(link)?;
    let preview = open_link(&link, client_name).await?;
    let signed_in = session_for(session, &link).is_some();
    let already_member = db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM collections WHERE space_id = ?1)",
            params![preview.collection_uid()],
            |row| row.get::<_, bool>(0),
        )?)
    })?;
    Ok(ShareLinkPreview {
        server_url: link.server_url().to_string(),
        collection_uid: preview.collection_uid().to_string(),
        name: preview
            .collection_name()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string),
        sender_username: preview.sender_username().to_string(),
        access_level: preview.access_level().into(),
        can_signup: preview.can_signup(),
        signed_in,
        already_member,
    })
}

/// Join the shared folder a link leads to. Like accepting an invitation,
/// this creates nothing locally: the next sync pulls the folder in.
/// `session` is the signed-in one, if any; the caller has checked its
/// server's protocol.
#[maybe_async::maybe_async]
pub async fn claim_share_link(
    session: Option<&Session<'_>>,
    client_name: &str,
    link: &str,
) -> AppResult<()> {
    let link = parse_link(link)?;
    let Some(session) = session else {
        return Err(AppError::Refused {
            reason: REASON_NOT_SIGNED_IN,
            message: "not signed in".into(),
        });
    };
    let Some(session) = session_for(Some(session), &link) else {
        return Err(AppError::Refused {
            reason: REASON_OTHER_SERVER,
            message: format!("this link is for {}", link.server_url()),
        });
    };
    // Looked at before it is claimed, so that a link to anything but a
    // shared folder is never joined.
    open_link(&link, client_name).await?;
    session
        .account
        .claim_invite_link(&link)
        .await
        .map_err(|e| from_server("join by the invite link", e))
}
