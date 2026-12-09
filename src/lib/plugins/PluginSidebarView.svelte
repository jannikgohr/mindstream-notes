<script lang="ts">
  /** The body of a plugin's sidebar view, drawn by the renderer it declares. */
  import PluginSchemaView from './PluginSchemaView.svelte';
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
</script>

{#key source}
  <PluginSchemaView {ref} {source} {notes} />
{/key}
