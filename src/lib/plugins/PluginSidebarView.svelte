<script lang="ts">
  /** The body of a plugin's sidebar view, drawn by the renderer it declares. */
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
  $effect(() => {
    if (SchemaView) return;
    let active = true;
    void import('./PluginSchemaView.svelte').then((mod) => {
      if (active) SchemaView = mod.default;
    });
    return () => {
      active = false;
    };
  });
</script>

{#if SchemaView}
  {#key source}
    <SchemaView {ref} {source} {notes} />
  {/key}
{/if}
