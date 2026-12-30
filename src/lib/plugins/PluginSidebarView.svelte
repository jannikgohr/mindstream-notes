<script lang="ts">
  /** The body of a plugin's sidebar view, drawn by the renderer it declares. */
  import { toErrorMessage } from '$lib/api/errors';
  import type { Component } from 'svelte';
  import type { PluginSidebarViewRef } from './registry.svelte';
  import type { SidebarNoteRows } from './sidebar-views';

  let {
    ref,
    source,
    notes
  }: {
    ref: PluginSidebarViewRef;
    source: string;
    notes?: SidebarNoteRows;
  } = $props();

  type SchemaViewComponent = Component<{
    ref: PluginSidebarViewRef;
    source: string;
    tab?: boolean;
    notes?: SidebarNoteRows;
  }>;
  let SchemaView = $state<SchemaViewComponent | null>(null);
  let loadError = $state('');
  $effect(() => {
    if (SchemaView || loadError) return;
    let active = true;
    void import('./PluginSchemaView.svelte').then(
      (mod) => {
        if (active) SchemaView = mod.default;
      },
      (err: unknown) => {
        console.error('[plugins] failed to load schema view', err);
        if (active) loadError = toErrorMessage(err);
      }
    );
    return () => {
      active = false;
    };
  });
</script>

{#if loadError}
  <p class="p-3 text-xs text-destructive">{loadError}</p>
{:else if SchemaView}
  {#key source}
    <SchemaView {ref} {source} {notes} />
  {/key}
{/if}
