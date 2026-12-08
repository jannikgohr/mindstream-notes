<script lang="ts">
  /** The docs dialog a setting's link opens, at the file it names. */
  import PluginDocsDialog from './PluginDocsDialog.svelte';
  import { pluginDocsRequest } from './docs-request.svelte';
  import { pluginById } from './registry.svelte';

  const request = $derived(pluginDocsRequest.current);
  const plugin = $derived(request ? pluginById(request.pluginId) : undefined);
  let open = $state(true);

  $effect(() => {
    if (request) open = true;
  });
  $effect(() => {
    if (!open) pluginDocsRequest.current = null;
  });
</script>

{#if request && plugin}
  <PluginDocsDialog
    bind:open
    title={plugin.manifest.name}
    pluginId={request.pluginId}
    sections={plugin.manifest.contributes.documentation ?? []}
    initialFile={request.file}
  />
{/if}
