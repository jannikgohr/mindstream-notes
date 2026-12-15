<script module lang="ts">
  import { isMobile } from '$lib/platform';
  import { isTauri } from '$lib/api/core';

  function syncPopoutId(): { id: string | null; known: boolean } {
    if (typeof window === 'undefined') return { id: null, known: false };
    const params = new URLSearchParams(window.location.search);
    let id = params.get('window') === 'editor' ? params.get('id') : null;
    let known = true;
    if (!id && isTauri()) {
      const label = (
        window as unknown as {
          __TAURI_INTERNALS__?: {
            metadata?: { currentWebview?: { label?: string } };
          };
        }
      ).__TAURI_INTERNALS__?.metadata?.currentWebview?.label;
      if (typeof label === 'string') {
        if (label.startsWith('note_')) id = label;
      } else {
        known = false;
      }
    }
    if (!id && window.location.hash) {
      const hashParams = new URLSearchParams(
        window.location.hash.replace(/^#/, '')
      );
      id = hashParams.get('popout');
    }
    return { id, known: id !== null || known };
  }

  const initialModeInfo = (() => {
    if (typeof window === 'undefined') {
      return {
        mode: null as 'mobile' | 'popout' | 'desktop' | null,
        id: null as string | null
      };
    }
    if (isMobile()) return { mode: 'mobile' as const, id: null };
    const { id, known } = syncPopoutId();
    if (id) return { mode: 'popout' as const, id };
    if (known) return { mode: 'desktop' as const, id: null };
    return { mode: null, id: null };
  })();

  // Start loading the desktop shell at module eval so it downloads in parallel
  // with AppLayout, the storage worker, and onboarding checks. Attach a no-op
  // rejection handler so an unused preload or early failure does not cause an
  // unhandled rejection while `loadShell()` still observes the rejection.
  const initialDesktopShell =
    initialModeInfo.mode === 'desktop'
      ? import('$lib/desktop/DesktopLayout.svelte')
      : null;
  initialDesktopShell?.catch(() => {});
</script>

<script lang="ts">
  import { onMount } from 'svelte';
  import { replaceState } from '$app/navigation';
  import {
    browserTabVaultId,
    browserVaultsEnabled,
    VAULT_URL_PARAM
  } from '$lib/browser/vaults';
  import RecoveryNotice from '$lib/browser/RecoveryNotice.svelte';
  import TestVaultControls from '$lib/browser/TestVaultControls.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import OnboardingGate from '$lib/onboarding/OnboardingGate.svelte';
  import { markStartupShellReady } from '$lib/startup-ready';

  /**
   * Three-way render decision, made client-side because both branches
   * depend on browser-only signals (navigator.userAgent, the Tauri
   * webview label):
   *
   *   1. Mobile (Android/iOS) → MobileLayout. Popout windows can't
   *      exist there, so we skip the popout-id detection entirely.
   *   2. Spawned popout window  → SingleNoteWindow. Detected via:
   *        a. Tauri label starting with `note_` (the canonical signal).
   *        b. ?window=editor&id=X  — browser fallback for `pnpm dev`.
   *        c. #popout=X            — legacy hash, kept for back-compat.
   *   3. Otherwise → DesktopLayout (the full multi-window shell).
   */
  let mode = $state<'mobile' | 'popout' | 'desktop' | null>(
    initialModeInfo.mode
  );
  let popoutNoteId = $state<string | null>(initialModeInfo.id);

  // imported Svelte component has no statically-known constructor type here.
  let Shell = $state<any>(null);
  let failed = $state(false);
  let showSlowHint = $state(false);

  // Bounded self-heal for a stalled shell load (see loadShell). Kept in
  // sessionStorage so it survives the reload but resets on a fresh app launch,
  // giving each launch its own budget instead of a permanent reload loop.
  const RELOAD_KEY = 'mindstream:boot-reloads';
  const MAX_AUTO_RELOADS = 2;

  /**
   * Load a shell chunk resiliently.
   *
   * The webview's asset protocol occasionally stalls or drops a chunk fetch at
   * boot. Previously the bare `await import(...)` would then hang or reject with
   * no recovery, leaving the window blank forever — a silent failure with no
   * way out. Now:
   *   - each attempt is time-bounded (fail fast instead of hanging), and a
   *     rejected fetch is retried in-process (a fresh `import()` re-fetches);
   *   - if the chunk is genuinely wedged (the browser caches a *pending*
   *     import, so re-calling `import()` can't re-fetch it), fall back to a
   *     bounded full-document reload, which re-fetches everything from scratch;
   *   - once the reload budget is spent, surface a visible, reloadable error
   *     rather than a blank screen or an infinite reload loop.
   */
  async function loadShell(
    loader: () => Promise<{ default: unknown }>,
    { attempts = 3, timeoutMs = 8000 } = {}
  ): Promise<unknown> {
    let lastErr: unknown;
    for (let attempt = 1; attempt <= attempts; attempt += 1) {
      try {
        const mod = await withTimeout(loader(), timeoutMs);
        resetReloadBudget();
        return mod.default;
      } catch (err) {
        lastErr = err;
        console.warn(
          `[boot] shell chunk load failed (attempt ${attempt}/${attempts})`,
          err
        );
        await delay(300 * attempt);
      }
    }
    // In-process retries exhausted. A full reload re-fetches from a clean slate
    // and clears a wedged pending import — but only within budget.
    if (consumeReloadBudget()) {
      console.warn(
        '[boot] shell load failed — reloading the document to recover'
      );
      location.reload();
      return new Promise(() => {}); // hold the loading state until the reload lands
    }
    throw lastErr;
  }

  function withTimeout<T>(promise: Promise<T>, ms: number): Promise<T> {
    return Promise.race([
      promise,
      new Promise<never>((_, reject) =>
        setTimeout(
          () => reject(new Error(`chunk load timed out after ${ms}ms`)),
          ms
        )
      )
    ]);
  }

  const delay = (ms: number) =>
    new Promise((resolve) => setTimeout(resolve, ms));

  function consumeReloadBudget(): boolean {
    if (typeof sessionStorage === 'undefined') return false;
    const used = Number(sessionStorage.getItem(RELOAD_KEY) ?? '0');
    if (used >= MAX_AUTO_RELOADS) return false;
    sessionStorage.setItem(RELOAD_KEY, String(used + 1));
    return true;
  }

  function resetReloadBudget(): void {
    if (typeof sessionStorage === 'undefined') return;
    sessionStorage.removeItem(RELOAD_KEY);
  }

  async function boot(): Promise<void> {
    if (isMobile()) {
      mode = 'mobile';
      Shell = await loadShell(() => import('$lib/mobile/MobileLayout.svelte'));
      return;
    }

    let { id, known } = syncPopoutId();
    if (!known && isTauri()) {
      try {
        const { getCurrentWebviewWindow } = await withTimeout(
          import('@tauri-apps/api/webviewWindow'),
          3000
        );
        const label = getCurrentWebviewWindow().label;
        if (!id && label.startsWith('note_')) id = label;
      } catch (err) {
        console.warn('[boot] window label probe unavailable', err);
      }
    }

    if (id) {
      popoutNoteId = id;
      mode = 'popout';
      Shell = await loadShell(
        () => import('$lib/desktop/SingleNoteWindow.svelte')
      );
    } else {
      mode = 'desktop';
      let preloaded = initialDesktopShell;
      Shell = await loadShell(() => {
        if (preloaded) {
          const p = preloaded;
          preloaded = null;
          return p;
        }
        return import('$lib/desktop/DesktopLayout.svelte');
      });
    }
  }

  /** A reload keeps this tab's vault, whichever vault other tabs opened since. */
  function pinVaultInUrl(): void {
    if (!browserVaultsEnabled()) return;
    const url = new URL(window.location.href);
    const id = browserTabVaultId();
    if (url.searchParams.get(VAULT_URL_PARAM) === id) return;
    url.searchParams.set(VAULT_URL_PARAM, id);
    replaceState(url, {});
  }

  onMount(() => {
    pinVaultInUrl();
    // Only reveal the loading hint if the shell is slow to arrive, so the
    // common fast path renders no flash of loading chrome.
    const slowTimer = setTimeout(() => (showSlowHint = true), 600);
    boot()
      .catch((err) => {
        console.error('[boot] failed to load the app shell', err);
        failed = true;
        markStartupShellReady();
      })
      .finally(() => clearTimeout(slowTimer));
  });
</script>

<RecoveryNotice />
<TestVaultControls />

{#if failed}
  <div class="boot-screen" role="alert">
    <h1 class="boot-title">{tUi('boot.error.title')}</h1>
    <p class="boot-message">{tUi('boot.error.message')}</p>
    <button class="boot-reload" onclick={() => location.reload()}>
      {tUi('boot.error.reload')}
    </button>
  </div>
{:else if mode === null}
  {#if showSlowHint}
    <div class="boot-screen" aria-live="polite">
      <p class="boot-message">{tUi('boot.loading')}</p>
    </div>
  {/if}
{:else if mode === 'popout' && popoutNoteId}
  {#if Shell}
    <Shell noteId={popoutNoteId} />
  {:else if showSlowHint}
    <div class="boot-screen" aria-live="polite">
      <p class="boot-message">{tUi('boot.loading')}</p>
    </div>
  {/if}
{:else}
  <OnboardingGate>
    {#if Shell}
      <Shell />
    {:else if showSlowHint}
      <div class="boot-screen" aria-live="polite">
        <p class="boot-message">{tUi('boot.loading')}</p>
      </div>
    {/if}
  </OnboardingGate>
{/if}

<style>
  .boot-screen {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 0.75rem;
    height: 100vh;
    padding: 2rem;
    text-align: center;
    /* Fallbacks mirror --foreground and --surface-1 in dark mode, for the
       window between first paint and app.css loading. Keep in step with
       app.html’s bootstrap block. */
    color: var(--color-foreground, oklch(0.985 0 0));
    background: var(--color-background, oklch(0.185 0.003 286.2));
  }
  .boot-title {
    font-size: 1.125rem;
    font-weight: 600;
  }
  .boot-message {
    font-size: 0.875rem;
    opacity: 0.7;
  }
  .boot-reload {
    margin-top: 0.5rem;
    padding: 0.5rem 1.25rem;
    border-radius: 0.375rem;
    border: 1px solid var(--color-border, oklch(0.285 0.004 286.2));
    background: var(--color-accent, oklch(0.245 0.004 286.2));
    color: inherit;
    cursor: pointer;
    font-size: 0.875rem;
  }
  .boot-reload:hover {
    opacity: 0.85;
  }
</style>
