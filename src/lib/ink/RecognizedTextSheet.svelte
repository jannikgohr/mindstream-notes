<script lang="ts">
  /**
   * Read-only sheet with each page's recognized text and whether it is
   * current, outdated or not read yet. Opened from the ink note's menu.
   */
  import { Dialog } from 'bits-ui';
  import { X } from '@lucide/svelte';
  import { listen, TauriEventName } from '$lib/api/events';
  import { inkRecognizedText, type RecognizedPage } from '$lib/api/plugin-jobs';
  import { toErrorMessage } from '$lib/api/errors';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { closeNavOverlay, openNavOverlay } from '$lib/mobile/state.svelte';

  interface Props {
    open: boolean;
    noteId: string;
  }
  let { open = $bindable(), noteId }: Props = $props();

  let pages = $state<RecognizedPage[] | null>(null);
  let error = $state<string | null>(null);

  async function load() {
    try {
      pages = await inkRecognizedText(noteId);
      error = null;
    } catch (err) {
      error = toErrorMessage(err);
    }
  }

  $effect(() => {
    if (!open) return;
    pages = null;
    void load();
    const stop = listen(TauriEventName.IndexStale, (ids) => {
      if (ids.length === 0 || ids.includes(noteId)) void load();
    });
    return () => void stop.then((unlisten) => unlisten());
  });

  const NAV_ID = 'recognized-text-sheet';
  let navHeld = false;
  $effect(() => {
    if (open && !navHeld) {
      navHeld = true;
      openNavOverlay(NAV_ID, () => (open = false));
    } else if (!open && navHeld) {
      navHeld = false;
      closeNavOverlay(NAV_ID);
    }
  });

  const status: Record<RecognizedPage['status'], string> = {
    current: 'ink.recognizedText.current',
    outdated: 'ink.recognizedText.outdated',
    'not-read': 'ink.recognizedText.notRead',
    blank: 'ink.recognizedText.blank'
  };
</script>

<Dialog.Root bind:open>
  <Dialog.Portal>
    <Dialog.Overlay class="fixed inset-0 z-[400] bg-scrim" />
    <Dialog.Content
      class="safe-bottom safe-x fixed inset-x-0 bottom-0 z-[400] mx-auto flex max-h-[80vh] max-w-2xl flex-col rounded-t-xl border border-b-0 border-border bg-card text-card-foreground shadow-2xl focus:outline-none"
      data-testid="recognized-text-sheet"
    >
      <header
        class="flex min-h-14 shrink-0 items-center gap-3 border-b border-border py-2 pl-4 pr-1.5"
      >
        <Dialog.Title class="min-w-0 flex-1 text-base font-semibold">
          {tUi('ink.recognizedText.title')}
        </Dialog.Title>
        <Dialog.Close
          class="flex size-11 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          aria-label={tUi('close')}
        >
          <X class="size-5" />
        </Dialog.Close>
      </header>
      {#if error}
        <p class="px-4 py-6 text-sm text-destructive">{error}</p>
      {:else if pages === null}
        <p class="px-4 py-6 text-sm text-muted-foreground">
          {tUi('ink.recognizedText.loading')}
        </p>
      {:else}
        <ol class="divide-y divide-border overflow-y-auto px-4 pb-2">
          {#each pages as page, index (page.id)}
            <li class="py-3">
              <div class="flex items-baseline justify-between gap-3">
                <span class="text-sm font-medium">
                  {tUi('ink.recognizedText.page').replace(
                    '{page}',
                    String(index + 1)
                  )}
                </span>
                <span
                  class="text-xs {page.status === 'outdated'
                    ? 'text-warning'
                    : 'text-muted-foreground'}"
                >
                  {tUi(status[page.status])}
                </span>
              </div>
              {#if page.text !== null}
                <p
                  class="mt-1 select-text whitespace-pre-wrap break-words text-sm"
                >
                  {page.text || tUi('ink.recognizedText.empty')}
                </p>
              {/if}
            </li>
          {/each}
        </ol>
      {/if}
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
