<script module lang="ts">
  import { base } from '$app/paths';
  import {
    discardPrewarmedStorageWorker,
    waitForPrewarmedOwnership
  } from '$lib/browser/worker-prewarm';

  const isPickerRoute =
    typeof window !== 'undefined' &&
    /^\/(vault-picker|sticky-note|sqlite-proof)\/?$/.test(
      window.location.pathname.slice(base.length)
    );

  // Start loading the app layout at module eval so it overlaps with SvelteKit
  // route bootstrap and the vault-lock check. Attach a no-op rejection handler
  // so an early failure or picker branch never causes an unhandled rejection,
  // while `start()` still observes the original rejection when awaiting it.
  const initialAppLayout =
    typeof window !== 'undefined' && !isPickerRoute
      ? import('$lib/components/AppLayout.svelte')
      : null;
  initialAppLayout?.catch(() => {});
</script>

<script lang="ts">
  import '../app.css';
  import { onMount, type Component, type Snippet } from 'svelte';
  import {
    browserPickerReason,
    type BrowserPickerReason
  } from '$lib/browser/vaults';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { markStartupShellReady } from '$lib/startup-ready';

  let { children } = $props();
  let picker = $state(isPickerRoute);
  // A tab that can't open its vault shows the picker in place of the app.
  let TabPicker = $state<Component<{ reason?: BrowserPickerReason }> | null>(
    null
  );
  let pickerReason = $state<BrowserPickerReason>();
  let AppLayout = $state<Component<{ children: Snippet }> | null>(null);
  let failed = $state(false);
  // Another tab may own the vault, or be letting it go: the check waits a
  // moment for the second. Usually it is done before anyone would notice.
  let checkingVault = $state(false);
  onMount(() => {
    picker = /^\/(vault-picker|sticky-note|sqlite-proof)\/?$/.test(
      window.location.pathname.slice(base.length)
    );
    if (picker) {
      markStartupShellReady();
      return;
    }
    void import('$lib/browser/app-update').then((module) =>
      module.startAppUpdates()
    );
    void start().catch((error: unknown) => {
      console.error('[app] vault picker load failed', error);
      discardPrewarmedStorageWorker();
      failed = true;
      markStartupShellReady();
    });
  });

  async function vaultTaken(): Promise<BrowserPickerReason | undefined> {
    const slow = setTimeout(() => (checkingVault = true), 600);
    try {
      const reason = await browserPickerReason();
      if (reason) return reason;
      await waitForPrewarmedOwnership();
      return await browserPickerReason();
    } finally {
      clearTimeout(slow);
      checkingVault = false;
    }
  }

  async function start() {
    const layoutPromise =
      initialAppLayout ?? import('$lib/components/AppLayout.svelte');
    // If the layout chunk fails while we wait on picker/ownership checks,
    // discard the speculative worker immediately so it does not keep opening
    // or holding a vault for a shell that cannot mount.
    void layoutPromise.catch(() => {
      discardPrewarmedStorageWorker();
    });
    const reason = await vaultTaken();
    if (reason) {
      discardPrewarmedStorageWorker();
      pickerReason = reason;
      TabPicker = (await import('$lib/components/VaultPicker.svelte')).default;
      markStartupShellReady();
      return;
    }
    await layoutPromise
      .then((module) => {
        AppLayout = module.default;
      })
      .catch((error) => {
        console.error('[app] layout load failed', error);
        discardPrewarmedStorageWorker();
        failed = true;
        markStartupShellReady();
        // A supervised worker is still hidden; let it release its vault.
        void import('$lib/stores/profiles.svelte').then((module) =>
          module.reportWorkerStartupFailure(error)
        );
      });
  }
</script>

{#if picker}
  {@render children()}
{:else if TabPicker}
  <TabPicker reason={pickerReason} />
{:else if AppLayout}
  <AppLayout>{@render children()}</AppLayout>
{:else if checkingVault}
  <div
    class="flex h-screen items-center justify-center bg-background p-6 text-sm text-muted-foreground"
  >
    <p role="status">{tUi('vault.windows.checking')}</p>
  </div>
{:else if failed}
  <div
    class="flex h-screen items-center justify-center bg-background text-foreground"
  >
    <p>The app could not load. Reload the window to try again.</p>
  </div>
{/if}
