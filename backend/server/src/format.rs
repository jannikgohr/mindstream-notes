//! Which side needs updating: the protocol a client speaks, and the format
//! of each space.
//!
//! A client names its protocol level in a header on every request. One that
//! names another level than this server's is refused with a code that says
//! which side is behind, in the app's words: `server_protocol_too_new` when
//! the app has to be updated. Apps before 0.5 name no level, and they get the
//! same answer, which 0.4.0 shows as "update the app" at sign-in and sign-up.
//! Signed in, 0.4.0 would remove its copies of shared folders, so it must not
//! get that far. Only the routes in [`check_protocol`] take a request without
//! the header.
//!
//! A space (a collection) has one integer format, the shape of the items in
//! it. A client names the format it reads and writes in a second header.
//! Item writes must name the space's format exactly: an older app is told to
//! update, and a newer one has to wait for the owner to raise the format.
//! Only the owner raises it, and it never goes down. For the vault the owner
//! is the account itself, so any of its devices may. For a shared folder no
//! member can lock the others out by raising it.

use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::auth::AuthUser;
use crate::collections::{membership, Membership};
use crate::error::{ApiError, ApiResult};
use crate::events::{self, Event};
use crate::sharing::touch_collection;
use crate::{AppState, PROTOCOL_LEVEL};

pub const PROTOCOL_HEADER: &str = "mindstream-protocol";
pub const FORMAT_HEADER: &str = "mindstream-format";

fn header_number(headers: &HeaderMap, name: &str) -> ApiResult<Option<i64>> {
    let Some(value) = headers.get(name) else {
        return Ok(None);
    };
    value
        .to_str()
        .ok()
        .and_then(|text| text.trim().parse::<i64>().ok())
        .map(Some)
        .ok_or_else(|| ApiError::bad_request(format!("Malformed {name} header")))
}

fn app_too_old(code: &'static str, detail: &str) -> ApiError {
    ApiError::new(StatusCode::UPGRADE_REQUIRED, code, detail)
}

/// For the routes that have to answer whoever asks: `/mindstream/info/`,
/// which is how an app learns the server's level, and the two sockets, which
/// a web view opens without headers. A room takes a ticket and the feed a
/// session, and only the routes behind [`require_protocol`] give either.
pub async fn check_protocol(request: Request, next: Next) -> Response {
    protocol(request, next, false).await
}

/// For every other route: a request has to name this server's level.
pub async fn require_protocol(request: Request, next: Next) -> Response {
    protocol(request, next, true).await
}

async fn protocol(request: Request, next: Next, required: bool) -> Response {
    let level = match header_number(request.headers(), PROTOCOL_HEADER) {
        Ok(level) => level,
        Err(err) => return err.into_response(),
    };
    match level {
        None if !required => next.run(request).await,
        Some(level) if level == i64::from(PROTOCOL_LEVEL) => next.run(request).await,
        None => app_too_old(
            "server_protocol_too_new",
            "This server uses a newer protocol. Update the app to connect.",
        )
        .into_response(),
        Some(level) if level < i64::from(PROTOCOL_LEVEL) => app_too_old(
            "server_protocol_too_new",
            "This app is older than the sync server. Update the app to keep syncing.",
        )
        .into_response(),
        Some(_) => app_too_old(
            "server_protocol_too_old",
            "The sync server is older than this app. Ask its administrator to update it.",
        )
        .into_response(),
    }
}

/// The format the client reads and writes. A client that names none is
/// older than every space.
pub(crate) fn declared(headers: &HeaderMap) -> ApiResult<i64> {
    Ok(header_number(headers, FORMAT_HEADER)?.unwrap_or(0))
}

fn space_too_new() -> ApiError {
    app_too_old(
        "format_too_old",
        "A newer app upgraded this space. Update the app to keep syncing it.",
    )
}

/// The format a new space starts at: the one its creator writes.
pub(crate) fn new_space_format(headers: &HeaderMap) -> ApiResult<i32> {
    i32::try_from(declared(headers)?)
        .ok()
        .filter(|format| *format >= 1)
        .ok_or_else(space_too_new)
}

pub(crate) fn check_write(collection: &Membership, declared: i64) -> ApiResult<()> {
    let format = i64::from(collection.format);
    if declared < format {
        return Err(space_too_new());
    }
    if declared > format {
        return Err(ApiError::forbidden(
            "format_not_raised",
            "This space is at an older format than this app writes. Its owner's app raises it.",
        ));
    }
    Ok(())
}

/// Raise a space to the format the client declares. Raising it to where it
/// is already succeeds and changes nothing.
pub async fn raise(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
    Path(collection_uid): Path<String>,
) -> ApiResult<StatusCode> {
    let declared = declared(&headers)?;
    let mut tx = state.pool.begin().await?;
    let collection = membership(&mut tx, user.account_id, &collection_uid, true).await?;
    collection.require_live()?;
    if user.account_id != collection.owner_id {
        return Err(ApiError::forbidden(
            "owner_required",
            "Only the collection's owner can raise its format.",
        ));
    }
    let format = i64::from(collection.format);
    if declared < format {
        return Err(space_too_new());
    }
    if declared == format {
        return Ok(StatusCode::NO_CONTENT);
    }
    let raised = i32::try_from(declared).map_err(|_| ApiError::bad_request("Format too large"))?;
    touch_collection(&mut tx, collection.id).await?;
    sqlx::query("UPDATE collections SET format = $2 WHERE id = $1 AND format < $2")
        .bind(collection.id)
        .bind(raised)
        .execute(&mut *tx)
        .await?;
    let changed = Event::Changed {
        collection: collection.id,
        session: Some(user.session_id),
    };
    events::publish(&mut tx, &changed).await?;
    // Open rooms were let in at the old format. Every client asks for a new
    // ticket when its room closes, which only the new format is given.
    let rooms = Event::CollectionClosed {
        collection: collection.id,
    };
    events::publish(&mut tx, &rooms).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
