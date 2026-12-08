<script lang="ts">
  import '../app.css';
  import { base } from '$app/paths';
  import { onMount, type Component, type Snippet } from 'svelte';
  import OldVaultImport from '$lib/components/OldVaultImport.svelte';
  import {
    browserPickerReason,
    type BrowserPickerReason
  } from '$lib/browser/vaults';
  let { children } = $props();
  let picker = $state(false);
  // A tab that can't open its vault shows the picker in place of the app.
  let TabPicker = $state<Component<{ reason?: BrowserPickerReason }> | null>(
    null
  );
  let pickerReason = $state<BrowserPickerReason>();
  let AppLayout = $state<Component<{ children: Snippet }> | null>(null);
  let failed = $state(false);
  onMount(() => {
    picker = /^\/(vault-picker|sqlite-proof)\/?$/.test(
      window.location.pathname.slice(base.length)
    );
    if (picker) return;
    void import('$lib/browser/app-update').then((module) =>
      module.startAppUpdates()
    );
    void start().catch((error: unknown) => {
      console.error('[app] vault picker load failed', error);
      failed = true;
    });
  });

  async function start() {
    const reason = await browserPickerReason();
    if (reason) {
      pickerReason = reason;
      TabPicker = (await import('$lib/components/VaultPicker.svelte')).default;
      return;
    }
    await import('$lib/components/AppLayout.svelte')
      .then((module) => {
        AppLayout = module.default;
      })
      .catch((error) => {
        console.error('[app] layout load failed', error);
        failed = true;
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
  <OldVaultImport>
    <AppLayout>{@render children()}</AppLayout>
  </OldVaultImport>
{:else if failed}
  <div
    class="flex h-screen items-center justify-center bg-background text-foreground"
  >
    <p>The app could not load. Reload the window to try again.</p>
  </div>
{/if}
