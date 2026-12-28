//! The change feed: a socket on which the server says "sync now".
//!
//! Without it a device learns of a change made elsewhere at its next
//! scheduled sync. With it the server says so at once, and this module turns
//! that into the sync the scheduler would have run anyway, only sooner. The
//! feed carries no data, so a missed message costs time and never
//! correctness, and the schedule stays as the fallback.
//!
//! The socket is opened here, on the Rust side, because it is opened with
//! the session token. The WebView never sees it.

use std::future::Future;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use etebase::FeedEndpoint;
use futures_util::StreamExt;
use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Notify;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::AUTHORIZATION;
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::{Error as SocketError, Message};

use crate::auth;

use super::catch_blocking_panic;
use super::scheduler::SyncScheduler;

/// How often to look again while there is nothing to listen for: signed
/// out, or scheduled sync turned off.
const IDLE_POLL: Duration = Duration::from_secs(5);
const RETRY_INITIAL: Duration = Duration::from_secs(2);
/// A server without a feed, or one that is down, is asked again this often
/// at most.
const RETRY_MAX: Duration = Duration::from_secs(300);
/// The server pings every 30 seconds. Silence for this long means the
/// connection is dead, whatever the socket says.
const SILENCE_LIMIT: Duration = Duration::from_secs(90);
/// The same when the user comes back to the app: a socket that missed one
/// ping is not trusted any longer.
const SILENCE_LIMIT_ON_RETURN: Duration = Duration::from_secs(35);
/// How long after one attempt a return, or a server that is back, may start
/// the next.
const RETRY_GAP: Duration = Duration::from_secs(10);
/// A sync the user came back for waits for the connection this long.
const CONNECT_LIMIT: Duration = Duration::from_secs(10);
/// The newest feed protocol this client understands.
const FEED_PROTOCOL: u32 = 1;
/// The code the server closes a socket with when its session has ended.
const CLOSE_SESSION_ENDED: u16 = 4401;

/// What the server says on the feed. Its first message carries only the
/// protocol level, every later one only the two flags.
#[derive(Deserialize, Debug, Default, PartialEq, Eq)]
pub(super) struct FeedMessage {
    #[serde(default)]
    pub(super) protocol: Option<u32>,
    /// A collection the account belongs to changed, or it gained or lost one.
    #[serde(default)]
    pub(super) changed: bool,
    /// An invitation to or from the account appeared or went away.
    #[serde(default)]
    pub(super) invitations: bool,
}

impl FeedMessage {
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        rmp_serde::from_slice(bytes).ok()
    }

    /// Either kind of news is fetched by a sync.
    pub(super) fn worth_a_sync(&self) -> bool {
        self.changed || self.invitations
    }
}

/// How long to wait before connecting again after `failures` attempts in a
/// row that never got as far as listening.
pub(super) fn retry_delay(failures: u32) -> Duration {
    RETRY_INITIAL
        .saturating_mul(2u32.saturating_pow(failures.min(16)))
        .min(RETRY_MAX)
}

/// What the feed is doing, for those who want it to connect again sooner.
pub struct FeedLink {
    state: Mutex<State>,
    /// Sent only while the feed listens or waits, and moves it to
    /// [`Stage::Connecting`]. So no second one arrives before it connects.
    again: Notify,
    wall_clock: Box<dyn Fn() -> i64 + Send + Sync>,
}

struct State {
    stage: Stage,
    /// When the server was last heard, or an attempt to connect began. By
    /// the wall clock in ms: the others stand still while the machine sleeps.
    last_sign: i64,
    /// The user came back, and no sync has been asked for since.
    returned: bool,
    /// When one was asked for that no feed came with.
    last_answer: i64,
    /// The server was found to be back while an attempt was under way.
    server_back: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Signed out, or scheduled sync turned off.
    Idle,
    Connecting,
    Listening,
    /// Between two attempts.
    Waiting,
}

impl FeedLink {
    pub(super) fn new(wall_clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        Self {
            state: Mutex::new(State {
                stage: Stage::Idle,
                last_sign: 0,
                returned: false,
                last_answer: 0,
                server_back: false,
            }),
            again: Notify::new(),
            wall_clock: Box::new(wall_clock),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Also long when the clock was set back in between.
    fn since(&self, then: i64) -> Duration {
        Duration::from_millis((self.wall_clock)().abs_diff(then))
    }

    /// The user is in front of the app again, or the network is back. A
    /// socket that still works would have told of any news. Any other is
    /// replaced, and a sync follows, see [`keep_listening`].
    pub(super) fn user_is_back(&self) {
        let mut state = self.state();
        // The same return, told by another window, or one right after it.
        if self.since(state.last_answer) < RETRY_GAP {
            return;
        }
        match state.stage {
            Stage::Idle => return,
            Stage::Connecting => {}
            Stage::Listening if self.since(state.last_sign) <= SILENCE_LIMIT_ON_RETURN => return,
            Stage::Listening | Stage::Waiting => {
                state.stage = Stage::Connecting;
                self.again.notify_one();
            }
        }
        state.returned = true;
    }

    /// A sync reached the server again. The next attempt may be minutes off.
    pub(super) fn server_is_back(&self) {
        let mut state = self.state();
        match state.stage {
            Stage::Waiting => {
                state.stage = Stage::Connecting;
                self.again.notify_one();
            }
            Stage::Connecting => state.server_back = true,
            Stage::Idle | Stage::Listening => {}
        }
    }

    /// Whether a return still waits for a sync, which the caller asks for.
    fn answer_return(&self) -> bool {
        let mut state = self.state();
        if state.returned {
            state.last_answer = (self.wall_clock)();
        }
        std::mem::take(&mut state.returned)
    }

    fn enter(&self, stage: Stage) {
        let mut state = self.state();
        state.stage = stage;
        state.server_back = false;
        if stage != Stage::Idle {
            state.last_sign = (self.wall_clock)();
        }
        if matches!(stage, Stage::Listening | Stage::Idle) {
            state.returned = false;
        }
    }

    /// Connected. The caller asks for a sync.
    pub(super) fn listening(&self) {
        self.enter(Stage::Listening);
    }

    pub(super) fn heard(&self) {
        self.state().last_sign = (self.wall_clock)();
    }

    async fn wait(&self, delay: Duration) {
        {
            let mut state = self.state();
            if state.returned || state.server_back {
                self.again.notify_one();
            } else {
                state.stage = Stage::Waiting;
            }
        }
        let asked = async {
            self.again.notified().await;
            let since = self.since(self.state().last_sign);
            tokio::time::sleep(RETRY_GAP.saturating_sub(since)).await;
        };
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = asked => {}
        }
    }
}

/// Listen for as long as the app runs. Called once during `setup`.
pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let scheduler = app.state::<SyncScheduler>();
        keep_listening(
            &scheduler.feed,
            || scheduler.is_enabled() && auth::has_session(&app),
            || listen(&app, &scheduler.feed),
            || scheduler.request_sync(),
        )
        .await
    });
}

/// `listen` again whenever it ends. It calls [`FeedLink::listening`] once it
/// is connected, and `Err` means it never got that far.
pub(super) async fn keep_listening<L: Future<Output = Result<(), String>>>(
    link: &FeedLink,
    makes_sense: impl Fn() -> bool,
    listen: impl Fn() -> L,
    request_sync: impl Fn(),
) {
    let mut failures = 0u32;
    loop {
        if !makes_sense() {
            failures = 0;
            link.enter(Stage::Idle);
            tokio::time::sleep(IDLE_POLL).await;
            continue;
        }
        link.enter(Stage::Connecting);
        // One that came as the wait ended by itself is spent.
        tokio::select! {
            biased;
            _ = link.again.notified() => {}
            _ = std::future::ready(()) => {}
        }
        let ended = tokio::select! {
            ended = listen() => ended,
            _ = link.again.notified() => continue,
        };
        match ended {
            // It was connected, and now is not. Try again soon.
            Ok(()) => failures = 0,
            Err(err) => {
                // Usually the server being unreachable, which the sync
                // itself reports to the user. Not worth more than this.
                log::debug!("[feed] not connected: {err}");
                failures = failures.saturating_add(1);
                // The user came back for a sync, with or without a feed.
                if link.answer_return() {
                    request_sync();
                }
            }
        }
        link.wait(retry_delay(failures)).await;
    }
}

async fn endpoint(app: &AppHandle) -> Result<Option<FeedEndpoint>, String> {
    let app = app.clone();
    // Restoring the session reads the keyring and constructs the etebase
    // client, both blocking.
    tauri::async_runtime::spawn_blocking(move || {
        catch_blocking_panic("feed", || {
            let Some(account) =
                auth::try_restore(&app).map_err(|e| format!("restore session: {e}"))?
            else {
                return Ok(None);
            };
            account
                .mindstream()
                .feed_endpoint()
                .map(Some)
                .map_err(|e| format!("feed endpoint: {e}"))
        })
    })
    .await
    .map_err(|e| format!("feed task: {e}"))?
}

/// Tell the UI that the invitations waiting for this account may have
/// changed, so it lists them again.
fn announce_invitations(app: &AppHandle) {
    let event = crate::app_events::AppEvent::InvitationsChanged.as_str();
    if let Err(err) = app.emit(event, ()) {
        log::warn!("[feed] failed to emit {event}: {err}");
    }
}

/// Connect and pass on what the server says until the connection ends.
/// `Err` means it never got as far as listening.
async fn listen(app: &AppHandle, link: &FeedLink) -> Result<(), String> {
    let Some(endpoint) = endpoint(app).await? else {
        return Ok(());
    };
    let mut request = endpoint
        .url()
        .into_client_request()
        .map_err(|e| format!("feed address: {e}"))?;
    request.headers_mut().insert(
        AUTHORIZATION,
        endpoint
            .authorization()
            .parse()
            .map_err(|_| "session token is not a valid header".to_string())?,
    );
    let scheduler = app.state::<SyncScheduler>();
    let connecting = tokio_tungstenite::connect_async(request);
    let connected = tokio::time::timeout(CONNECT_LIMIT, connecting)
        .await
        .map_err(|_| "connect: no answer".to_string())?;
    let mut socket = match connected {
        Ok((socket, _)) => socket,
        Err(SocketError::Http(response)) if response.status() == StatusCode::UNAUTHORIZED => {
            // The server no longer knows this session. A sync finds out
            // the same and signs the device out, which is not this
            // module's call to make.
            link.answer_return();
            scheduler.request_sync();
            return Err("the server refused the session".to_string());
        }
        Err(e) => return Err(format!("connect: {e}")),
    };
    log::info!("[feed] listening");
    link.listening();

    // Whatever changed while nobody was listening. A sync fetches what
    // changed in the collections. An invitation that arrived in that time
    // is in none of them, and no later message will mention it, so the
    // notifications are told to list the invitations again as well.
    scheduler.request_sync();
    announce_invitations(app);

    loop {
        let message = match tokio::time::timeout(SILENCE_LIMIT, socket.next()).await {
            Err(_) => {
                log::info!("[feed] the server went quiet; connecting again");
                return Ok(());
            }
            Ok(None) | Ok(Some(Err(_))) => return Ok(()),
            Ok(Some(Ok(message))) => message,
        };
        link.heard();
        match message {
            Message::Binary(bytes) => {
                let Some(news) = FeedMessage::decode(&bytes) else {
                    continue;
                };
                if news.protocol.is_some_and(|level| level > FEED_PROTOCOL) {
                    log::warn!(
                        "[feed] the server speaks a newer feed protocol than this app knows"
                    );
                }
                if news.invitations {
                    // Nothing to sync for an invitation that waits. The
                    // notifications list them again.
                    announce_invitations(app);
                }
                if news.worth_a_sync() {
                    log::debug!(
                        "[feed] news (changed={}, invitations={}); syncing now",
                        news.changed,
                        news.invitations
                    );
                    scheduler.request_sync();
                }
            }
            Message::Close(frame) => {
                if frame.is_some_and(|frame| u16::from(frame.code) == CLOSE_SESSION_ENDED) {
                    // Signed out from another device, most likely. Let a
                    // sync confirm it and sign this device out.
                    scheduler.request_sync();
                }
                return Ok(());
            }
            // Pings are answered by the library. They are also what brings
            // the loop round to the check below at least every half minute.
            _ => {}
        }
        // Signed out, or sync turned off, while connected.
        if !scheduler.is_enabled() || !auth::has_session(app) {
            return Ok(());
        }
    }
}
