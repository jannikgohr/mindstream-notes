<script lang="ts">
  /**
   * The note list's controls beside the breadcrumb. Plugin views come
   * first: tab views like the graph, then sidebar views like the Journal
   * calendar, which have no tab bar or sidebar to live in on a phone. They
   * share one button when separate ones would squeeze the breadcrumb. After
   * a divider, the list's own settings: sort and tag filter behind one
   * button, and the list/grid switch, which shows the layout it switches to.
   */
  import { LayoutGrid, List, PanelsTopLeft } from '@lucide/svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import ContextMenu from '$lib/components/ContextMenu.svelte';
  import PluginIcon from '$lib/plugins/PluginIcon.svelte';
  import { resolvePluginString } from '$lib/plugins/plugin-i18n';
  import {
    pluginSidebarViews,
    pluginTabViews
  } from '$lib/plugins/registry.svelte';
  import { openTabView } from '$lib/plugins/tab-views';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { getSettingValue } from '$lib/settings/store.svelte';
  import MobileViewOptions from './MobileViewOptions.svelte';
  import { mobileState, openSideView, setDisplayMode } from './state.svelte';

  interface Props {
    hidden?: boolean;
    /** Width of the row this shares with the breadcrumb, padding included. */
    barWidth: number;
  }
  let { hidden = false, barWidth }: Props = $props();

  // In px at a 16px UI font; the row is sized in rem.
  const BUTTON_WIDTH = 44;
  // The row's padding, its gap and the divider.
  const BAR_CHROME = 24 + 8 + 9;
  // Shows a folder name of two words with the root's icon before it.
  const BREADCRUMB_MIN_WIDTH = 160;

  const views = $derived([
    ...pluginTabViews().map(({ pluginId, view }) => ({
      pluginId,
      view,
      open: () => openTabView(pluginId, view.id)
    })),
    ...pluginSidebarViews()
      .filter(({ view }) => !view.followsOpenNote)
      .map(({ pluginId, view }) => ({
        pluginId,
        view,
        open: () => openSideView(pluginId, view.id)
      }))
  ]);

  const uiScale = $derived(
    (Number(getSettingValue('appearance.uiFontSize')) || 16) / 16
  );
  const gathered = $derived(
    views.length > 1 &&
      barWidth / uiScale - BAR_CHROME - (views.length + 2) * BUTTON_WIDTH <
        BREADCRUMB_MIN_WIDTH
  );
  let viewsButton = $state<HTMLButtonElement | null>(null);
  let menuAt = $state<{ x: number; y: number } | null>(null);

  function toggleViewsMenu() {
    const rect = viewsButton?.getBoundingClientRect();
    menuAt = menuAt || !rect ? null : { x: rect.left, y: rect.bottom + 4 };
  }

  // Out of sight, the open menu would take the next Back.
  $effect(() => {
    if (hidden || !gathered) menuAt = null;
  });

  const nextMode = $derived(
    mobileState.displayMode === 'list' ? 'grid' : 'list'
  );
  const nextModeLabel = $derived(
    tUi(nextMode === 'grid' ? 'display.showGrid' : 'display.showList')
  );

  const iconButton =
    'flex size-11 shrink-0 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring';
</script>

<div class="touch-targets flex shrink-0 items-center">
  {#if gathered}
    {@const label = tUi('mobile.views')}
    <button
      bind:this={viewsButton}
      type="button"
      class={iconButton}
      onclick={toggleViewsMenu}
      aria-label={label}
      aria-haspopup="menu"
      aria-expanded={menuAt !== null}
      use:tooltip={label}
    >
      <PanelsTopLeft class="size-4" />
    </button>
  {:else}
    {#each views as { pluginId, view, open } (`${pluginId}:${view.id}`)}
      {@const label = resolvePluginString(pluginId, view.labelKey)}
      <button
        type="button"
        class={iconButton}
        onclick={open}
        aria-label={label}
        use:tooltip={label}
      >
        <PluginIcon {pluginId} file={view.icon} class="size-4" />
      </button>
    {/each}
  {/if}
  {#if views.length > 0}
    <span class="mx-1 h-5 w-px shrink-0 bg-border" aria-hidden="true"></span>
  {/if}
  <MobileViewOptions {hidden} />
  <button
    type="button"
    class={iconButton}
    onclick={() => setDisplayMode(nextMode)}
    aria-label={nextModeLabel}
    use:tooltip={nextModeLabel}
  >
    {#if nextMode === 'grid'}
      <LayoutGrid class="size-4" />
    {:else}
      <List class="size-4" />
    {/if}
  </button>
</div>

{#if menuAt}
  <ContextMenu
    x={menuAt.x}
    y={menuAt.y}
    items={views.map(({ pluginId, view, open }) => ({
      id: `${pluginId}:${view.id}`,
      label: resolvePluginString(pluginId, view.labelKey),
      pluginIcon: view.icon ? { pluginId, file: view.icon } : undefined,
      onSelect: open
    }))}
    ignoreEl={viewsButton}
    onClose={() => (menuAt = null)}
  />
{/if}
