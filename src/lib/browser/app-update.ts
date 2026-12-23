import { base } from '$app/paths';
import { dev, version } from '$app/environment';
import { isTauri } from '$lib/api/core';
import { importActivity } from '$lib/storage/import-activity.svelte';
import { roomsSettled } from '$lib/sync/room-socket';
import { sessionHeldByTab } from './tab-session';
import { browserEditsSettled } from './recovery';
import { browserStorageIdle, browserVaultOpenSettled } from './vault';
import { browserPickerReason } from './vaults';
import { waitForPrewarmedOwnership } from './worker-prewarm';
import { startupShellReady } from '$lib/startup-ready';

/*
 * Registers the service worker and applies a new version to a running tab.
 * The policy is in docs/internal/browser-support.md#offline-loading-and-updates.
 */

const CHECK_EVERY_MS = 60 * 60_000;
const CHECK_ON_RETURN_AFTER_MS = 10 * 60_000;
const UNATTENDED_MS = 30 * 60_000;
// Editors buffer a moment before the journal sees an edit: the drawing bridge
// writes scene edits at most every 180 ms, and a hidden tab's timers run late.
const HIDDEN_FOR_MS = 10_000;
const RETRY_MS = 5_000;
const ANSWER_WITHIN_MS = 5_000;
const RELOADED_FOR = 'mindstream:app-update:reloaded-for';

let lastCheck = 0;
let lastInput = Date.now();
let hiddenAt = document.hidden ? Date.now() : undefined;
let waiting: ReturnType<typeof setInterval> | undefined;

/** Starts in a production browser build, never in the app, `pnpm dev` or the
 * Pages demo, which ships no service worker. */
export function startAppUpdates(): void {
  if (
    dev ||
    isTauri() ||
    import.meta.env.VITE_BROWSER_DEMO === '1' ||
    !('serviceWorker' in navigator)
  )
    return;
  document.addEventListener('visibilitychange', () => {
    hiddenAt = document.hidden ? Date.now() : undefined;
  });
  void register().catch((error) =>
    console.warn('[app-update] service worker unavailable', error)
  );
}

async function register(): Promise<void> {
  // A first install downloads the whole app. Started with the page, it would
  // share the network with the storage engine and initial shell chunks the
  // page is waiting for.
  await waitForPrewarmedOwnership();
  if (!(await browserPickerReason())) {
    await browserVaultOpenSettled();
    await startupShellReady();
  }
  const registration = await navigator.serviceWorker.register(
    `${base}/service-worker.js`,
    { scope: `${base}/` }
  );
  const check = () => {
    lastCheck = Date.now();
    registration.update().catch(() => {
      /* Offline. The next check tries again. */
    });
  };
  setInterval(check, CHECK_EVERY_MS);
  document.addEventListener('visibilitychange', () => {
    if (
      document.visibilityState === 'visible' &&
      Date.now() - lastCheck > CHECK_ON_RETURN_AFTER_MS
    )
      check();
  });
  for (const type of ['pointerdown', 'keydown', 'wheel', 'touchstart'])
    window.addEventListener(type, () => (lastInput = Date.now()), {
      capture: true,
      passive: true
    });
  navigator.serviceWorker.addEventListener(
    'controllerchange',
    () => void compareVersions()
  );
  await compareVersions();
}

function controllerVersion(): Promise<string | undefined> {
  const controller = navigator.serviceWorker.controller;
  if (!controller) return Promise.resolve(undefined);
  return new Promise((resolve) => {
    const channel = new MessageChannel();
    const timer = setTimeout(() => resolve(undefined), ANSWER_WITHIN_MS);
    channel.port1.onmessage = (event: MessageEvent<{ version?: string }>) => {
      clearTimeout(timer);
      resolve(event.data?.version);
    };
    controller.postMessage({ type: 'version' }, [channel.port2]);
  });
}

async function compareVersions(): Promise<void> {
  const active = await controllerVersion();
  if (!active || active === version || waiting) return;
  // A page the service worker served always matches it, so a second reload
  // for the same version would only loop.
  if (sessionStorage.getItem(RELOADED_FOR) === active) {
    console.warn(`[app-update] still on ${version} after loading ${active}`);
    return;
  }
  console.info(`[app-update] ${active} waits for a moment to reload`);
  const apply = () => {
    if (!safeToReload()) return;
    clearInterval(waiting);
    sessionStorage.setItem(RELOADED_FOR, active);
    location.reload();
  };
  waiting = setInterval(apply, RETRY_MS);
  apply();
}

/** A reload now loses nothing and interrupts nobody. */
function safeToReload(): boolean {
  if (!browserEditsSettled() || !browserStorageIdle()) return false;
  if (importActivity.running) return false;
  // A sign-in kept for this tab only would end with the reload.
  if (sessionHeldByTab()) return false;
  if (!roomsSettled()) return false;
  // A dialog or a text field outside the editors holds input nothing journals.
  if (document.querySelector('[role="dialog"], [role="alertdialog"]'))
    return false;
  const focused = document.activeElement;
  if (
    focused instanceof HTMLInputElement ||
    focused instanceof HTMLTextAreaElement ||
    focused instanceof HTMLSelectElement
  )
    return false;
  return (
    (hiddenAt !== undefined && Date.now() - hiddenAt > HIDDEN_FOR_MS) ||
    Date.now() - lastInput > UNATTENDED_MS
  );
}
