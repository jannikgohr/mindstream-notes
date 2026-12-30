//! Mindstream's sync server.
//!
//! One process serves account, storage and sharing routes over HTTP. It
//! speaks the protocol of the Etebase client library the app ships, so
//! everything a client stores here is ciphertext the server cannot read. What
//! the server adds is order and access control: which change came first, and
//! who may see or make it.

pub mod admin;
mod admin_api;
mod auth;
mod blob;
mod blob_dir;
mod chunks;
mod collections;
pub mod config;
mod edge;
mod error;
mod events;
mod feed;
mod format;
mod generation;
mod hub;
mod join;
mod keys;
pub mod limits;
mod links;
mod rooms;
mod security;
mod sharing;
// The account reset route is compiled out of release builds entirely, so no
// production artifact can serve it whatever its configuration says. Debug
// builds (developer machines, the client library's conformance run) keep it
// behind the TEST_RESET setting.
#[cfg(debug_assertions)]
mod test_reset;
#[cfg(test)]
mod testing;
pub mod totp;
mod vault;
mod web;
mod wire;

use std::ops::Deref;
use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::http::{header, HeaderValue};
use axum::middleware;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::Serialize;
use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, PgConnection, PgPool, Row};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

use blob::BlobStore;
pub use config::Config;
use keys::Keys;

pub struct Inner {
    pub(crate) pool: PgPool,
    pub(crate) blobs: BlobStore,
    pub(crate) keys: Keys,
    pub(crate) vault: vault::Vault,
    pub(crate) auth_limiter: edge::RateLimiter,
    pub(crate) lookup_limiter: edge::AccountLimiter,
    /// Names each account looked up that turned out to be nobody's.
    pub(crate) unknown_names: security::CodeLimiter,
    /// What caps open connections, and what caps open sockets.
    pub(crate) connections: Arc<edge::Gate>,
    pub(crate) sockets: Arc<edge::Gate>,
    /// What caps the bytes of request bodies in memory.
    pub(crate) bodies: Arc<edge::Gate>,
    /// What caps the bytes of responses in memory.
    pub(crate) responses: Arc<edge::Gate>,
    pub(crate) code_limiter: security::CodeLimiter,
    /// Wrong passwords per account, same throttle shape as the codes above
    /// but looser: people mistype passwords more often than codes.
    pub(crate) password_limiter: security::CodeLimiter,
    pub(crate) hub: hub::Hub,
    /// The browser app, when this server serves one.
    pub(crate) web: Option<web::WebApp>,
    pub(crate) config: Config,
}

#[derive(Clone)]
pub struct AppState(Arc<Inner>);

impl Deref for AppState {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}

pub use generation::{DATA_GENERATION, DATA_GENERATION_RELEASE};

pub enum StartError {
    Database(sqlx::Error),
    Migration(sqlx::migrate::MigrateError),
    /// Written by a server from before this generation, or one that never
    /// recorded it.
    OldData,
    /// Written by a server of the generation it holds, which is newer.
    NewerData(i32),
    Blobs(std::io::Error),
    /// The blob directory belongs to another database.
    OtherBlobs(String),
    SecretKey(std::io::Error),
    WebApp(std::io::Error),
    /// An admin command found no blob directory or secret key that a
    /// server on this database made.
    NotServed(String),
}

/// What a process opens the server's data for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Serve it. The first start pairs an empty blob directory with the
    /// database and creates the secret key.
    Serve,
    /// Run an admin command on it. Uses only what a server already made,
    /// so that a run outside the server's container fails instead of
    /// setting up a blob directory and key of its own.
    Admin,
}

/// How an admin command finds what the server made.
pub(crate) const RUN_WHERE_SERVED: &str =
    "Run admin commands where the server runs, with its settings: from the directory \
     that holds compose.yml, as `docker compose exec server mindstream-server ...`.";

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::Database(err) => write!(f, "database: {err}"),
            StartError::Migration(err) => write!(f, "migration: {err}"),
            StartError::OldData => write!(
                f,
                "This database was written by a Mindstream server older than \
                 {DATA_GENERATION_RELEASE}, and this version cannot use it. Nothing was changed.\n\
                 To keep using that data, run the server version you ran before.\n\
                 To start over, point the server at an empty database and an empty blob \
                 directory. Keep the old pair to go back.\n\
                 See {}",
                generation::docs_link("data-generations")
            ),
            StartError::NewerData(found) => write!(
                f,
                "This database was written by a newer Mindstream server (data generation \
                 {found}; this server knows {DATA_GENERATION}), and this version cannot use \
                 it. Nothing was changed.\n\
                 Update the server to use that data.\n\
                 See {}",
                generation::docs_link("data-generations")
            ),
            StartError::Blobs(err) => write!(f, "blob directory: {err}"),
            StartError::OtherBlobs(refusal) => f.write_str(refusal),
            StartError::SecretKey(err) => write!(f, "secret key: {err}"),
            StartError::WebApp(err) => write!(f, "web app: {err}"),
            StartError::NotServed(refusal) => f.write_str(refusal),
        }
    }
}

// `main` prints its error with Debug, and the refusals are meant to be read.
impl std::fmt::Debug for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for StartError {}

impl AppState {
    /// Bytes of request bodies held in memory, now and as they change.
    pub fn body_bytes_held(&self) -> tokio::sync::watch::Receiver<usize> {
        self.bodies.held()
    }

    /// Connect to the database, bring its schema up to date and load the
    /// server's secret. Starts nothing: [`serve`] runs the server's
    /// background work for as long as it serves.
    pub async fn open(config: Config, role: Role) -> Result<Self, StartError> {
        let web = match config.web_dir().filter(|_| role == Role::Serve) {
            Some(dir) => Some(web::WebApp::load(dir).await.map_err(StartError::WebApp)?),
            None => None,
        };
        let pool = pool(&config.database_url, config.database_connections)
            .await
            .map_err(StartError::Database)?;
        let blobs = match role {
            Role::Serve => BlobStore::open(&config.blob_dir).await,
            Role::Admin => BlobStore::open_existing(&config.blob_dir).await,
        }
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound if role == Role::Admin => StartError::NotServed(format!(
                "There is no blob directory at {}, so no server has started with these \
                 settings. Nothing was changed.\n{RUN_WHERE_SERVED}",
                config.blob_dir.display()
            )),
            _ => StartError::Blobs(err),
        })?;
        // An admin command refuses before it changes anything: before
        // migrations, and before the database gets keys of its own.
        let admin_vault = match role {
            Role::Admin => Some(load_vault(&config, role).await?),
            Role::Serve => None,
        };
        generation::prepare(&pool, &blobs, &config.database_name(), role).await?;
        let keys = Keys::load(&pool).await.map_err(StartError::Database)?;
        let vault = match admin_vault {
            Some(vault) => vault,
            None => load_vault(&config, role).await?,
        };
        let auth_limiter =
            edge::RateLimiter::new(config.auth_rate_per_minute, config.auth_rate_burst);
        let lookup_limiter =
            edge::RateLimiter::new(config.lookup_rate_per_minute, config.lookup_rate_burst);
        let files = edge::raise_open_file_limit();
        let total =
            edge::connection_room(config.max_connections, files, config.database_connections);
        if config.max_connections > 0 && total < config.max_connections {
            tracing::warn!(
                "the process may open {} files, which leaves room for {total} connections, \
                 not the {} configured; raise its limit on open files to allow them",
                files.unwrap_or_default(),
                config.max_connections
            );
        }
        let gate = || edge::Gate::new(config.max_connections_per_address, total);
        // A cap below the largest page would refuse that page for ever.
        let largest_page =
            usize::try_from(config.max_page_bytes).unwrap_or(0) + edge::PAGE_FRAMING_BYTES;
        let response_room = |cap: usize| match cap {
            0 => 0,
            cap => cap.max(largest_page),
        };
        let state = Self(Arc::new(Inner {
            pool,
            blobs,
            keys,
            vault,
            auth_limiter,
            lookup_limiter,
            unknown_names: security::CodeLimiter::new(
                match config.unknown_names_per_day {
                    0 => u32::MAX,
                    names => names,
                },
                std::time::Duration::from_secs(24 * 60 * 60),
            ),
            connections: gate(),
            sockets: gate(),
            bodies: edge::Gate::new(
                config.max_body_bytes_in_flight_per_address,
                config.max_body_bytes_in_flight,
            ),
            responses: edge::Gate::new(
                response_room(config.max_response_bytes_in_flight_per_address),
                response_room(config.max_response_bytes_in_flight),
            ),
            code_limiter: security::CodeLimiter::default(),
            password_limiter: security::CodeLimiter::new(10, std::time::Duration::from_secs(600)),
            hub: hub::Hub::default(),
            web,
            config,
        }));
        Ok(state)
    }
}

async fn pool(url: &str, connections: u32) -> sqlx::Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(connections)
        // sqlx before 0.9.1 loses track of a transaction whose BEGIN was
        // cancelled, and would hand the connection on with it open. Not
        // keeping such a connection rolls the transaction back.
        .after_release(|conn, _| Box::pin(async { Ok(!in_transaction(conn).await?) }))
        .connect(url)
        .await
}

/// Whether a transaction is open on the connection. Time stands still inside
/// one. In a statement of its own, sent in one message, the two are equal.
async fn in_transaction(conn: &mut PgConnection) -> sqlx::Result<bool> {
    conn.fetch_one("SELECT now() <> statement_timestamp()")
        .await?
        .try_get(0)
}

/// The secret key, which only [`Role::Serve`] creates when it is missing.
async fn load_vault(config: &Config, role: Role) -> Result<vault::Vault, StartError> {
    vault::Vault::load(
        config.secret_key.as_deref(),
        &config.secret_key_file(),
        role == Role::Serve,
    )
    .await
    .map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound if role == Role::Admin => StartError::NotServed(format!(
            "There is no secret key at {}, so no server has started with these settings. \
             Nothing was changed.\n{RUN_WHERE_SERVED}",
            config.secret_key_file().display()
        )),
        _ => StartError::SecretKey(err),
    })
}

async fn healthz() -> &'static str {
    "ok\n"
}

/// Bumped when the server stops understanding older clients or starts
/// requiring something of them. A client compares it with the levels it
/// knows and tells the user which side needs updating, and the server does
/// the same with the level a client names, see [`format`].
///
/// 2: integer millisecond times in payloads, no per-item schema, and a
/// format per space.
pub const PROTOCOL_LEVEL: u32 = 2;

#[derive(Serialize)]
struct ServerInfo {
    server: &'static str,
    version: &'static str,
    protocol: u32,
    signup: &'static str,
}

/// What this server is, for a client deciding whether it can talk to it.
/// JSON, unlike the rest of the API, so it can be read with nothing but curl.
async fn info(axum::extract::State(state): axum::extract::State<AppState>) -> Json<ServerInfo> {
    Json(ServerInfo {
        server: "mindstream-server",
        version: env!("CARGO_PKG_VERSION"),
        protocol: PROTOCOL_LEVEL,
        signup: match state.config.signup {
            config::SignupPolicy::Open => "open",
            config::SignupPolicy::Invite => "invite",
            config::SignupPolicy::Closed => "closed",
        },
    })
}

/// Largest body taken from someone who has not shown who they are. What
/// these routes carry is a few keys and names, and a body is buffered before
/// a handler can look at it.
const SIGN_IN_BODY_BYTES: usize = 64 * 1024;

pub fn router(state: AppState) -> Router {
    let sign_in = || DefaultBodyLimit::max(SIGN_IN_BODY_BYTES);
    // Paths are written out in full. Nesting a router would make its root
    // answer at `/collection` but not at `/collection/`, and the client
    // always sends the trailing slash.
    // Only the debug-only test reset route reassigns this; release builds
    // keep it immutable.
    #[cfg_attr(not(debug_assertions), allow(unused_mut))]
    let mut api = Router::new()
        .route("/mindstream/usage/", get(limits::usage))
        .route("/mindstream/security/", get(security::status))
        .route("/mindstream/totp/enroll/", post(security::enroll_totp))
        .route("/mindstream/totp/confirm/", post(security::confirm_totp))
        .route("/mindstream/totp/disable/", post(security::disable_totp))
        .route(
            "/mindstream/backup-codes/",
            post(security::new_backup_codes),
        )
        .route("/mindstream/recovery/", put(security::set_recovery))
        .route("/mindstream/sessions/", get(security::list_sessions))
        .route(
            "/mindstream/sessions/revoke-others/",
            post(security::revoke_other_sessions),
        )
        .route(
            "/mindstream/sessions/{session}/",
            delete(security::revoke_session),
        )
        .route(
            "/collection/{collection}/item/{item}/room-ticket/",
            post(rooms::room_ticket),
        )
        .route("/authentication/is_etebase/", get(auth::is_etebase))
        .route(
            "/authentication/signup/",
            post(auth::signup).layer(sign_in()),
        )
        .route(
            "/authentication/login_challenge/",
            post(auth::login_challenge).layer(sign_in()),
        )
        .route("/authentication/login/", post(auth::login).layer(sign_in()))
        .route("/authentication/logout/", post(auth::logout))
        .route(
            "/authentication/change_password/",
            post(auth::change_password).layer(sign_in()),
        )
        .route("/authentication/dashboard_url/", post(auth::dashboard_url))
        .route(
            "/authentication/recover/",
            post(security::recover).layer(sign_in()),
        )
        .route(
            "/authentication/recover/complete/",
            post(security::complete_recovery).layer(sign_in()),
        )
        .route(
            "/collection/",
            get(collections::list_all).post(collections::create_collection),
        )
        .route("/collection/list_multi/", post(collections::list_multi))
        .route(
            "/collection/{collection}/",
            get(collections::fetch_collection),
        )
        .route("/collection/{collection}/format/", post(format::raise))
        .route(
            "/collection/{collection}/item/",
            get(collections::list_items),
        )
        .route(
            "/collection/{collection}/item/fetch_updates/",
            post(collections::fetch_updates),
        )
        .route(
            "/collection/{collection}/item/batch/",
            post(collections::batch),
        )
        .route(
            "/collection/{collection}/item/transaction/",
            post(collections::transaction),
        )
        .route(
            "/collection/{collection}/item/move/",
            post(collections::move_items),
        )
        .route(
            "/collection/{collection}/item/{item}/",
            get(collections::fetch_item),
        )
        .route(
            "/collection/{collection}/item/{item}/revision/",
            get(collections::list_revisions),
        )
        .route(
            "/collection/{collection}/item/{item}/chunk/{chunk}/",
            put(chunks::upload_chunk).layer(DefaultBodyLimit::max(chunks::MAX_CHUNK_UPLOAD_BYTES)),
        )
        .route(
            "/collection/{collection}/item/{item}/chunk/{chunk}/download/",
            get(chunks::download_chunk),
        )
        .route(
            "/collection/{collection}/member/",
            get(sharing::list_members),
        )
        .route(
            "/collection/{collection}/member/leave/",
            post(sharing::leave),
        )
        .route(
            "/collection/{collection}/member/{username}/",
            delete(sharing::remove_member).patch(sharing::modify_member),
        )
        .route("/invitation/incoming/", get(sharing::list_incoming))
        .route(
            "/invitation/incoming/{uid}/",
            get(sharing::fetch_incoming).delete(sharing::reject),
        )
        .route("/invitation/incoming/{uid}/accept/", post(sharing::accept))
        .route(
            "/invitation/outgoing/",
            get(sharing::list_outgoing).post(sharing::invite),
        )
        .route(
            "/invitation/outgoing/fetch_user_profile/",
            get(sharing::fetch_user_profile),
        )
        .route("/invitation/outgoing/{uid}/", delete(sharing::disinvite))
        .route("/mindstream/link/", get(links::list).post(links::create))
        .route("/mindstream/link/{uid}/", delete(links::revoke))
        .route(
            "/mindstream/link/{uid}/open/",
            post(links::open).layer(sign_in()),
        )
        .route("/mindstream/link/{uid}/claim/", post(links::claim));
    // See the module gate above: release builds never serve this route.
    #[cfg(debug_assertions)]
    if state.config.test_reset {
        api = api.route("/test/authentication/reset/", post(test_reset::reset));
    }
    let open = Router::new()
        .route("/mindstream/info/", get(info))
        .route("/mindstream/feed/", get(feed::feed_socket))
        .route("/room/", get(rooms::room_socket))
        .layer(middleware::from_fn(format::check_protocol));
    let api = api
        .layer(middleware::from_fn(format::require_protocol))
        .merge(open);

    let mut admin = Router::new();
    if state.config.admin_token().is_some() {
        admin = admin
            .route("/account/{username}/", get(admin_api::account))
            .route(
                "/account/{username}/entitlements/",
                put(admin_api::set_entitlements).delete(admin_api::clear_entitlements),
            );
    }

    // On every answer, whatever produced it. Nothing here is meant to be
    // framed by another site, guessed at by a browser, or named in a referrer.
    let fixed =
        |name, value| SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value));
    Router::new()
        .route("/healthz", get(healthz))
        .route("/join/{uid}", get(join::page))
        .nest("/api/v1", api)
        .nest("/admin/v1", admin)
        .fallback(web::serve)
        .layer(DefaultBodyLimit::max(state.config.max_body_bytes))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            edge::hold_body_room,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            edge::hold_response_room,
        ))
        .layer(fixed(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(fixed(header::X_FRAME_OPTIONS, "DENY"))
        .layer(fixed(header::REFERRER_POLICY, "no-referrer"))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Whether `MINDSTREAM_LISTEN` keeps the server on this machine. Anything
/// else may be reachable by strangers, so dangerous settings refuse it.
pub fn listen_is_loopback(listen: &str) -> bool {
    use std::net::ToSocketAddrs;

    if let Ok(addr) = listen.parse::<std::net::SocketAddr>() {
        return addr.ip().is_loopback();
    }
    // A hostname: every address it resolves to must be loopback, and it must
    // resolve to something. Unresolvable or unparsable means not provably
    // loopback, which fails closed.
    if let Some((host, _)) = listen.rsplit_once(':') {
        let host = host.trim_matches(|c| c == '[' || c == ']');
        if let Ok(addrs) = format!("{host}:0").to_socket_addrs() {
            let mut any = false;
            for addr in addrs {
                any = true;
                if !addr.ip().is_loopback() {
                    return false;
                }
            }
            return any;
        }
    }
    false
}

pub use edge::EXIT_LIMIT;

/// Serve until `shutdown` resolves. Then send every socket away and let the
/// requests under way finish, for a few seconds at most. The server's
/// background work runs only while this does.
pub async fn serve(
    listener: tokio::net::TcpListener,
    state: AppState,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    // Backstop for the check in main: whoever serves through this function —
    // the binary or a library consumer — refuses the reset route past
    // loopback. Release builds do not contain the route at all.
    if state.config.test_reset && !listen_is_loopback(&state.config.listen) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "refusing to start with MINDSTREAM_TEST_RESET=true on {}: \
                 the account reset route must only ever listen on loopback",
                state.config.listen
            ),
        ));
    }
    if let Some(web) = &state.web {
        tracing::info!("serving the web app from {}", web.dir().display());
    }
    let listener = edge::CappedListener::new(
        listener,
        Arc::clone(&state.connections),
        state.config.trusted_proxies(),
    );
    // Dropped on return, which aborts every task in it.
    let mut background = tokio::task::JoinSet::new();
    events::listen(&mut background, state.clone());
    edge::forget_idle_callers(&mut background, state.clone());
    chunks::reclaim_blobs_periodically(&mut background, state.clone());
    let closing = state.clone();
    let shutdown = async move {
        shutdown.await;
        tracing::info!("stopping");
        closing.hub.stop();
    };
    edge::serve(listener, router(state), shutdown).await;
    tracing::info!("stopped");
    Ok(())
}

#[cfg(test)]
mod tests {
    use futures_util::poll;
    use sqlx::Connection;

    use super::*;

    /// A request can be dropped at any point, the moment its transaction
    /// opens included, and the next request gets the same connection.
    #[tokio::test]
    async fn a_begin_nobody_waited_for_leaves_no_transaction_behind() {
        testing::pool().await;
        let pool = pool(&testing::database_url(), 1).await.unwrap();
        let mut conn = pool.acquire().await.unwrap();
        {
            let mut begin = std::pin::pin!(conn.begin());
            assert!(poll!(begin.as_mut()).is_pending());
        }
        drop(conn);

        let mut conn = pool.acquire().await.unwrap();
        assert!(!in_transaction(&mut conn).await.unwrap());
    }
}
