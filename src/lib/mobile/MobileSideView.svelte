<script lang="ts">
  /**
   * A plugin's sidebar view, such as the Journal calendar, in the note
   * list's place: back arrow, title and the view's actions in the header,
   * the view below with touch-sized rows and days.
   */
  import { ArrowLeft } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import PluginIcon from '$lib/plugins/PluginIcon.svelte';
  import PluginSidebarView from '$lib/plugins/PluginSidebarView.svelte';
  import { resolvePluginString } from '$lib/plugins/plugin-i18n';
  import { pluginSidebarViews } from '$lib/plugins/registry.svelte';
  import {
    sendSidebarViewAction,
    sidebarViewSource
  } from '$lib/plugins/sidebar-views';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { closeSideView } from './state.svelte';

  let { pluginId, viewId }: { pluginId: string; viewId: string } = $props();

  const ref = $derived(
    pluginSidebarViews().find(
      (r) => r.pluginId === pluginId && r.view.id === viewId
    )
  );
  const source = $derived(sidebarViewSource(pluginId, viewId));

  // A plugin disabled while its view is open takes the view with it.
  $effect(() => {
    if (!ref) closeSideView();
  });
</script>

<div class="flex h-full w-full flex-col">
  <header
    class="touch-targets flex h-14 shrink-0 select-none items-center gap-1 border-b border-border bg-surface-0 px-1.5"
  >
    <Button
      variant="ghost"
      size="icon"
      onclick={closeSideView}
      title={tUi('mobile.back')}
      aria-label={tUi('mobile.backToNotes')}
    >
      <ArrowLeft class="size-5" />
    </Button>
    <h1 class="min-w-0 flex-1 truncate px-1 text-sm font-medium">
      {ref ? resolvePluginString(pluginId, ref.view.labelKey) : ''}
    </h1>
    {#each ref?.view.actions ?? [] as action (action.id)}
      {@const label = resolvePluginString(pluginId, action.labelKey)}
      <Button
        variant="ghost"
        size="icon"
        onclick={() => sendSidebarViewAction(source, action.id)}
        title={label}
        aria-label={label}
        class="text-muted-foreground"
      >
        <PluginIcon {pluginId} file={action.icon} class="size-5" />
      </Button>
    {/each}
  </header>
  {#if ref}
    <main class="touch-targets flex min-h-0 flex-1 flex-col pt-2 text-sm">
      <PluginSidebarView {ref} {source} />
    </main>
  {/if}
</div>
