<script lang="ts">
  /**
   * Home-screen top bar, the desktop header's layout on a phone: the vault
   * tile (switches vaults), the search pill, then notifications and settings.
   * The editor screen renders its own header (see MobileEditor.svelte).
   *
   * Search opens the global SearchDialog (mounted at the root layout) so
   * desktop and mobile share scoring, snippets and match highlighting.
   *
   * Nav-stack ownership: the notification centre and the vault switcher
   * share ONE history entry while either is open, so switching between them
   * is a same-level swap. Settings owns its own entry (MobileSettingsDialog):
   * it stays open when a tablet's layout change remounts this bar.
   */
  import { Bell, Search, Settings } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import VaultTile from '$lib/components/VaultTile.svelte';
  import { currentProfile } from '$lib/stores/profiles.svelte';
  import { accountNeedsAttention } from '$lib/notifications/problems';
  import ProblemMark from '$lib/notifications/ProblemMark.svelte';
  import { shownNotifications } from '$lib/notifications/store.svelte';
  import { openSearch } from '$lib/search/store.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import {
    closeSettings,
    openSettings,
    settingsDialog
  } from '$lib/settings/store.svelte';
  import { useNavOverlay } from './state.svelte';
  import MobileNotificationCenter from './MobileNotificationCenter.svelte';
  import MobileVaultSwitcher from './MobileVaultSwitcher.svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { isBrowserDemo } from '$lib/browser/demo';

  type Surface = 'notifications' | 'vaults';

  let surface = $state<Surface | null>(null);

  const vault = $derived(currentProfile());
  const problem = $derived(accountNeedsAttention());
  const notificationCount = $derived(shownNotifications().length);
  const countLabel = $derived(
    notificationCount > 99 ? '99+' : String(notificationCount)
  );

  useNavOverlay(
    () => surface !== null,
    () => (surface = null)
  );

  function show(next: Surface) {
    if (settingsDialog.open) closeSettings();
    surface = next;
  }

  function showSettings() {
    surface = null;
    openSettings();
  }
</script>

<header
  class="flex h-14 shrink-0 select-none items-center gap-1.5 border-b border-border bg-surface-0 px-3"
>
  {#if isBrowserDemo()}
    <!-- The demo has one vault, so there is nothing to switch to. -->
    <span
      role="img"
      aria-label={vault?.name}
      class="mr-0.5 grid size-11 shrink-0 place-items-center"
    >
      {@render tile()}
    </span>
  {:else}
    <button
      type="button"
      onclick={() => show('vaults')}
      aria-label={tUi('vault.switch')}
      use:tooltip={vault?.name ?? tUi('vault.switch')}
      class="mr-0.5 grid size-11 shrink-0 place-items-center rounded-lg hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    >
      {@render tile()}
    </button>
  {/if}

  <button
    type="button"
    onclick={openSearch}
    aria-label={tUi('search.notes.label')}
    class="flex h-10 min-w-0 flex-1 items-center gap-2.5 rounded-full border border-border bg-surface-1 px-3.5 text-left text-sm text-muted-foreground hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
  >
    <Search class="size-4 shrink-0" />
    <span class="truncate">{tUi('search.notes.placeholder')}</span>
  </button>

  <Button
    variant="ghost"
    size="icon"
    onclick={() => show('notifications')}
    title={tUi('options.notifications')}
    aria-label={tUi('options.notifications')}
    class="relative size-11 shrink-0 text-muted-foreground [&_svg]:size-5"
  >
    <Bell />
    {#if notificationCount > 0}
      <span
        class="absolute right-1 top-1 min-w-4 rounded-full bg-accent-brand px-1 text-[10px] font-semibold leading-4 text-accent-brand-foreground"
      >
        {countLabel}
      </span>
    {/if}
  </Button>
  <Button
    variant="ghost"
    size="icon"
    onclick={showSettings}
    title={tUi('options.settings')}
    aria-label={tUi('options.settings')}
    aria-describedby={problem ? 'settings-problem' : undefined}
    class="relative size-11 shrink-0 text-muted-foreground [&_svg]:size-5"
  >
    <Settings />
    {#if problem}<ProblemMark dotId="settings-problem" />{/if}
  </Button>
</header>

{#snippet tile()}
  <VaultTile
    id={vault?.id ?? ''}
    name={vault?.name ?? ''}
    color={vault?.color}
    class="size-8 rounded-lg text-sm"
  />
{/snippet}

<MobileNotificationCenter
  open={surface === 'notifications'}
  onClose={() => (surface = null)}
/>
<MobileVaultSwitcher
  open={surface === 'vaults'}
  onClose={() => (surface = null)}
/>
