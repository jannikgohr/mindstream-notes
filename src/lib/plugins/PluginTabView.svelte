<script lang="ts">
  /** A plugin tab view's body, while its plugin is on. */
  import { toErrorMessage } from '$lib/api/errors';
  import type { Component } from 'svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { pluginTabView, type PluginTabViewRef } from './registry.svelte';
  import { tabViewPanelId } from './tab-views';

  let { pluginId, viewId }: { pluginId: string; viewId: string } = $props();

  const ref = $derived(pluginTabView(pluginId, viewId));

  type SchemaViewComponent = Component<{
    ref: PluginTabViewRef;
    source: string;
    tab?: boolean;
  }>;
  let SchemaView = $state<SchemaViewComponent | null>(null);
  let loadError = $state('');
  $effect(() => {
    if (!ref || SchemaView || loadError) return;
    let active = true;
    void import('./PluginSchemaView.svelte').then(
      (mod) => {
        if (active) SchemaView = mod.default;
      },
      (err: unknown) => {
        console.error('[plugins] failed to load schema tab view', err);
        if (active) loadError = toErrorMessage(err);
      }
    );
    return () => {
      active = false;
    };
  });
</script>

<div class="flex h-full min-h-0 flex-col bg-background">
  {#if ref}
    {#if loadError}
      <p class="p-6 text-sm text-destructive">{loadError}</p>
    {:else if SchemaView}
      {#key `${pluginId}:${viewId}`}
        <SchemaView {ref} source={tabViewPanelId(pluginId, viewId)} tab />
      {/key}
    {/if}
  {:else}
    <p class="p-6 text-sm text-muted-foreground">
      {tUi('plugins.tabViewMissing')}
    </p>
  {/if}
</div>
