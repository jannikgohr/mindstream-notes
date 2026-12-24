<script lang="ts">
  import DemoBanner from '$lib/browser/DemoBanner.svelte';
  import UnsupportedBrowser from '$lib/browser/UnsupportedBrowser.svelte';
  import { tree } from '$lib/stores/tree.svelte';
  import { onMount, untrack } from 'svelte';
  import { ModeWatcher, mode } from 'mode-watcher';
  import { isTauri } from '$lib/api/core';
  import {
    getSettingValue,
    isModified,
    setSettingValue,
    settings
  } from '$lib/settings/store.svelte';
  import { authSession, serverTypeForSession } from '$lib/api/auth.svelte';
  import { prefersReducedMotion } from '$lib/reduce-motion.svelte';
  import { isMobile } from '$lib/platform';
  import {
    applyThemeAppearance,
    resolvedPreset
  } from '$lib/settings/theme-presets';
  import {
    themeCatalog,
    refreshThemePresets
  } from '$lib/settings/theme.svelte';
  import { listen, TauriEventName } from '$lib/api/events';
  import { applyEditorTypography } from '$lib/settings/appearance';
  import { setNativeHotkeyDisplays } from '$lib/api/hotkeys';
  import { setTrashRetention, sweepTrashRetention } from '$lib/api/data';
  import { setSyncSchedule } from '$lib/api/sync';
  import LazyRootSingletons from '$lib/components/LazyRootSingletons.svelte';
  import ImportProgressOverlay from '$lib/components/ImportProgressOverlay.svelte';
  import { installImportActivityBridge } from '$lib/storage/import-activity-bridge';
  import { installOpenedInviteLinkBridge } from '$lib/sharing/opened-links';
  import DiagnosticPopover from '$lib/components/note-editor/DiagnosticPopover.svelte';
  import {
    HOTKEY_COMMANDS,
    isGlobalShortcutCommand
  } from '$lib/hotkeys/catalogue';
  import { commandAvailability } from '$lib/hotkeys/bus.svelte';
  import {
    getBinding,
    hydrateBindingsFromSettings
  } from '$lib/hotkeys/store.svelte';
  import { initHotkeys } from '$lib/hotkeys/manager.svelte';
  import { watchGlobalShortcutOwnership } from '$lib/hotkeys/global-ownership.svelte';
  import {
    displayBinding,
    globalShortcutAccelerator,
    tauriAccelerator
  } from '$lib/hotkeys/format';
  import {
    syncGlobalShortcuts,
    teardownGlobalShortcuts
  } from '$lib/hotkeys/global.svelte';
  import { initNativeMenuCommands } from '$lib/native-menu.svelte';
  import {
    loadProfilesAtStartup,
    profilesState
  } from '$lib/stores/profiles.svelte';
  import { installWorkerCloseBridge } from '$lib/vaults/close-bridge';
  import { retainUndoWhileHidden } from '$lib/editor/retained-undo';
  import { installSyncStatusBridge } from '$lib/notifications/sync-status';
  import { installReplacedNotesBridge } from '$lib/sync/replaced-notes';
  import { installSyncTreeRefreshBridge } from '$lib/sync/tree-refresh-bridge';
  import { installQuarantineBridge } from '$lib/sync/quarantine.svelte';
  import { loadPlugins, watchPluginChanges } from '$lib/plugins/load';
  import { installPluginSettingsBridge } from '$lib/plugins/settings-bridge';
  import { startPickerSettingPruning } from '$lib/settings/pickers.svelte';
  import { keepVaultSummary } from '$lib/vaults/summary.svelte';
  import { mayPurgeTrash } from '$lib/browser/trash-notice.svelte';
  import { canWriteStorage } from '$lib/storage/vault-access.svelte';
  import { startSpellcheckSettingsWatcher } from '$lib/diagnostics/editor-diagnostics.svelte';
  import { loadCustomDictionary } from '$lib/diagnostics/custom-dictionary.svelte';
  import { syncPluginTextCheckers } from '$lib/diagnostics/plugin-checkers.svelte';

  let { children } = $props();

  // Defer background IPCs and non-essential listeners until the file tree has
  // painted its first frame (or onboarding takes over, which has no file tree)
  // so startup does not contend on the webview main thread, SQLite lock, or
  // root lock. Tests run immediately.
  let backgroundReady = $state(import.meta.env.MODE === 'test');

  $effect(() => {
    if (backgroundReady || (!tree.ready && !commandAvailability.onboarding)) {
      return;
    }
    // Hidden windows (e.g. Windows autostart into the tray) pause
    // requestAnimationFrame, so release immediately when hidden — or if the
    // document becomes hidden while waiting for the first paint.
    if (typeof document !== 'undefined' && document.hidden) {
      backgroundReady = true;
      return;
    }
    let cancelled = false;
    let raf2 = 0;
    const finish = () => {
      if (cancelled) return;
      cancelled = true;
      cancelAnimationFrame(raf1);
      cancelAnimationFrame(raf2);
      document.removeEventListener('visibilitychange', onVisibilityChange);
      backgroundReady = true;
    };
    const onVisibilityChange = () => {
      if (document.hidden) finish();
    };
    document.addEventListener('visibilitychange', onVisibilityChange);
    const raf1 = requestAnimationFrame(() => {
      raf2 = requestAnimationFrame(finish);
    });
    return () => {
      cancelled = true;
      cancelAnimationFrame(raf1);
      cancelAnimationFrame(raf2);
      document.removeEventListener('visibilitychange', onVisibilityChange);
    };
  });

  onMount(installWorkerCloseBridge);
  onMount(retainUndoWhileHidden);

  // Document initialization and cross-window refresh replace the snapshot.
  // Hydration also renames legacy keys, so keep those mutations untracked.
  $effect(() => {
    settings.values;
    untrack(hydrateBindingsFromSettings);
  });

  const TEXT_FIELD =
    'textarea, input:not([type="checkbox"], [type="radio"], [type="range"], [type="color"], [type="file"])';

  function isTextField(target: EventTarget | null): boolean {
    return (
      target instanceof HTMLElement &&
      (target.isContentEditable || target.matches(TEXT_FIELD))
    );
  }

  // Suppress the webview's default right-click menu in production builds.
  // We have our own context menus (file tree); the webview's default just
  // shows debug entries like "Inspect Element" / "Reload" that aren't part
  // of the product UX. Stays enabled in dev so DevTools remain reachable.
  //
  // Mobile is exempt: there is no right-click there, and the event that
  // reaches this listener is the long-press that opens the webview's
  // text-selection menu (cut / copy / paste). Cancelling it leaves a
  // selection the user cannot act on.
  //
  // In a web build, text fields keep the browser's menu: it carries the
  // browser's spelling suggestions (see `usesBrowserSpellcheck`).
  onMount(() => {
    if (!import.meta.env.PROD || isMobile()) return;
    const browserMenuInFields = !isTauri();
    const block = (e: Event) => {
      if (browserMenuInFields && isTextField(e.target)) return;
      // Custom menus call preventDefault() + stopPropagation() before this
      // listener runs, so they're already absent from the event stream.
      // Anything that bubbles up here is an unhandled right-click — kill it.
      e.preventDefault();
    };
    window.addEventListener('contextmenu', block);
    return () => window.removeEventListener('contextmenu', block);
  });

  // Keep plugin-contributed checkers in step with the plugin registry:
  // enabling, disabling or removing a plugin changes who has an opinion
  // about text that is already on screen.
  $effect(() => {
    syncPluginTextCheckers();
  });

  // Install the global hotkey dispatcher once. Idempotent — the manager
  // guards against double-init internally, so this stays safe if the
  // root layout ever remounts (HMR, route swap). Returned teardown only
  // matters in tests; we drop it intentionally here.
  onMount(() => {
    void loadProfilesAtStartup();
    initHotkeys();
    initNativeMenuCommands();
    const teardownImportActivity = installImportActivityBridge();
    // Scheduled syncs run in Rust and only announce themselves through
    // `sync-completed`; cross-window edits emit `note-summary-changed`.
    // Register immediately so events arriving right after the initial tree
    // read cannot be missed.
    const teardownTreeRefresh = installSyncTreeRefreshBridge();
    // A note the sync kept as a copy: open tabs carry on in the copy.
    const teardownReplacedNotes = installReplacedNotesBridge();
    // Route plugin-contributed settings through the core store + i18n before
    // any plugin loads. Pure JS wiring, no backend IPC.
    installPluginSettingsBridge();
    // Clear any folder or note picker setting whose target gets deleted.
    const stopPickerPruning = startPickerSettingPruning();
    const stopVaultSummary = keepVaultSummary();
    const blockTouchZoom = (event: WheelEvent) => {
      if (!event.ctrlKey) return;
      event.preventDefault();
    };
    window.addEventListener('wheel', blockTouchZoom, { passive: false });
    return () => {
      window.removeEventListener('wheel', blockTouchZoom);
      stopPickerPruning();
      stopVaultSummary();
      teardownImportActivity();
      teardownTreeRefresh();
      teardownReplacedNotes();
    };
  });

  // Non-critical startup bridges and backend syncs: run once the first frame
  // of the file tree has painted (or once onboarding mounts, which has no
  // file tree).
  $effect(() => {
    if (!backgroundReady) return;
    return untrack(() => {
      // Mirror the personal dictionary into memory before the first note is
      // checked; the spellcheck provider consults it synchronously for every
      // token, so it cannot fetch on demand.
      void loadCustomDictionary();
      const stopShortcutOwnership = watchGlobalShortcutOwnership();
      // Discover + register plugins from disk (backend) or the bundled fallback
      // (browser). Isolated per-plugin so a broken manifest is a recorded load
      // error, not a startup crash. Fire-and-forget — the registry is reactive.
      const stopPluginChanges = watchPluginChanges();
      void loadPlugins();
      // Reload the dictionary configuration and re-check every open surface
      // when the spellcheck settings change. App-wide rather than per editor,
      // so one language change is one reload and one re-check.
      const stopSpellcheckWatch = startSpellcheckSettingsWatcher();
      // Surface a notification when Rust reports the sync server is
      // unreachable (and clear it on the next successful sync).
      const teardownSyncStatus = installSyncStatusBridge();
      // Items a sync could not read: the file tree's marks and the notice.
      const teardownQuarantine = installQuarantineBridge();
      // An invite link clicked outside the app, now or to start it.
      const teardownOpenedLinks = installOpenedInviteLinkBridge();
      // Catalog changes invalidate every worker and popout without changing the
      // selected ID when a user preset has been removed or cannot be loaded.
      const refresh = () => {
        void refreshThemePresets();
      };
      refresh();
      window.addEventListener('focus', refresh);
      window.addEventListener('theme-presets-changed', refresh);
      const unlistenTheme = listen(TauriEventName.UiSettingsChanged, refresh);
      return () => {
        stopShortcutOwnership();
        teardownSyncStatus();
        teardownQuarantine();
        teardownOpenedLinks();
        void teardownGlobalShortcuts();
        stopPluginChanges();
        stopSpellcheckWatch();
        window.removeEventListener('focus', refresh);
        window.removeEventListener('theme-presets-changed', refresh);
        void unlistenTheme.then((dispose) => dispose());
      };
    });
  });

  // Periodic sync runs in a Rust tokio task — see
  // src-tauri/src/sync/scheduler.rs. This effect just forwards the
  // settings UI choice into that task via `set_sync_schedule`.
  // Schema options are live | 1m | 5m | 15m | manual; we map them
  // to a tick-cadence in seconds. `manual` flips the scheduler to
  // disabled.
  //
  // The Rust scheduler was previously a JS `setTimeout` self-
  // rescheduler here, which paused if the event loop got blocked
  // (long Crepe operation, complex drawing-canvas paint) and was subject
  // to background-throttling on mobile webviews. Owning the tick
  // in Rust makes the cadence reliable.
  const INTERVAL_SECS: Record<string, number> = {
    live: 30,
    '1m': 60,
    '5m': 300,
    '15m': 900
  };

  // Repair account.serverType from the live Etebase session. That setting is
  // vault-scoped in web storage, which can be lost (cleared cache, a fresh
  // WebView profile) while the on-disk session survives. When that happens the
  // account panel falls back to its "local-only" default — hiding the signed-in
  // card + Sync and, because the server-type radios lock while signed in,
  // leaving no way back. The session's resolved server_url is the source of
  // truth, so restore the type from it whenever a session exists but the setting
  // has decayed to local-only. Gated on profilesState.loaded so the vault-scoped
  // settings are already bound to the right key before we write.
  $effect(() => {
    const session = authSession.current;
    if (!session || !profilesState.loaded) return;
    if (getSettingValue('account.serverType') !== 'local-only') return;
    void setSettingValue('account.serverType', serverTypeForSession(session));
  });

  // Native startup injects the root appearance before paint. Keep it until
  // settings are ready, then apply the selected preset's tokens.
  $effect(() => {
    if (isTauri() && !profilesState.loaded) return;
    const preset = resolvedPreset(
      themeCatalog.presets,
      getSettingValue('appearance.preset')
    );
    applyThemeAppearance(
      preset,
      $mode === 'dark' ||
        (!$mode && document.documentElement.classList.contains('dark')),
      getSettingValue('appearance.uiFontSize')
    );
  });

  // Appearance → editor body text size + line height. Written to CSS vars
  // that app.css applies to the ProseMirror content. Line height is left
  // unset (→ Crepe's native 1.5) until the user actually picks a value, so
  // the default look is unchanged; font size is safe to apply always
  // because its default (16px) equals Crepe's own paragraph size.
  $effect(() => {
    const lineHeight = isModified('appearance.lineHeight')
      ? getSettingValue('appearance.lineHeight')
      : null;
    applyEditorTypography(
      getSettingValue('appearance.editorFontSize'),
      lineHeight
    );
  });

  // Mirror the resolved reduce-motion preference onto
  // `html.reduce-motion` so any animation in the app can opt out with a
  // simple `.reduce-motion &` CSS selector — same shape as the dark-mode
  // plumbing in app.html. `prefersReducedMotion()` folds the OS-level
  // `prefers-reduced-motion` media query into the tri-state app setting,
  // so this class is the only motion gate CSS needs to look at.
  $effect(() => {
    if (typeof document === 'undefined') return;
    document.documentElement.classList.toggle(
      'reduce-motion',
      prefersReducedMotion()
    );
  });

  $effect(() => {
    if (!backgroundReady) return;
    const globalShortcutsEnabled =
      getSettingValue('hotkeys.globalShortcuts') === true;
    const displays = HOTKEY_COMMANDS.map((cmd) => {
      const binding = getBinding(cmd.id);
      const accelerator =
        globalShortcutsEnabled || !isGlobalShortcutCommand(cmd)
          ? tauriAccelerator(binding)
          : null;
      return {
        commandId: cmd.id,
        display: displayBinding(binding) || null,
        accelerator
      };
    });
    void setNativeHotkeyDisplays(displays);
    // Only the OS-shortcut-compatible accelerator form goes to
    // syncGlobalShortcuts — `globalShortcutAccelerator` returns null
    // when the user's chord uses a key the plugin can't dispatch (any
    // non-ASCII character, plus a handful of less common physical
    // keys). The HotkeysPanel blocks save for those, so this branch
    // mostly handles legacy bindings stored before the validation
    // existed; we silently skip them rather than handing the plugin
    // a chord that would register but never fire.
    const globalRegistrations = globalShortcutsEnabled
      ? HOTKEY_COMMANDS.filter(isGlobalShortcutCommand).map((cmd) => ({
          commandId: cmd.id,
          accelerator: globalShortcutAccelerator(getBinding(cmd.id))
        }))
      : [];
    void syncGlobalShortcuts(globalRegistrations).catch((err) => {
      // Surfacing this so a bad accelerator (e.g. a legacy binding
      // stored before validation) shows up in the dev console instead
      // of silently leaving every global shortcut unregistered.
      console.error('[hotkeys] syncGlobalShortcuts threw', err);
    });
  });

  // Trash retention sweep. The Rust scheduler runs the actual purge
  // (see src-tauri/src/data.rs). This effect mirrors the
  // `set_sync_schedule` pattern above: translate the user's settings
  // choice ("forever" / "7" / "30" / "90") into a day count and push
  // it to the scheduler.
  //
  // We also fire a one-shot `sweepTrashRetention` whenever the value
  // changes, so the first sweep doesn't have to wait up to an hour
  // for the scheduler tick. The scheduler keeps running it on its
  // own cadence after that. A browser tab has no scheduler, so it
  // repeats the sweep itself while it is open.
  const RETENTION_DAYS: Record<string, number> = {
    '7': 7,
    '30': 30,
    '90': 90,
    forever: 0
  };
  $effect(() => {
    // Onboarding is ready before the vault is, and a sweep would open it.
    if (!backgroundReady || !canWriteStorage()) return;
    const choice =
      (getSettingValue('data.trashRetentionDays') as string | undefined) ??
      '30';
    const days = RETENTION_DAYS[choice] ?? 0;
    void setTrashRetention(days);
    const mayPurge = async () => isTauri() || mayPurgeTrash(days);
    const sweep = () =>
      mayPurge()
        .then((may) => (may ? sweepTrashRetention(days) : 0))
        .then(async (purged) => {
          // If the sweep actually removed anything, the in-memory tree
          // store is stale. The hourly scheduler tick can't see the
          // store, so reload from here — cheap when nothing changed.
          if (purged > 0) {
            const { refreshTree } = await import('$lib/stores/tree-refresh');
            await refreshTree();
          }
        })
        .catch((err) => {
          // Surface but don't block render — a failed sweep doesn't
          // break anything user-visible, but worth knowing in dev tools.
          console.warn('[trash-retention] sweep failed', err);
        });
    void sweep();
    if (isTauri() || days === 0) return;
    const timer = setInterval(sweep, 60 * 60_000);
    return () => clearInterval(timer);
  });

  $effect(() => {
    if (!backgroundReady) return;
    const interval =
      (getSettingValue('account.syncInterval') as string | undefined) ?? 'live';
    // `manual` => scheduler disabled. `account.syncEnabled` false
    // also disables the loop. Either way we still send the
    // current interval so flipping enabled back on later picks up
    // the right cadence immediately.
    //
    // A live session is a precondition: signed out there's nothing to sync
    // with, and leaving the loop enabled just means the Rust tick gives up
    // ("not signed in") on every cycle. Reading authSession here re-runs
    // the effect on login/logout, so the schedule tracks the session. It
    // stays null until the first refreshAuthSession() resolves, which also
    // keeps us from enabling the loop before we know the session state.
    const signedIn = authSession.current !== null;
    const enabled =
      signedIn &&
      getSettingValue('account.syncEnabled') === true &&
      interval !== 'manual';
    const seconds = INTERVAL_SECS[interval] ?? 60;
    // No-op fallback when running outside Tauri (browser dev mode) is handled
    // inside the typed API wrapper.
    void setSyncSchedule({ enabled, intervalSecs: seconds });
  });
</script>

<ModeWatcher defaultMode="system" />

<div
  class="flex h-full w-full flex-col overflow-hidden bg-background text-foreground"
>
  {#if tree.unsupported}
    <UnsupportedBrowser />
  {:else}
    <DemoBanner />
    <div class="min-h-0 flex-1 overflow-hidden">{@render children()}</div>
  {/if}
</div>

<!-- Lazy singleton host: imports each dialog/search component only when
     its tiny queue/open-state store says it is actually needed. -->
<!--
  Spelling suggestions. Mounted ONCE here rather than inside NoteEditor:
  the popover's state is a module singleton, and the desktop layout mounts a
  NoteEditor per dockview panel. One instance per open note meant every note
  rendered its own copy of the same menu, and each copy's dismiss handler
  treated clicks inside the others as "outside" — closing the menu on
  pointerdown, before the click that would have applied anything.
-->
<DiagnosticPopover />

<LazyRootSingletons />
<ImportProgressOverlay />
