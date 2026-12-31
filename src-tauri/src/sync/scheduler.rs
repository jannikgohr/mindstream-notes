//! Periodic sync scheduler — Rust-side tokio loop that replaces the
//! `setTimeout` self-rescheduler that used to live in `+layout.svelte`.
//!
//! Why move it: the JS timer pauses if the event loop gets blocked
//! (long Crepe operation, complex drawing paint) and is subject to
//! background-throttling rules on mobile webviews. A Rust task ticks
//! on its own thread regardless of what JS is doing, gives us a
//! single schedule per process even with multiple windows, and lets
//! us log slip / latency in one place.
//!
//! The schedule is JS-driven via `set_sync_schedule({ enabled, seconds, live })`
//! — the settings UI calls it whenever `account.syncEnabled` /
//! `account.syncInterval` change. Initial values land via the same
//! command at app start (the JS `$effect` fires once with the
//! restored localStorage values).
//!
//! With the setting "Live" a change made here does not wait for the tick,
//! see [`SETTLE`]. The other devices hear of it through the server's change
//! feed ([`super::feed`]) as soon as it is sent.
//!
//! Coalescing with manual `sync_now`: both the scheduler and the
//! Tauri command acquire `in_flight` before running, so a user-clicked
//! sync that lands while a scheduler tick is mid-flight just waits a
//! moment for the running one to finish. There's no need to "share"
//! the in-flight task — the second sync runs immediately after, and
//! Etebase stoken-paged pulls are cheap when nothing changed.

use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use etebase::Stop;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{watch, Mutex, MutexGuard, Notify};
use tokio::time::Instant;

use crate::app_events::AppEvent;
use crate::auth;
use crate::db::{Db, UNSENT_CHANGE};
use crate::error::{AppResult, CommandError, CommandErrorCode, CommandResult};
use crate::vault_jobs::{Job, Jobs};

use super::feed::FeedLink;
use super::{server, sync_once, Running};

/// Default tick interval (seconds) before the JS side hydrates the
/// schedule from settings. 30s matches the previous JS `'live'`
/// default — short enough to feel fresh, long enough to not hammer
/// the server during the brief startup window.
const DEFAULT_INTERVAL_SECS: u64 = 30;

/// With the setting "Live", a change made here goes up once no other has
/// followed it for this long,
const SETTLE: Duration = Duration::from_secs(2);
/// or once it has waited this long, when they go on. Also how long after one
/// sync for a change the next one comes at the earliest: what this costs the
/// server and a phone's battery is set here.
const CHANGES_GAP: Duration = Duration::from_secs(10);

/// Polling cadence used when sync is disabled — we still wake every
/// few seconds to notice if the user just enabled it. Cheap.
const DISABLED_POLL_SECS: u64 = 5;

pub struct SyncScheduler {
    enabled: AtomicBool,
    interval_secs: AtomicU64,
    /// Whether a change made here is sent ahead of schedule, see [`SETTLE`].
    live: AtomicBool,
    /// Serialises sync attempts. Acquired both by the scheduler tick
    /// and by `sync_now` so the two can't run concurrently and
    /// double-push the same rows or compete for the etebase
    /// stoken.
    in_flight: Mutex<()>,
    /// What ended the last sync that a close stopped, see [`Self::run_alone`].
    stopped: std::sync::Mutex<Stop>,
    /// Wakes the loop for a sync ahead of schedule. A request that arrives
    /// while a sync is running is kept, so what changed mid-sync is fetched
    /// by the one that follows. Any number of requests in that time make
    /// one sync, not one each.
    wake: Notify,
    /// Whether the last sync reached the server. While it did not, or none
    /// has run yet, a sync starts with the quick reachability probe.
    server_reached: AtomicBool,
    /// Whether the last sync got everything through. After one that did not,
    /// changes wait for the tick: the server may be away or full.
    all_sent: AtomicBool,
    /// The app left the screen and may be stopped soon, so the next sync for
    /// a change does not wait. One such sync, or a return, ends it.
    leaving: watch::Sender<bool>,
    pub(super) feed: FeedLink,
}

impl SyncScheduler {
    pub fn new() -> Self {
        Self {
            // Start disabled. The JS settings effect fires once on
            // mount and pushes the restored preference; starting
            // enabled would race against that and could fire a sync
            // before the user even sees the app.
            enabled: AtomicBool::new(false),
            interval_secs: AtomicU64::new(DEFAULT_INTERVAL_SECS),
            live: AtomicBool::new(false),
            in_flight: Mutex::new(()),
            stopped: Default::default(),
            wake: Notify::new(),
            server_reached: AtomicBool::new(false),
            all_sent: AtomicBool::new(false),
            leaving: watch::Sender::new(false),
            feed: FeedLink::new(|| chrono::Utc::now().timestamp_millis()),
        }
    }

    /// Whether the last sync reached the server, see
    /// [`super::preflight_reachable`].
    pub(crate) fn server_reached(&self) -> bool {
        self.server_reached.load(Ordering::Relaxed)
    }

    pub(crate) fn set_server_reached(&self, reached: bool) {
        if !self.server_reached.swap(reached, Ordering::Relaxed) && reached {
            self.feed.server_is_back();
        }
    }

    pub(crate) fn set_all_sent(&self, all_sent: bool) {
        self.all_sent.store(all_sent, Ordering::Relaxed);
    }

    /// Whether changes made here are sent ahead of the tick for now.
    fn sends_changes(&self) -> bool {
        self.live.load(Ordering::Relaxed) && self.all_sent.load(Ordering::Relaxed)
    }

    /// Whether the user has scheduled sync on.
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Ask for a sync now instead of at the next tick. Does nothing while
    /// scheduled sync is off: the user turned it off.
    pub fn request_sync(&self) {
        self.wake.notify_one();
    }

    /// Resolves at `tick`, or sooner when a sync was asked for or when
    /// `changes` are due. `true` is for changes.
    async fn next_sync(&self, tick: Instant, changes: Option<&LocalChanges>) -> bool {
        let due = async {
            match changes {
                Some(changes) => {
                    changes.due(self.leaving.subscribe()).await;
                    self.leaving.send_replace(false);
                }
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = tokio::time::sleep_until(tick) => false,
            _ = self.wake.notified() => false,
            _ = due => true,
        }
    }

    /// Acquire the sync-in-flight lock, for what no sync may run beside.
    /// That includes the last request of a sync that a close stopped: a new
    /// note it still uploads would go up a second time.
    pub async fn acquire_in_flight(&self) -> MutexGuard<'_, ()> {
        let guard = self.in_flight.lock().await;
        let stopped = self.last_stopped().clone();
        let _ = tokio::task::spawn_blocking(move || stopped.wait_for_requests()).await;
        guard
    }

    fn last_stopped(&self) -> std::sync::MutexGuard<'_, Stop> {
        self.stopped.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Run `sync` while no other runs, as a job of the vault. The scheduler
    /// tick and the `sync_now` command both go through here.
    ///
    /// A close of the vault does not wait for the server: it ends the
    /// requests of `sync`, which then stops as if the connection were lost.
    /// If the close is cancelled, `sync` runs again, and only the result of
    /// a run that was not stopped is returned. In between nothing is held,
    /// since a job that waits for the lock would keep the close waiting.
    pub(super) async fn run_alone<T, F>(
        &self,
        jobs: &Jobs,
        mut sync: impl FnMut(Job, Stop) -> F,
    ) -> AppResult<T>
    where
        F: Future<Output = T>,
    {
        let mut paused = jobs.paused();
        loop {
            // The sender lives in `jobs`, so neither wait can fail.
            let _ = paused.wait_for(|paused| !paused).await;
            let _alone = tokio::select! {
                alone = self.acquire_in_flight() => alone,
                _ = paused.changed() => continue,
            };
            let job = match jobs.enter() {
                Ok(job) => job,
                Err(_) if paused.has_changed().unwrap_or(false) => continue,
                Err(err) => return Err(err),
            };
            let stop = Stop::default();
            let mut running = std::pin::pin!(sync(job, stop.clone()));
            tokio::select! {
                biased;
                result = &mut running => return Ok(result),
                _ = paused.wait_for(|paused| *paused) => {}
            }
            stop.stop();
            *self.last_stopped() = stop;
            running.await;
            log::info!("[sync] stopped, the vault is closing");
        }
    }
}

/// The changes made here, and when the next sync for them may start.
struct LocalChanges {
    made: &'static Notify,
    not_before: Instant,
}

impl LocalChanges {
    /// Resolves when a change should go up. One made before this was called
    /// and not waited for since counts from now.
    async fn due(&self, mut leaving: watch::Receiver<bool>) {
        self.made.notified().await;
        tokio::select! {
            _ = self.settled() => {}
            _ = leaving.wait_for(|leaving| *leaving) => {}
        }
    }

    async fn settled(&self) {
        let first = Instant::now();
        loop {
            let settled = (Instant::now() + SETTLE).min(first + CHANGES_GAP);
            tokio::select! {
                _ = tokio::time::sleep_until(settled.max(self.not_before)) => return,
                _ = self.made.notified() => {}
            }
        }
    }
}

impl Default for SyncScheduler {
    fn default() -> Self {
        Self::new()
    }
}

/// Spawn the periodic loop. Called once during `setup`. The loop runs
/// for the lifetime of the app — Tauri tears the runtime down on exit
/// which drops the task; any in-progress sync is interrupted, which
/// is safe (etebase calls are transactional).
pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut changes = LocalChanges {
            made: &UNSENT_CHANGE,
            not_before: Instant::now(),
        };
        let mut for_changes = false;
        loop {
            let scheduler = app.state::<SyncScheduler>();
            let enabled = scheduler.enabled.load(Ordering::Relaxed);
            let interval = scheduler.interval_secs.load(Ordering::Relaxed).max(1);

            if !enabled {
                tokio::time::sleep(Duration::from_secs(DISABLED_POLL_SECS)).await;
                continue;
            }

            if let Err(err) = tick(&app).await {
                log::warn!("[sync-scheduler] tick failed: {err}");
                announce_failed(&app, &err);
            }
            if for_changes {
                changes.not_before = Instant::now() + CHANGES_GAP;
            }

            let next_tick = Instant::now() + Duration::from_secs(interval);
            loop {
                let listen = scheduler.sends_changes().then_some(&changes);
                for_changes = scheduler.next_sync(next_tick, listen).await;
                // A sync that ran since may have sent them, or failed to.
                if !for_changes || changes_to_send(&app).await {
                    break;
                }
            }
        }
    });
}

/// Whether the sync itself told the UI why it stopped, see
/// [`super::run_session`].
fn already_announced(err: &CommandError) -> bool {
    matches!(
        err.reason.as_deref(),
        Some(
            server::REASON_SERVER_TOO_OLD
                | server::REASON_SERVER_TOO_NEW
                | etebase::refusal::SESSION_ENDED
        )
    )
}

/// Tell the UI that a sync nobody was waiting for failed. A sync the user
/// asked for answers them itself.
fn announce_failed(app: &AppHandle, err: &CommandError) {
    if already_announced(err) {
        return;
    }
    let event_name = AppEvent::SyncFailed.as_str();
    if let Err(e) = app.emit(event_name, err) {
        log::warn!("[sync-scheduler] failed to emit {event_name}: {e}");
    }
}

async fn changes_to_send(app: &AppHandle) -> bool {
    let scheduler = app.state::<SyncScheduler>();
    drop(scheduler.acquire_in_flight().await);
    if !scheduler.sends_changes() {
        return false;
    }
    let app = app.clone();
    // Not on the read connection: a change is heard before its transaction
    // ends, and this one waits for the end.
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Db>()
            .with_conn(|conn| Ok(super::anything_to_send(conn)?))
    })
    .await
    .is_ok_and(|found| found.unwrap_or(false))
}

/// One sync on schedule. The UI hears the same events as from `sync_now`.
async fn tick(app: &AppHandle) -> CommandResult<()> {
    let running = Running::default();
    app.state::<SyncScheduler>()
        .run_alone(&app.state::<Jobs>(), |job, stop| {
            scheduled(app, &running, job, stop)
        })
        .await?
}

async fn scheduled(app: &AppHandle, running: &Running, job: Job, stop: Stop) -> CommandResult<()> {
    // An import holds the database's write lock until it ends. The next tick
    // syncs what it brought in.
    if app
        .try_state::<crate::import::ImportState>()
        .is_some_and(|import| import.is_running())
    {
        return Ok(());
    }
    // Signed out is an ordinary resting state — a local-only vault never
    // has a session — not a failure worth logging every cycle. The JS side
    // gates the schedule on the session too, but this is the authoritative
    // check: a sign-out races the settings effect, and `enabled` is
    // process-wide state that outlives any one window.
    //
    // Checked ahead of the reachability probe so a signed-out install
    // isn't pinging the server on every tick for a sync it can't run.
    //
    // The UI hears of it all the same: it may still show a session whose
    // secret is gone from the keyring, and wait for this sync.
    running.start(app);
    if !auth::has_session(app) {
        return Ok(());
    }
    // A server that is away is no failure of the tick: the UI has been told,
    // and the next tick asks with the quick probe.
    sync_once(app, running, job, stop).await.map(drop)
}

// ---------- Tauri commands ----------

#[tauri::command]
pub fn set_sync_schedule(
    scheduler: State<'_, SyncScheduler>,
    enabled: bool,
    interval_secs: u64,
    live: bool,
) -> CommandResult<()> {
    apply_sync_schedule(&scheduler, enabled, interval_secs, live)
}

/// The user is back at one of the windows, or the network is back. The page
/// says so, see `src/lib/sync/user-return.ts`.
#[tauri::command]
pub fn sync_on_return(scheduler: State<'_, SyncScheduler>) {
    scheduler.leaving.send_replace(false);
    scheduler.feed.user_is_back();
}

/// The app or its window left the screen, and the editors have saved.
#[tauri::command]
pub fn sync_on_leave(scheduler: State<'_, SyncScheduler>) {
    scheduler.leaving.send_replace(true);
}

fn apply_sync_schedule(
    scheduler: &SyncScheduler,
    enabled: bool,
    interval_secs: u64,
    live: bool,
) -> CommandResult<()> {
    let interval = validate_sync_schedule(enabled, interval_secs)?;
    let was_enabled = scheduler.enabled.swap(enabled, Ordering::Relaxed);
    let mut changed = scheduler.live.swap(live, Ordering::Relaxed) != live;
    if let Some(interval_secs) = interval {
        changed |= scheduler
            .interval_secs
            .swap(interval_secs, Ordering::Relaxed)
            != interval_secs;
    }
    // The wait that runs keeps to the old schedule: end it.
    if was_enabled && enabled && changed {
        scheduler.request_sync();
    }
    Ok(())
}

fn validate_sync_schedule(enabled: bool, interval_secs: u64) -> CommandResult<Option<u64>> {
    if enabled && interval_secs == 0 {
        return Err(CommandError::new(
            CommandErrorCode::InvalidArgument,
            "enabled sync schedule requires a positive interval",
        ));
    }
    Ok((interval_secs > 0).then_some(interval_secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_sync_schedule_updates_enabled_state_and_interval() {
        let scheduler = SyncScheduler::new();

        apply_sync_schedule(&scheduler, true, 120, false).unwrap();

        assert!(scheduler.enabled.load(Ordering::Relaxed));
        assert_eq!(scheduler.interval_secs.load(Ordering::Relaxed), 120);
    }

    #[test]
    fn disabled_zero_interval_preserves_previous_interval() {
        let scheduler = SyncScheduler::new();
        apply_sync_schedule(&scheduler, true, 300, false).unwrap();

        apply_sync_schedule(&scheduler, false, 0, false).unwrap();

        assert!(!scheduler.enabled.load(Ordering::Relaxed));
        assert_eq!(scheduler.interval_secs.load(Ordering::Relaxed), 300);
    }

    const HOUR: Duration = Duration::from_secs(3600);

    #[tokio::test(start_paused = true)]
    async fn sync_asked_for_does_not_wait_for_the_tick() {
        let scheduler = SyncScheduler::new();

        // Nothing asked: the tick takes its full time.
        let started = Instant::now();
        assert!(!scheduler.next_sync(started + HOUR, None).await);
        assert_eq!(started.elapsed(), HOUR);

        // Asked while nothing was waiting, as when a sync is running: kept
        // for the next wait, however many times it was asked.
        scheduler.request_sync();
        scheduler.request_sync();
        let started = Instant::now();
        assert!(!scheduler.next_sync(started + HOUR, None).await);
        assert_eq!(started.elapsed(), Duration::ZERO);
        // And spent by it.
        scheduler.next_sync(started + HOUR, None).await;
        assert_eq!(started.elapsed(), HOUR);
    }

    #[tokio::test(start_paused = true)]
    async fn a_schedule_picked_during_a_wait_starts_at_once() {
        let scheduler = SyncScheduler::new();
        apply_sync_schedule(&scheduler, true, 900, false).unwrap();
        let started = Instant::now();
        // The page sends it again now and then. That is no change.
        apply_sync_schedule(&scheduler, true, 900, false).unwrap();
        scheduler.next_sync(started + HOUR, None).await;
        assert_eq!(started.elapsed(), HOUR);

        let started = Instant::now();
        apply_sync_schedule(&scheduler, true, 30, true).unwrap();
        scheduler.next_sync(started + HOUR, None).await;
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    fn changes() -> LocalChanges {
        LocalChanges {
            made: Box::leak(Box::default()),
            not_before: Instant::now(),
        }
    }

    /// Changes every second for `secs` seconds, while the scheduler waits.
    /// When it woke, and whether for the changes.
    async fn wakes_after(secs: u64, changes: &LocalChanges) -> (Duration, bool) {
        let scheduler = SyncScheduler::new();
        let started = Instant::now();
        let made = changes.made;
        let typing = async {
            for _ in 0..secs {
                made.notify_one();
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            std::future::pending::<()>().await;
        };
        tokio::select! {
            woke = scheduler.next_sync(started + HOUR, Some(changes)) => (started.elapsed(), woke),
            _ = typing => unreachable!(),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_is_sent_once_the_user_pauses() {
        assert_eq!(wakes_after(1, &changes()).await, (SETTLE, true));
        let after_four = Duration::from_secs(3) + SETTLE;
        assert_eq!(wakes_after(4, &changes()).await, (after_four, true));
    }

    #[tokio::test(start_paused = true)]
    async fn changes_that_go_on_are_sent_now_and_then() {
        let mut changes = changes();
        assert_eq!(wakes_after(60, &changes).await, (CHANGES_GAP, true));
        // The next one keeps its distance to that sync, also for one change.
        changes.not_before = Instant::now() + CHANGES_GAP;
        assert_eq!(wakes_after(1, &changes).await, (CHANGES_GAP, true));
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_waits_for_the_tick_unless_changes_are_sent() {
        let scheduler = SyncScheduler::new();
        let started = Instant::now();
        assert_eq!(wakes_after(0, &changes()).await, (HOUR, false));

        let changes = changes();
        changes.made.notify_one();
        let tick = Instant::now() + HOUR;
        assert!(!scheduler.next_sync(tick, None).await);
        assert_eq!(started.elapsed(), HOUR * 2);
        // It is not lost: the next wait that listens hears of it.
        let started = Instant::now();
        assert!(scheduler.next_sync(started + HOUR, Some(&changes)).await);
        assert_eq!(started.elapsed(), SETTLE);
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_does_not_wait_when_the_app_leaves_the_screen() {
        let scheduler = SyncScheduler::new();
        let mut changes = changes();
        changes.not_before = Instant::now() + CHANGES_GAP;
        let started = Instant::now();
        let leave = async {
            changes.made.notify_one();
            tokio::time::sleep(Duration::from_secs(1)).await;
            scheduler.leaving.send_replace(true);
        };
        let (for_changes, ()) =
            tokio::join!(scheduler.next_sync(started + HOUR, Some(&changes)), leave);
        assert!(for_changes);
        assert_eq!(started.elapsed(), Duration::from_secs(1));

        // That was the one sync for it.
        let started = Instant::now();
        changes.not_before = started + CHANGES_GAP;
        changes.made.notify_one();
        assert!(scheduler.next_sync(started + HOUR, Some(&changes)).await);
        assert_eq!(started.elapsed(), CHANGES_GAP);

        // With nothing to send, leaving makes no sync.
        scheduler.leaving.send_replace(true);
        let started = Instant::now();
        assert!(!scheduler.next_sync(started + HOUR, Some(&changes)).await);
        assert_eq!(started.elapsed(), HOUR);
    }

    #[test]
    fn only_failures_nobody_told_the_ui_of_are_announced() {
        for reason in [
            "server_protocol_too_old",
            "server_protocol_too_new",
            etebase::refusal::SESSION_ENDED,
        ] {
            assert!(already_announced(&CommandError::refused(reason, "")));
        }
        assert!(!already_announced(&CommandError::refused(
            "server_failed",
            ""
        )));
        assert!(!already_announced(&"not signed in".into()));
    }

    #[test]
    fn enabled_zero_interval_is_rejected_without_mutating_state() {
        let scheduler = SyncScheduler::new();

        let err = apply_sync_schedule(&scheduler, true, 0, false).unwrap_err();

        assert_eq!(err.code, CommandErrorCode::InvalidArgument);
        assert!(!scheduler.enabled.load(Ordering::Relaxed));
        assert_eq!(
            scheduler.interval_secs.load(Ordering::Relaxed),
            DEFAULT_INTERVAL_SECS
        );
    }
}
