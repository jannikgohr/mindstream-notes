<script lang="ts">
  /**
   * Lists the items a sync could not read, says so in plain words, and
   * lets someone who may write to the space put back the newest version
   * the server has that reads. Opened from the file tree's mark or from
   * the notification. See `$lib/sync/quarantine.svelte`.
   */
  import { useNavOverlay } from '$lib/mobile/state.svelte';
  import { Dialog } from 'bits-ui';
  import { TriangleAlert, X } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import {
    findReadableRevision,
    restoreRevision,
    type QuarantinedItem,
    type ReadableRevision
  } from '$lib/api/quarantine';
  import { syncNow } from '$lib/api/sync';
  import { formatNoteDateTime } from '$lib/date-time';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { tree } from '$lib/stores/tree.svelte';
  import {
    quarantine,
    quarantineDialog,
    refreshQuarantine
  } from '$lib/sync/quarantine.svelte';
  import { shortName } from '$lib/utils';

  type Recovery =
    | { state: 'finding' }
    | { state: 'found'; revision: ReadableRevision }
    | { state: 'none' }
    | { state: 'restoring'; revision: ReadableRevision }
    | { state: 'restored' }
    | { state: 'failed'; error: string };

  useNavOverlay(
    () => quarantineDialog.open,
    () => {
      quarantineDialog.open = false;
      recovery = {};
      restored = [];
    }
  );
  let recovery = $state<Record<string, Recovery>>({});
  // Put back while the dialog is open. The next sync takes them off the
  // list, and they stay here to say so.
  let restored = $state<QuarantinedItem[]>([]);

  const shown = $derived.by(() => {
    const listed = quarantine.items.filter(
      (item) =>
        quarantineDialog.uids === null ||
        quarantineDialog.uids.includes(item.uid)
    );
    const gone = restored.filter(
      (item) => !listed.some((other) => key(other) === key(item))
    );
    return [...listed, ...gone];
  });

  function key(item: QuarantinedItem): string {
    return `${item.space ?? 'vault'}:${item.uid}`;
  }

  function where(item: QuarantinedItem): string {
    if (item.space === null) return tUi('quarantine.where.vault');
    const top = item.space_top ? tree.collectionsById[item.space_top] : null;
    return tUiFormat('quarantine.where.folder', {
      folder: top?.name ?? tUi('notifications.sync.limit.unnamedFolder')
    });
  }

  function what(item: QuarantinedItem): string {
    const title = item.title ?? '';
    if (item.kind === 'asset' && item.note_id)
      return tUiFormat('quarantine.what.attachment', { title });
    if (item.note_id) return tUiFormat('quarantine.what.note', { title });
    if (item.folder_id) return tUiFormat('quarantine.what.folder', { title });
    return tUi('quarantine.what.unknown');
  }

  function foundText(revision: ReadableRevision): string {
    const date = revision.written_at
      ? formatNoteDateTime(revision.written_at)
      : null;
    if (revision.label && date)
      return tUiFormat('quarantine.found', {
        label: shortName(revision.label),
        date
      });
    if (date) return tUiFormat('quarantine.foundUnnamed', { date });
    return tUiFormat('quarantine.foundUndated', {
      label: shortName(revision.label ?? '')
    });
  }

  function message(err: unknown): string {
    if (err && typeof err === 'object' && 'message' in err)
      return String((err as { message: unknown }).message);
    return String(err);
  }

  async function find(item: QuarantinedItem) {
    recovery[key(item)] = { state: 'finding' };
    try {
      const revision = await findReadableRevision(item);
      recovery[key(item)] = revision
        ? { state: 'found', revision }
        : { state: 'none' };
    } catch (err) {
      recovery[key(item)] = { state: 'failed', error: message(err) };
    }
  }

  async function restore(item: QuarantinedItem, revision: ReadableRevision) {
    recovery[key(item)] = { state: 'restoring', revision };
    try {
      await restoreRevision(item, revision.etag);
      recovery[key(item)] = { state: 'restored' };
      restored = [...restored, item];
      await syncNow().catch(() => {});
      await refreshQuarantine();
    } catch (err) {
      recovery[key(item)] = { state: 'failed', error: message(err) };
    }
  }
</script>

<Dialog.Root
  open={quarantineDialog.open}
  onOpenChange={(open: boolean) => {
    quarantineDialog.open = open;
    if (!open) {
      recovery = {};
      restored = [];
    }
  }}
>
  <Dialog.Portal>
    <Dialog.Overlay
      class="fixed inset-0 z-350 bg-scrim backdrop-blur-sm data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0"
    />
    <Dialog.Content
      class="fixed left-1/2 top-1/2 z-350 grid max-h-[80vh] w-[min(560px,92vw)] -translate-x-1/2 -translate-y-1/2 grid-rows-[auto_1fr] overflow-hidden rounded-lg border border-border bg-background text-foreground shadow-xl focus:outline-none"
    >
      <header
        class="flex items-center gap-3 border-b border-border bg-card px-4 py-3"
      >
        <TriangleAlert class="size-4 text-destructive" aria-hidden="true" />
        <Dialog.Title class="flex-1 text-base font-semibold">
          {tUi('quarantine.title')}
        </Dialog.Title>
        <Dialog.Close
          class="rounded-md p-1.5 text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          aria-label={tUi('quarantine.close')}
        >
          <X class="size-4" />
        </Dialog.Close>
      </header>
      <section class="themed-scrollbar overflow-y-auto px-5 py-4 text-sm">
        <Dialog.Description class="text-muted-foreground">
          {tUi('quarantine.intro')}
        </Dialog.Description>
        {#if shown.length === 0}
          <p class="mt-4">{tUi('quarantine.empty')}</p>
        {/if}
        <ul class="mt-4 space-y-3">
          {#each shown as item (key(item))}
            {@const step = recovery[key(item)]}
            <li
              class="rounded-md border border-border bg-card p-3"
              data-quarantined-item={item.uid}
            >
              <p class="line-clamp-2 font-medium [overflow-wrap:anywhere]">
                {what(item)}
              </p>
              <p
                class="line-clamp-2 text-xs text-muted-foreground [overflow-wrap:anywhere]"
              >
                {where(item)}
              </p>
              {#if item.deleted}
                <p class="mt-1 text-xs text-muted-foreground">
                  {tUi('quarantine.what.deleted')}
                </p>
              {/if}
              <div class="mt-2 [overflow-wrap:anywhere]">
                {#if !item.writable}
                  <p class="text-muted-foreground">
                    {tUi('quarantine.readOnly')}
                  </p>
                {:else if !step}
                  <Button
                    variant="outline"
                    size="sm"
                    onclick={() => void find(item)}
                  >
                    {tUi('quarantine.find')}
                  </Button>
                {:else if step.state === 'finding'}
                  <p class="text-muted-foreground">
                    {tUi('quarantine.finding')}
                  </p>
                {:else if step.state === 'found' || step.state === 'restoring'}
                  {#if step.revision.current}
                    <p>{tUi('quarantine.current')}</p>
                  {:else}
                    <p>{foundText(step.revision)}</p>
                    <Button
                      class="mt-2"
                      size="sm"
                      disabled={step.state === 'restoring'}
                      onclick={() => void restore(item, step.revision)}
                    >
                      {tUi('quarantine.restore')}
                    </Button>
                  {/if}
                {:else if step.state === 'none'}
                  <p>{tUi('quarantine.none')}</p>
                {:else if step.state === 'restored'}
                  <p>{tUi('quarantine.restored')}</p>
                {:else if step.state === 'failed'}
                  <p class="text-destructive">
                    {tUiFormat('quarantine.failed', { error: step.error })}
                  </p>
                {/if}
              </div>
            </li>
          {/each}
        </ul>
      </section>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
