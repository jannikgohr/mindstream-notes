<script lang="ts">
  import { closeSettings, settingsDialog } from '$lib/settings/store.svelte';
  import { useNavOverlay } from './state.svelte';

  // The dialog's Back level, here rather than in the dialog: a cold open
  // loads it first, and Back pressed meanwhile must still close settings.
  useNavOverlay(() => settingsDialog.open, closeSettings);

  let MobileSettingsDialog = $state<any | null>(null);
  let loadToken = 0;

  $effect(() => {
    const active = settingsDialog.open;
    const token = ++loadToken;
    if (!active) {
      MobileSettingsDialog = null;
      return;
    }
    void import('./MobileSettingsDialog.svelte').then((mod) => {
      if (token === loadToken && settingsDialog.open) {
        MobileSettingsDialog = mod.default;
      }
    });
  });
</script>

{#if MobileSettingsDialog}
  <MobileSettingsDialog />
{/if}
