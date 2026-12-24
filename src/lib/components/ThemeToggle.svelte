<script lang="ts">
  import { Monitor, Moon, Sun } from '@lucide/svelte';
  import { userPrefersMode } from 'mode-watcher';
  import { Button } from '$lib/components/ui/button';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { setSettingValue } from '$lib/settings/store.svelte';

  /**
   * Three-way theme cycle: Light → Dark → System → Light.
   *
   * `userPrefersMode` is the user's explicit choice (light / dark / system),
   * not the rendered mode. We read it so the icon matches the *intent*
   * (e.g. shows Monitor when "follow system", not whatever the OS chose).
   * `setMode` writes the user's choice through and ModeWatcher applies it.
   */
  function cycle() {
    const current = $userPrefersMode ?? 'system';
    const next =
      current === 'light' ? 'dark' : current === 'dark' ? 'system' : 'light';
    void setSettingValue('appearance.mode', next);
  }

  const tooltip = $derived.by(() => {
    const m = $userPrefersMode ?? 'system';
    if (m === 'light') return tUi('topBar.theme.light');
    if (m === 'dark') return tUi('topBar.theme.dark');
    return tUi('topBar.theme.system');
  });
</script>

<Button
  variant="ghost"
  size="icon"
  onclick={cycle}
  title={tooltip}
  aria-label={tooltip}
>
  {#if $userPrefersMode === 'light'}
    <Sun class="size-4" />
  {:else if $userPrefersMode === 'dark'}
    <Moon class="size-4" />
  {:else}
    <!-- system / undefined: show the monitor glyph -->
    <Monitor class="size-4" />
  {/if}
</Button>
