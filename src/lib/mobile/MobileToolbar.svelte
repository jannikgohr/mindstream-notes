<script lang="ts">
  /**
   * The note list's controls beside the breadcrumb. Plugin views come
   * first: tab views like the graph, then sidebar views like the Journal
   * calendar, which have no tab bar or sidebar to live in on a phone. After
   * a divider, the list's own settings: sort and tag filter behind one
   * button, and the list/grid switch, which shows the layout it switches to.
   */
  import { LayoutGrid, List } from '@lucide/svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import PluginIcon from '$lib/plugins/PluginIcon.svelte';
  import { resolvePluginString } from '$lib/plugins/plugin-i18n';
  import {
    pluginSidebarViews,
    pluginTabViews
  } from '$lib/plugins/registry.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import MobileViewOptions from './MobileViewOptions.svelte';
  import {
    mobileState,
    navigateToTabView,
    openSideView,
    setDisplayMode
  } from './state.svelte';

  let { hidden = false }: { hidden?: boolean } = $props();

  const views = $derived([
    ...pluginTabViews().map(({ pluginId, view }) => ({
      pluginId,
      view,
      open: () => navigateToTabView(pluginId, view.id)
    })),
    ...pluginSidebarViews()
      .filter(({ view }) => !view.followsOpenNote)
      .map(({ pluginId, view }) => ({
        pluginId,
        view,
        open: () => openSideView(pluginId, view.id)
      }))
  ]);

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
