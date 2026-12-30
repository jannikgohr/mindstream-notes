<script lang="ts">
  /**
   * Three-way "what should I do with this backup?" dialog. Renders a
   * preview of the backup + the current vault and offers Restore /
   * Merge / Cancel. One instance lives in the root layout; callers use
   * `pickImportChoice()` from the sibling `.svelte.ts` file.
   */

  import { useNavOverlay } from '$lib/mobile/state.svelte';
  import { AlertDialog } from 'bits-ui';
  import { Button } from '$lib/components/ui/button';
  import { importChoiceQueue } from './import-choice-dialog.svelte';
  import type { ImportChoice } from './import-choice-dialog.svelte';
  import {
    tUi,
    tUiCount,
    tUiFormat,
    formatNumber
  } from '$lib/settings/i18n.svelte';
  import { formatNoteDateTime } from '$lib/date-time';
  import { formatBytes } from '$lib/byte-size';

  const current = $derived(importChoiceQueue.items[0] ?? null);

  useNavOverlay(
    () => current,
    () => resolveWith('cancel')
  );

  function resolveWith(choice: ImportChoice) {
    const item = importChoiceQueue.items[0];
    if (!item) return;
    importChoiceQueue.items = importChoiceQueue.items.slice(1);
    item.resolve(choice, item.options.includeDevice);
  }

  function formatAccount(
    a: { username: string | null; server_url: string | null } | null
  ): string {
    if (!a) return tUi('data.import.account.localOnly');
    const u = a.username ?? tUi('data.import.account.unknownUser');
    const s = a.server_url ?? '';
    return s ? `${u} · ${s}` : u;
  }
</script>

<AlertDialog.Root
  open={current !== null}
  onOpenChange={(open: boolean) => {
    if (!open) resolveWith('cancel');
  }}
>
  <AlertDialog.Portal>
    <AlertDialog.Overlay
      class="fixed inset-0 z-[400] bg-scrim backdrop-blur-sm data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0"
    />
    <AlertDialog.Content
      class="fixed left-1/2 top-1/2 z-[400] w-[min(520px,94vw)] -translate-x-1/2 -translate-y-1/2 rounded-lg border border-border bg-card p-5 text-card-foreground shadow-xl focus:outline-none"
    >
      {#if current}
        <AlertDialog.Title class="text-base font-semibold">
          {tUi('data.import.title')}
        </AlertDialog.Title>
        <AlertDialog.Description class="mt-1 text-xs text-muted-foreground">
          {tUiFormat('data.import.description', {
            version: current.preview.backup_app_version,
            createdAt: formatNoteDateTime(current.preview.backup_created_at)
          })}
        </AlertDialog.Description>

        <div class="mt-4 grid grid-cols-3 gap-2 text-sm">
          <div class="font-medium"></div>
          <div class="font-medium">{tUi('data.import.column.backup')}</div>
          <div class="font-medium">{tUi('data.import.column.current')}</div>

          <div class="text-muted-foreground">
            {tUi('data.import.row.notes')}
          </div>
          <div>{formatNumber(current.preview.backup_counts.notes)}</div>
          <div>{formatNumber(current.preview.current_counts.notes)}</div>

          <div class="text-muted-foreground">
            {tUi('data.import.row.folders')}
          </div>
          <div>{formatNumber(current.preview.backup_counts.folders)}</div>
          <div>{formatNumber(current.preview.current_counts.folders)}</div>

          <div class="text-muted-foreground">
            {tUi('data.import.row.assets')}
          </div>
          <div>{formatBytes(current.preview.backup_counts.assets_bytes)}</div>
          <div>{formatBytes(current.preview.current_counts.assets_bytes)}</div>

          <div class="text-muted-foreground">
            {tUi('data.import.row.account')}
          </div>
          <div class="break-all text-xs">
            {formatAccount(current.preview.backup_account)}
          </div>
          <div class="break-all text-xs">
            {formatAccount(current.preview.current_account)}
          </div>
        </div>

        <div
          class="mt-3 rounded border border-border bg-muted/30 p-3 text-xs text-muted-foreground"
        >
          {#if current.preview.same_account}
            {tUi('data.import.notice.sameAccount')}
          {:else}
            {tUi('data.import.notice.differentAccount')}
          {/if}
        </div>

        {#if current.preview.portable}
          <p class="mt-3 text-xs text-muted-foreground">
            {tUi('data.import.portable.vault').replace(
              '{bytes}',
              formatBytes(current.preview.plugin_data_bytes)
            )}
          </p>
          <label class="mt-3 flex items-start gap-2 text-xs">
            <input
              type="checkbox"
              bind:checked={current.options.includeDevice}
              class="mt-0.5 accent-primary"
            />
            <span
              >{tUiCount(
                'data.import.portable.device',
                current.preview.plugin_packages
              )}</span
            >
          </label>
          <p class="mt-2 text-xs text-muted-foreground">
            {tUi('data.import.portable.merge')}
          </p>
        {:else}
          <p class="mt-3 text-xs text-muted-foreground">
            {tUi('data.import.portable.legacy')}
          </p>
        {/if}

        <div class="mt-5 flex flex-wrap justify-end gap-2">
          <AlertDialog.Cancel onclick={() => resolveWith('cancel')}>
            {#snippet child({ props })}
              <Button variant="ghost" {...props}>
                {tUi('data.import.button.cancel')}
              </Button>
            {/snippet}
          </AlertDialog.Cancel>
          <Button variant="default" onclick={() => resolveWith('merge')}>
            {tUi('data.import.button.merge')}
          </Button>
          <Button variant="destructive" onclick={() => resolveWith('restore')}>
            {tUi('data.import.button.restore')}
          </Button>
        </div>
      {/if}
    </AlertDialog.Content>
  </AlertDialog.Portal>
</AlertDialog.Root>
