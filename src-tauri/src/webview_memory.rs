//! Tell the webview when the app is off screen, and let it shrink.
//!
//! The app is built to live in the tray: closing the window hides it
//! rather than quitting (see the `CloseRequested` handler in `lib.rs`),
//! and `start in tray` is a supported launch mode.
//!
//! Two separate things have to happen for that to be cheap, and the app
//! was doing neither.
//!
//! **Visibility.** `Window::hide()` and minimising both hide the OS
//! window, but neither touches `ICoreWebView2Controller::IsVisible` --
//! wry only sets that from the webview-level show/hide, which nothing
//! here calls. So Chromium never learned the page was off screen:
//! measured with the window minimised, `document.visibilityState` stayed
//! `"visible"`. Timers kept their foreground rate, the compositor kept
//! working, and every page the memory trim below had just released was
//! faulted straight back in, so a tray-parked app climbed back to its
//! full resident size within the hour. Setting `IsVisible` is what makes
//! Chromium background the page properly, and it is also what makes
//! `visibilitychange` fire, which is what `$lib/editor/suspend-flush`
//! has always been waiting for to flush pending edits.
//!
//! **Memory level.** `ICoreWebView2_19::SetMemoryUsageTargetLevel` is
//! the switch Microsoft ships for a hidden webview: `LOW` lets it
//! release caches and decommit what it can, `NORMAL` restores ordinary
//! behaviour. Deferred by [`HIDE_GRACE`], because undoing it costs page
//! faults on the way back and a ten-second minimise should not pay them.
//!
//! **Unloading.** A webview hidden for [`UNLOAD_AFTER`] is saved and
//! destroyed outright (`worker_shutdown::unload_main_window`), because an
//! idle WebKitGTK page alone holds about 250 MB however little it shows. The
//! worker keeps syncing, and `tray::focus_main_window` builds the window
//! again. Only a window hidden to the tray counts: a minimised one keeps its
//! taskbar entry.
//!
//! The two knobs above are Windows-only and best-effort. `IsVisible` is on
//! the controller wry hands us; the memory level arrived in WebView2
//! runtime 1.0.1722.45, and on anything older that cast fails and only
//! the level is skipped.

use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::time::Duration;

use tauri::{Manager, Runtime, WebviewWindow};

#[cfg(target_os = "windows")]
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
};
#[cfg(target_os = "windows")]
use windows_core::Interface;

/// Label of the window this applies to. Popout note windows are
/// short-lived and always visible while they exist, so they are left
/// alone.
const MAIN: &str = "main";

/// What the webview should currently be told.
///
/// Three states rather than two because hiding happens in two steps: the
/// page is told immediately (cheap, instantly reversible), the memory is
/// released later (not free to undo -- see [`HIDE_GRACE`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Posture {
    /// On screen: visible, ordinary memory behaviour.
    Onscreen = 1,
    /// Off screen, recently: page backgrounded, memory untouched.
    Offscreen = 2,
    /// Off screen long enough to be worth reclaiming.
    Parked = 3,
}

/// How long the window has to stay out of sight before its memory is
/// released.
///
/// Dropping to LOW is not free to undo: WebView2 decommits pages, so the
/// first interactions after the window comes back fault them in again. For
/// a window parked in the tray all afternoon that is a good trade; for a
/// minimise-and-restore ten seconds later it is a pure loss, paid exactly
/// when the user is looking. The delay keeps the win and skips the churn.
const HIDE_GRACE: Duration = Duration::from_secs(20);

/// How long the window has to stay hidden before it is unloaded. Bringing
/// it back then costs a page load, which a short trip to the tray should not.
const UNLOAD_AFTER: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, PartialEq, Eq)]
struct VisibilityChange {
    generation: u64,
    posture: Posture,
    apply: bool,
    schedule_parking: bool,
}

/// The platform-independent visibility policy.
///
/// Tauri supplies window state and WebView2 applies the result. Keeping the
/// generation and deduplication here makes the restore-before-timeout race
/// testable without a real window or a 20-second sleep.
struct VisibilityPolicy {
    /// Last posture applied, as a [`Posture`] discriminant. Zero means no
    /// posture has been applied yet.
    applied: AtomicU8,
    /// Bumped on every visibility event so delayed parking can reject stale
    /// work after a restore or a newer hide event.
    generation: AtomicU64,
}

impl VisibilityPolicy {
    const fn new() -> Self {
        Self {
            applied: AtomicU8::new(0),
            generation: AtomicU64::new(0),
        }
    }

    fn visibility_changed(&self, out_of_sight: bool) -> VisibilityChange {
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let posture = if out_of_sight {
            Posture::Offscreen
        } else {
            Posture::Onscreen
        };

        VisibilityChange {
            generation,
            posture,
            apply: self.claim(posture),
            schedule_parking: out_of_sight,
        }
    }

    fn is_current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::Relaxed) == generation
    }

    fn parking_due(&self, generation: u64, out_of_sight: bool) -> Option<Posture> {
        if !out_of_sight || !self.is_current(generation) {
            return None;
        }
        self.claim(Posture::Parked).then_some(Posture::Parked)
    }

    fn claim(&self, posture: Posture) -> bool {
        let want = posture as u8;
        self.applied.swap(want, Ordering::Relaxed) != want
    }
}

static POLICY: VisibilityPolicy = VisibilityPolicy::new();

/// Is the window currently out of sight — hidden to the tray, or
/// minimised to the taskbar?
///
/// Split out from the FFI so the policy is readable (and so a query
/// that fails is treated as "visible", never as an excuse to throttle a
/// window the user is looking at).
fn is_out_of_sight_state(visible: Option<bool>, minimized: Option<bool>) -> bool {
    let visible = visible.unwrap_or(true);
    let minimized = minimized.unwrap_or(false);
    !visible || minimized
}

fn is_out_of_sight<R: Runtime>(window: &WebviewWindow<R>) -> bool {
    is_out_of_sight_state(window.is_visible().ok(), window.is_minimized().ok())
}

/// Put the webview into whatever posture the window's current visibility
/// calls for.
///
/// Showing, and backgrounding the page, take effect at once; only the
/// memory release is deferred by [`HIDE_GRACE`], so a brief minimise does
/// not cost a round of page faults on the way back.
///
/// Safe to call as often as you like — repeat calls for a level already
/// applied return without touching the webview, so callers do not have
/// to track edges themselves.
pub fn sync_to_visibility(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window(MAIN) else {
        return;
    };
    // Every call invalidates whatever parking was already scheduled. Both
    // foregrounding and backgrounding are immediate; only parking waits.
    let change = POLICY.visibility_changed(is_out_of_sight(&window));
    if change.apply {
        apply(&window, change.posture);
    }
    if !change.schedule_parking {
        return;
    }

    let generation = change.generation;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(HIDE_GRACE).await;
        // Shown again (or hidden again, which scheduled its own parking)
        // while we waited.
        if !POLICY.is_current(generation) {
            return;
        }
        let Some(window) = app.get_webview_window(MAIN) else {
            return;
        };
        if let Some(posture) = POLICY.parking_due(generation, is_out_of_sight(&window)) {
            apply(&window, posture);
        }
        drop(window);
        tokio::time::sleep(UNLOAD_AFTER - HIDE_GRACE).await;
        unload_if_still_hidden(&app, generation);
    });
}

/// A popout keeps a hidden main window loaded. Once the last one closes,
/// the main window gets a full [`UNLOAD_AFTER`] before it is unloaded.
pub fn popout_closed(app: &tauri::AppHandle) {
    let generation = POLICY.generation.load(Ordering::Relaxed);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(UNLOAD_AFTER).await;
        unload_if_still_hidden(&app, generation);
    });
}

fn unload_if_still_hidden(app: &tauri::AppHandle, generation: u64) {
    let hidden = app
        .get_webview_window(MAIN)
        .is_some_and(|window| window.is_visible().ok() == Some(false));
    if POLICY.is_current(generation) && hidden {
        crate::worker_shutdown::unload_main_window(app);
    }
}

/// Schedule a coalesced glibc heap trim after `delay` so freed startup or
/// large-query pages return to the OS instead of staying resident in arenas.
/// No-op on platforms without glibc `malloc_trim`.
pub fn trim_allocator_soon(delay: Duration) {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        static SCHEDULED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if SCHEDULED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(delay).await;
            SCHEDULED.store(false, Ordering::Release);
            // SAFETY: malloc_trim(0) only returns unused heap pages to the OS.
            unsafe { libc::malloc_trim(0) };
        });
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    let _ = delay;
}

/// The main window was just destroyed. Clear cached compiled plugin components
/// (without booting Wasmtime if unused) and hand freed glibc heap pages back,
/// since nothing is about to need them.
pub fn unloaded<R: Runtime>(app: &tauri::AppHandle<R>) {
    mindstream_plugin_runtime::wasm::WasmRuntime::clear_global_memory_cache();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            // WebKit lets go of the page over the next few event-loop turns.
            tokio::time::sleep(Duration::from_secs(5)).await;
            if app.get_webview_window(MAIN).is_none() {
                // SAFETY: malloc_trim only releases free memory.
                unsafe { libc::malloc_trim(0) };
            }
        });
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    let _ = app;
}

#[cfg(target_os = "windows")]
fn apply<R: Runtime>(window: &WebviewWindow<R>, posture: Posture) {
    let visible = matches!(posture, Posture::Onscreen);
    let level = if matches!(posture, Posture::Parked) {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
    } else {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
    };

    // `with_webview` hops to the main thread, so this returns before
    // anything is set. Nothing depends on the ordering: the only
    // observable effects are whether the page believes it is on screen
    // and how eagerly WebView2 releases caches.
    let result = window.with_webview(move |platform| {
        // SAFETY: `controller()` hands back a live COM pointer owned by
        // wry for the lifetime of the webview, and this closure runs on
        // the thread that owns it. Every call is checked; a runtime too
        // old to implement ICoreWebView2_19 fails that cast and only the
        // memory level is skipped.
        unsafe {
            let controller = platform.controller();

            // Visibility first, and never skipped on the way back: a
            // webview left invisible under a shown window is a blank
            // window, which is the one failure here a user would call a
            // bug rather than a regression.
            if let Err(err) = controller.SetIsVisible(visible) {
                log::debug!("[webview-memory] set visible={visible}: {err}");
            }

            let Ok(core) = controller.CoreWebView2() else {
                return;
            };
            let Ok(v19) = core.cast::<ICoreWebView2_19>() else {
                log::debug!("[webview-memory] runtime predates ICoreWebView2_19; skipping");
                return;
            };
            if let Err(err) = v19.SetMemoryUsageTargetLevel(level) {
                log::debug!("[webview-memory] set target level: {err}");
            }
        }
    });

    if let Err(err) = result {
        log::debug!("[webview-memory] with_webview: {err}");
    }
}

/// Non-Windows/non-Linux platforms have no equivalent knobs; WKWebView tracks
/// window visibility itself.
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn apply<R: Runtime>(_window: &WebviewWindow<R>, _posture: Posture) {}

/// Linux WebKitGTK tracks window visibility itself, so `Offscreen`/`Onscreen`
/// need no extra IPC. Once the window has stayed hidden past [`HIDE_GRACE`],
/// flush WebKit's in-memory decoded resource cache and hand freed glibc pages
/// back to the OS.
#[cfg(target_os = "linux")]
fn apply<R: Runtime>(window: &WebviewWindow<R>, posture: Posture) {
    if !matches!(posture, Posture::Parked) {
        return;
    }

    let result = window.with_webview(|platform| {
        use webkit2gtk::{WebContextExt, WebViewExt};
        if let Some(context) = platform.inner().context() {
            context.clear_cache();
        }
    });
    if let Err(err) = result {
        log::debug!("[webview-memory] linux park clear_cache: {err}");
    }

    #[cfg(target_env = "gnu")]
    // SAFETY: malloc_trim(0) only returns unused heap pages to the OS.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Network-process memory-pressure limit (MiB). `WebKitNetworkProcess` only
/// proxies local `tauri://`/`mindstream://` assets and small API calls, so a
/// 64 MiB soft ceiling triggers cache eviction well before buffers accumulate
/// while `kill_threshold = 0.0` guarantees WebKit never terminates it.
#[cfg(target_os = "linux")]
const LINUX_NETWORK_MEMORY_LIMIT_MIB: u32 = 64;

#[cfg(target_os = "linux")]
fn is_truthy_env(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|raw| {
        let s = raw.to_string_lossy();
        matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
    })
}

#[cfg(target_os = "linux")]
fn has_hardware_render_device(
    dri_dir: &std::path::Path,
    nvidia_ctl: &std::path::Path,
    force_software: Option<&std::ffi::OsStr>,
) -> bool {
    if is_truthy_env(force_software) {
        return false;
    }
    if nvidia_ctl.exists() {
        return true;
    }
    std::fs::read_dir(dri_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("renderD"))
        })
}

#[cfg(target_os = "linux")]
fn should_disable_dmabuf_renderer(
    existing_override: Option<&std::ffi::OsStr>,
    dri_dir: &std::path::Path,
    nvidia_ctl: &std::path::Path,
    force_software: Option<&std::ffi::OsStr>,
) -> bool {
    existing_override.is_none() && !has_hardware_render_device(dri_dir, nvidia_ctl, force_software)
}

/// Tune Linux WebKitGTK process environment before GTK/WebKit initializes.
///
/// Must run on the main thread at the start of `run()` before any threads or
/// webviews are created. On software-rendered hosts (VMs, headless sessions,
/// KMS-only displays without `/dev/dri/renderD*` or `/dev/nvidiactl`, or when
/// `LIBGL_ALWAYS_SOFTWARE` is set), WebKit's DMA-BUF renderer falls back to
/// Mesa `llvmpipe` and holds ~160–180 MB of extra compositor buffers. Setting
/// `WEBKIT_DISABLE_DMABUF_RENDERER=1` avoids that overhead while preserving
/// full GPU acceleration on hardware desktops and always respecting an
/// explicit user override.
#[cfg(target_os = "linux")]
pub fn configure_linux_process_env() {
    let existing = std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER");
    let force_software = std::env::var_os("LIBGL_ALWAYS_SOFTWARE");
    if should_disable_dmabuf_renderer(
        existing.as_deref(),
        std::path::Path::new("/dev/dri"),
        std::path::Path::new("/dev/nvidiactl"),
        force_software.as_deref(),
    ) {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq)]
enum MemoryPressureStep {
    MemoryLimit(u32),
    StrictThreshold(f64),
    ConservativeThreshold(f64),
    KillThreshold(f64),
    PollInterval(f64),
}

/// Ordered `WebKitMemoryPressureSettings` updates for `WebKitNetworkProcess`.
///
/// WebKitGTK defaults `strictThresholdFraction` to `0.5` and asserts
/// `conservative < strict` on every update, so raising strict to `0.75` must
/// precede setting conservative to `0.5`.
#[cfg(target_os = "linux")]
const LINUX_NETWORK_MEMORY_PRESSURE_STEPS: [MemoryPressureStep; 5] = [
    MemoryPressureStep::MemoryLimit(LINUX_NETWORK_MEMORY_LIMIT_MIB),
    MemoryPressureStep::StrictThreshold(0.75),
    MemoryPressureStep::ConservativeThreshold(0.5),
    MemoryPressureStep::KillThreshold(0.0),
    MemoryPressureStep::PollInterval(30.0),
];

/// Configure WebKitGTK's `WebKitNetworkProcess` memory pressure thresholds.
///
/// Must run on the GTK main thread in `.setup(...)` before the first webview
/// creates a `WebsiteDataManager`. `kill_threshold = 0.0` disables OOM-killing
/// so the policy only triggers conservative/strict cache reclamation.
#[cfg(target_os = "linux")]
pub fn configure_linux_network_memory_pressure() {
    let mut settings = webkit2gtk::MemoryPressureSettings::new();
    for step in LINUX_NETWORK_MEMORY_PRESSURE_STEPS {
        match step {
            MemoryPressureStep::MemoryLimit(mib) => settings.set_memory_limit(mib),
            MemoryPressureStep::StrictThreshold(v) => settings.set_strict_threshold(v),
            MemoryPressureStep::ConservativeThreshold(v) => settings.set_conservative_threshold(v),
            MemoryPressureStep::KillThreshold(v) => settings.set_kill_threshold(v),
            MemoryPressureStep::PollInterval(secs) => settings.set_poll_interval(secs),
        }
    }
    webkit2gtk::WebsiteDataManager::set_memory_pressure_settings(&mut settings);
}

/// Apply low-memory WebKitGTK settings to every webview (main window,
/// reloaded window, popouts).
///
/// Mindstream is a single-page desktop app serving local assets rather than a
/// multi-site web browser, so `CacheModel::DocumentViewer` and disabling the
/// Back/Forward page cache avoid holding multi-page WebCore caches in RAM.
#[cfg(target_os = "linux")]
pub fn linux_tuning_plugin<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("webview-memory-linux")
        .on_webview_ready(|webview| {
            let result = webview.with_webview(|platform| {
                use webkit2gtk::{CacheModel, SettingsExt, WebContextExt, WebViewExt};
                let inner = platform.inner();
                if let Some(context) = inner.context() {
                    context.set_cache_model(CacheModel::DocumentViewer);
                }
                if let Some(settings) = inner.settings() {
                    settings.set_enable_page_cache(false);
                }
            });
            if let Err(err) = result {
                log::debug!("[webview-memory] linux tuning failed: {err}");
            }
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_or_minimized_windows_are_out_of_sight() {
        assert!(is_out_of_sight_state(Some(false), Some(false)));
        assert!(is_out_of_sight_state(Some(true), Some(true)));
        assert!(is_out_of_sight_state(Some(false), Some(true)));
        assert!(!is_out_of_sight_state(Some(true), Some(false)));
    }

    #[test]
    fn failed_window_queries_do_not_throttle_a_visible_window() {
        assert!(!is_out_of_sight_state(None, None));
        assert!(!is_out_of_sight_state(None, Some(false)));
        assert!(!is_out_of_sight_state(Some(true), None));
    }

    #[test]
    fn visible_windows_apply_onscreen_without_scheduling_work() {
        let policy = VisibilityPolicy::new();

        assert_eq!(
            policy.visibility_changed(false),
            VisibilityChange {
                generation: 1,
                posture: Posture::Onscreen,
                apply: true,
                schedule_parking: false,
            }
        );
    }

    #[test]
    fn hidden_windows_apply_offscreen_and_schedule_parking() {
        let policy = VisibilityPolicy::new();

        assert_eq!(
            policy.visibility_changed(true),
            VisibilityChange {
                generation: 1,
                posture: Posture::Offscreen,
                apply: true,
                schedule_parking: true,
            }
        );
    }

    #[test]
    fn restoring_before_the_grace_period_cancels_parking() {
        let policy = VisibilityPolicy::new();
        let hidden = policy.visibility_changed(true);
        let restored = policy.visibility_changed(false);

        assert_eq!(restored.posture, Posture::Onscreen);
        assert!(restored.apply);
        assert!(!policy.is_current(hidden.generation));
        assert_eq!(policy.parking_due(hidden.generation, true), None);
    }

    #[test]
    fn the_latest_hidden_generation_parks_once() {
        let policy = VisibilityPolicy::new();
        let first = policy.visibility_changed(true);
        let latest = policy.visibility_changed(true);

        assert!(first.apply);
        assert!(!latest.apply, "offscreen was already applied");
        assert_eq!(policy.parking_due(first.generation, true), None);
        assert_eq!(
            policy.parking_due(latest.generation, true),
            Some(Posture::Parked)
        );
        assert_eq!(policy.parking_due(latest.generation, true), None);
    }

    #[test]
    fn a_window_that_is_visible_when_the_timer_fires_does_not_park() {
        let policy = VisibilityPolicy::new();
        let hidden = policy.visibility_changed(true);

        assert_eq!(policy.parking_due(hidden.generation, false), None);
    }

    #[test]
    fn restoring_a_parked_window_reapplies_the_onscreen_posture() {
        let policy = VisibilityPolicy::new();
        let hidden = policy.visibility_changed(true);
        assert_eq!(
            policy.parking_due(hidden.generation, true),
            Some(Posture::Parked)
        );

        let restored = policy.visibility_changed(false);
        assert_eq!(restored.posture, Posture::Onscreen);
        assert!(restored.apply);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dmabuf_renderer_disabled_only_when_software_and_unset() {
        let dir = tempfile::tempdir().unwrap();
        let dri = dir.path().join("dri");
        std::fs::create_dir_all(&dri).unwrap();
        let nvidia = dir.path().join("nvidiactl");

        // No renderD*, no nvidiactl, no user override -> disable DMA-BUF.
        assert!(should_disable_dmabuf_renderer(None, &dri, &nvidia, None));

        // Explicit user override is always respected.
        assert!(!should_disable_dmabuf_renderer(
            Some(std::ffi::OsStr::new("0")),
            &dri,
            &nvidia,
            None,
        ));

        // Hardware renderD128 node present -> keep GPU DMA-BUF enabled.
        std::fs::write(dri.join("renderD128"), b"").unwrap();
        assert!(!should_disable_dmabuf_renderer(None, &dri, &nvidia, None));

        // Forced software GL overrides detected hardware render node.
        assert!(should_disable_dmabuf_renderer(
            None,
            &dri,
            &nvidia,
            Some(std::ffi::OsStr::new("1")),
        ));

        // Proprietary NVIDIA device node without renderD* -> keep enabled.
        std::fs::remove_file(dri.join("renderD128")).unwrap();
        std::fs::write(&nvidia, b"").unwrap();
        assert!(!should_disable_dmabuf_renderer(None, &dri, &nvidia, None));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_network_memory_pressure_steps_keep_conservative_below_strict() {
        // Mirror WebKitGTK's WebKitMemoryPressureSettings defaults and runtime
        // g_return_if_fail assertions without requiring GTK main-thread init.
        let mut memory_limit = 0_u32;
        let mut conservative = 0.33_f64;
        let mut strict = 0.5_f64;
        let mut kill = 0.0_f64;
        let mut poll_interval = 30.0_f64;

        for step in LINUX_NETWORK_MEMORY_PRESSURE_STEPS {
            match step {
                MemoryPressureStep::MemoryLimit(mib) => memory_limit = mib,
                MemoryPressureStep::StrictThreshold(v) => {
                    assert!(
                        v > conservative && v < 1.0,
                        "strict threshold {v} must exceed conservative {conservative}"
                    );
                    strict = v;
                }
                MemoryPressureStep::ConservativeThreshold(v) => {
                    assert!(
                        v > 0.0 && v < strict,
                        "conservative threshold {v} must be strictly below strict {strict}"
                    );
                    conservative = v;
                }
                MemoryPressureStep::KillThreshold(v) => kill = v,
                MemoryPressureStep::PollInterval(secs) => poll_interval = secs,
            }
        }

        assert_eq!(memory_limit, LINUX_NETWORK_MEMORY_LIMIT_MIB);
        assert_eq!(strict, 0.75);
        assert_eq!(conservative, 0.5);
        assert_eq!(kill, 0.0);
        assert_eq!(poll_interval, 30.0);
    }
}
