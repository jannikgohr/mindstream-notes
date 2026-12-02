<script lang="ts">
  /**
   * The data plugins keep on this note, installed or not, and the way to
   * remove one plugin's. Nothing shows while the note carries none.
   */
  import { X } from '@lucide/svelte';
  import { SectionHeader } from '$lib/components/ui/section-header';
  import { alert, confirm } from '$lib/components/confirm-dialog.svelte';
  import { toErrorMessage } from '$lib/api/errors';
  import {
    noteDataCarried,
    noteDataRemove,
    type CarriedNoteData
  } from '$lib/api/plugin-note-data';
  import { pluginById } from '$lib/plugins/registry.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { formatBytes } from '$lib/utils';

  let {
    noteId,
    modified,
    readOnly
  }: { noteId: string; modified: string; readOnly: boolean } = $props();

  let carried = $state<CarriedNoteData[]>([]);
  let busy = $state(false);

  async function load(id: string) {
    const next = await noteDataCarried(id).catch((err: unknown) => {
      console.warn('[sidebar] failed to load plugin data', err);
      return [];
    });
    if (id === noteId) carried = next;
  }

  $effect(() => {
    void modified;
    void load(noteId);
  });

  const name = (pluginId: string) =>
    pluginById(pluginId)?.manifest.name ?? pluginId;

  async function remove(item: CarriedNoteData) {
    const ok = await confirm({
      title: tUi('metadata.pluginData.remove.title').replace(
        '{plugin}',
        name(item.pluginId)
      ),
      message: tUi('metadata.pluginData.remove.message'),
      confirmLabel: tUi('metadata.pluginData.remove.button'),
      destructive: true
    });
    if (!ok) return;
    busy = true;
    try {
      await noteDataRemove(noteId, item.pluginId);
    } catch (err) {
      await alert({
        title: tUi('metadata.pluginData.remove.failed'),
        message: toErrorMessage(err)
      });
    } finally {
      busy = false;
      await load(noteId);
    }
  }
</script>

{#if carried.length > 0}
  <div class="mt-5 border-t border-border pt-5">
    <SectionHeader as="h4">{tUi('metadata.pluginData')}</SectionHeader>
    <ul class="mt-3 space-y-2">
      {#each carried as item (item.pluginId)}
        <li class="flex min-w-0 items-center justify-between gap-2 text-xs">
          <span class="min-w-0 truncate" use:tooltip={item.pluginId}>
            {name(item.pluginId)}
          </span>
          <span class="flex shrink-0 items-center gap-1">
            <span class="tabular-nums text-muted-foreground">
              {formatBytes(item.bytes)}
            </span>
            {#if !readOnly}
              <button
                type="button"
                class="rounded-md p-1 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground disabled:opacity-50"
                disabled={busy}
                onclick={() => void remove(item)}
                aria-label={tUi('metadata.pluginData.remove.label').replace(
                  '{plugin}',
                  name(item.pluginId)
                )}
                use:tooltip={tUi('metadata.pluginData.remove.label').replace(
                  '{plugin}',
                  name(item.pluginId)
                )}
              >
                <X class="size-3.5" />
              </button>
            {/if}
          </span>
        </li>
      {/each}
    </ul>
  </div>
{/if}
