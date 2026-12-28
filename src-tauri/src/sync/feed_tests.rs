//! What the change feed listener makes of the server's messages.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio::time::Instant;

use super::feed::{keep_listening, retry_delay, FeedLink, FeedMessage};

#[derive(Serialize)]
struct Hello {
    protocol: u32,
}

#[derive(Serialize)]
struct News {
    changed: bool,
    invitations: bool,
}

fn encoded<T: Serialize>(message: &T) -> Vec<u8> {
    // Named fields, as the server sends them.
    rmp_serde::to_vec_named(message).unwrap()
}

#[test]
fn greeting_is_not_news() {
    let hello = FeedMessage::decode(&encoded(&Hello { protocol: 1 })).unwrap();
    assert_eq!(hello.protocol, Some(1));
    assert!(!hello.worth_a_sync());
}

#[test]
fn either_kind_of_news_is_worth_a_sync() {
    let news = |changed, invitations| {
        FeedMessage::decode(&encoded(&News {
            changed,
            invitations,
        }))
        .unwrap()
    };
    assert!(news(true, false).worth_a_sync());
    assert!(news(false, true).worth_a_sync());
    assert!(news(true, true).worth_a_sync());
    // The server does not send this, but it would mean nothing to do.
    assert!(!news(false, false).worth_a_sync());
    assert_eq!(news(true, false).protocol, None);
}

/// A later server may say more. What this app does not know it ignores.
#[test]
fn unknown_fields_are_ignored_and_garbage_is_dropped() {
    #[derive(Serialize)]
    struct Newer {
        changed: bool,
        invitations: bool,
        collections: Vec<String>,
    }
    let newer = FeedMessage::decode(&encoded(&Newer {
        changed: true,
        invitations: false,
        collections: vec!["abc".into()],
    }))
    .unwrap();
    assert!(newer.worth_a_sync());

    assert_eq!(FeedMessage::decode(b"not msgpack at all"), None);
    assert_eq!(FeedMessage::decode(&[]), None);
}

#[test]
fn reconnecting_backs_off_and_stops_growing() {
    // After a connection that worked, try again soon.
    assert_eq!(retry_delay(0), Duration::from_secs(2));
    assert_eq!(retry_delay(1), Duration::from_secs(4));
    assert_eq!(retry_delay(3), Duration::from_secs(16));
    // A server without a feed is asked every five minutes, not for ever
    // less often and not in a tight loop.
    assert_eq!(retry_delay(8), Duration::from_secs(300));
    assert_eq!(retry_delay(u32::MAX), Duration::from_secs(300));
    let delays: Vec<Duration> = (0..12).map(retry_delay).collect();
    assert!(delays.windows(2).all(|pair| pair[0] <= pair[1]));
}

/// How the server answers an attempt to connect.
#[derive(Clone, Copy)]
enum Server {
    Refuses,
    /// Ten seconds of nothing.
    Hangs,
    /// After this long.
    Accepts(Duration),
    /// And closes the socket again.
    Drops,
}

/// A feed on paused time against a made-up server that pings while it is
/// there, with a wall clock that can be moved.
struct Feed {
    link: FeedLink,
    skew: Arc<AtomicI64>,
    started: Instant,
    on: Cell<bool>,
    server: Cell<Server>,
    pings: Cell<bool>,
    attempts: RefCell<Vec<u64>>,
    syncs: Cell<u32>,
}

impl Feed {
    fn new(server: Server) -> Self {
        let (started, skew) = (Instant::now(), Arc::new(AtomicI64::new(10_000_000)));
        let moved = skew.clone();
        Self {
            link: FeedLink::new(move || {
                started.elapsed().as_millis() as i64 + moved.load(Ordering::Relaxed)
            }),
            skew,
            started,
            on: Cell::new(true),
            server: Cell::new(server),
            pings: Cell::new(true),
            attempts: RefCell::default(),
            syncs: Cell::new(0),
        }
    }

    async fn listen(&self) -> Result<(), String> {
        self.attempts
            .borrow_mut()
            .push(self.started.elapsed().as_secs());
        match self.server.get() {
            Server::Refuses => return Err("refused".into()),
            Server::Hangs => {
                secs(10).await;
                return Err("no answer".into());
            }
            Server::Accepts(after) => tokio::time::sleep(after).await,
            Server::Drops => {}
        }
        self.link.listening();
        self.request_sync();
        if matches!(self.server.get(), Server::Drops) {
            return Ok(());
        }
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            if self.pings.get() {
                self.link.heard();
            }
        }
    }

    fn request_sync(&self) {
        self.syncs.set(self.syncs.get() + 1);
    }

    /// Runs the feed while `user` does something. Then counts from zero.
    async fn during(&self, user: impl std::future::Future<Output = ()>) {
        let feed = keep_listening(
            &self.link,
            || self.on.get(),
            || self.listen(),
            || self.request_sync(),
        );
        tokio::select! {
            () = feed => unreachable!(),
            () = user => {}
        }
    }

    fn reset(&self) {
        self.attempts.borrow_mut().clear();
        self.syncs.set(0);
    }

    fn seen(&self) -> (usize, u32) {
        (self.attempts.borrow().len(), self.syncs.get())
    }
}

const AT_ONCE: Server = Server::Accepts(Duration::ZERO);

async fn secs(secs: u64) {
    tokio::time::sleep(Duration::from_secs(secs)).await;
}

#[tokio::test(start_paused = true)]
async fn a_return_asks_nothing_of_a_feed_that_works() {
    let feed = Feed::new(AT_ONCE);
    feed.during(async {
        secs(1).await;
        feed.reset();
        // An hour of switching windows.
        for _ in 0..180 {
            feed.link.user_is_back();
            secs(20).await;
        }
        assert_eq!(feed.seen(), (0, 0));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_return_after_a_sleep_makes_one_connection_and_one_sync() {
    let feed = Feed::new(Server::Accepts(Duration::from_secs(3)));
    feed.during(async {
        secs(5).await;
        // Asleep for ten minutes: only the wall clock went on.
        feed.skew.fetch_add(600_000, Ordering::Relaxed);
        feed.reset();
        // Two windows, and again while the connection is being set up.
        feed.link.user_is_back();
        feed.link.user_is_back();
        secs(1).await;
        feed.link.user_is_back();
        secs(10).await;
        feed.link.user_is_back();
        assert_eq!(feed.seen(), (1, 1));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_clock_that_was_moved_costs_one_connection() {
    for moved in [-86_400_000, 86_400_000] {
        let feed = Feed::new(AT_ONCE);
        feed.during(async {
            secs(1).await;
            feed.reset();
            feed.skew.fetch_add(moved, Ordering::Relaxed);
            for _ in 0..60 {
                feed.link.user_is_back();
                secs(1).await;
            }
            assert_eq!(feed.seen(), (1, 1));
        })
        .await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_return_without_a_feed_still_syncs() {
    let feed = Feed::new(Server::Refuses);
    feed.during(async {
        // The next attempt of its own is minutes away.
        secs(200).await;
        feed.reset();
        feed.link.user_is_back();
        secs(1).await;
        assert_eq!(feed.seen(), (1, 1));
        // The second window says the same a little later.
        feed.link.user_is_back();
        secs(30).await;
        assert_eq!(feed.seen(), (1, 1));
        feed.reset();
        // However often they come back.
        for _ in 0..600 {
            feed.link.user_is_back();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(feed.seen(), (6, 6));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_server_that_is_back_ends_the_wait() {
    let feed = Feed::new(Server::Refuses);
    feed.during(async {
        secs(200).await;
        feed.reset();
        feed.server.set(AT_ONCE);
        feed.link.server_is_back();
        secs(1).await;
        assert_eq!(feed.seen(), (1, 1));
        feed.link.server_is_back();
        secs(1).await;
        assert_eq!(feed.seen(), (1, 1));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_server_that_is_back_during_an_attempt_gets_another() {
    let feed = Feed::new(Server::Hangs);
    feed.during(async {
        // The attempts begin at 0, 14, 32 and 58 s, then at 100 s.
        secs(60).await;
        feed.reset();
        feed.link.server_is_back();
        feed.server.set(AT_ONCE);
        secs(9).await;
        assert_eq!(feed.seen(), (1, 1));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn attempts_stay_bounded_when_the_server_comes_and_goes() {
    for (server, most) in [(Server::Refuses, 6), (Server::Drops, 30)] {
        let feed = Feed::new(server);
        feed.during(async {
            secs(600).await;
            feed.reset();
            for _ in 0..600 {
                feed.link.user_is_back();
                feed.link.server_is_back();
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let (attempts, _) = feed.seen();
            assert!(attempts <= most + 1, "{attempts} attempts in a minute");
        })
        .await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_return_does_nothing_while_sync_is_off_or_signed_out() {
    let feed = Feed::new(AT_ONCE);
    feed.on.set(false);
    feed.during(async {
        for _ in 0..60 {
            feed.link.user_is_back();
            secs(1).await;
        }
        assert_eq!(feed.seen(), (0, 0));
        // Turned on, it connects once and does not start over.
        feed.on.set(true);
        secs(60).await;
        assert_eq!(feed.seen(), (1, 1));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_feed_that_missed_a_ping_is_replaced_on_return() {
    let feed = Feed::new(AT_ONCE);
    feed.during(async {
        secs(31).await;
        feed.pings.set(false);
        feed.reset();
        secs(33).await;
        feed.link.user_is_back();
        secs(1).await;
        assert_eq!(feed.seen(), (0, 0));
        secs(2).await;
        feed.link.user_is_back();
        secs(1).await;
        assert_eq!(feed.seen(), (1, 1));
    })
    .await;
}
