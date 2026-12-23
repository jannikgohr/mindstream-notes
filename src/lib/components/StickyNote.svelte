<script lang="ts">
  /**
   * A small window for text that is only needed for a moment. The text lives
   * in this component and nowhere else, until it is converted to a note.
   */
  import { onMount } from 'svelte';
  import {
    FilePlus,
    Pin,
    PinOff,
    StickyNote as StickyNoteIcon,
    X
  } from '@lucide/svelte';
  import { AlertDialog } from 'bits-ui';
  import { Button } from '$lib/components/ui/button';
  import { isTauri } from '$lib/api/core';
  import { toErrorMessage } from '$lib/api/errors';
  import { convertStickyNote, setStickyNoteFilled } from '$lib/api/sticky-note';
  import { setLanguage, tUi } from '$lib/settings/i18n.svelte';

  let text = $state('');
  let pinned = $state(true);
  let converting = $state(false);
  let dialogOpen = $state(false);
  /** Why converting failed; without it the dialog asks about closing. */
  let failure = $state<string>();
  let editor = $state<HTMLTextAreaElement>();
  let keepButton = $state<HTMLElement | null>(null);
  let okButton = $state<HTMLElement | null>(null);
  const filled = $derived(text.trim() !== '');

  $effect(() => {
    void setStickyNoteFilled(filled).catch((err) =>
      console.error('[sticky-note] reporting text failed', err)
    );
  });

  const currentWindow = async () =>
    (await import('@tauri-apps/api/window')).getCurrentWindow();

  onMount(() => {
    setLanguage(new URLSearchParams(location.search).get('lang') ?? 'en');
    if (!isTauri()) return;
    const unlisten = currentWindow().then((win) =>
      win.onCloseRequested((event) => {
        if (!filled) return;
        event.preventDefault();
        if (converting || dialogOpen) return;
        failure = undefined;
        dialogOpen = true;
      })
    );
    return () => void unlisten.then((dispose) => dispose());
  });

  async function togglePin() {
    const next = !pinned;
    await (await currentWindow()).setAlwaysOnTop(next);
    pinned = next;
  }

  const destroy = async () => (await currentWindow()).destroy();

  async function convert() {
    if (converting) return;
    converting = true;
    try {
      await convertStickyNote(text);
      await destroy();
    } catch (err) {
      converting = false;
      failure = toErrorMessage(err);
      dialogOpen = true;
    }
  }

  function onkeydown(event: KeyboardEvent) {
    const key = event.key.toLowerCase();
    const mod = event.ctrlKey || event.metaKey;
    // The webview's own reload would empty the note.
    if (key === 'f5' || (mod && key === 'r')) event.preventDefault();
    if (mod && key === 'w') {
      event.preventDefault();
      void currentWindow().then((win) => win.close());
    }
  }

  /** The webview's menu offers Reload anywhere but in the text. */
  function oncontextmenu(event: MouseEvent) {
    if (event.target !== editor) event.preventDefault();
  }
</script>

<svelte:window {onkeydown} {oncontextmenu} />

<!-- Not ConfirmDialog: it loads the note tree and the account session. -->
<AlertDialog.Root bind:open={dialogOpen}>
  <AlertDialog.Portal>
    <AlertDialog.Overlay class="fixed inset-0 z-50 bg-scrim backdrop-blur-sm" />
    <AlertDialog.Content
      class="fixed left-1/2 top-1/2 z-50 max-h-[92vh] w-[min(420px,92vw)] -translate-x-1/2 -translate-y-1/2 overflow-y-auto rounded-lg border border-border bg-card p-4 text-card-foreground shadow-xl focus:outline-none"
      onOpenAutoFocus={(event) => {
        event.preventDefault();
        (failure === undefined ? keepButton : okButton)?.focus();
      }}
      onCloseAutoFocus={(event) => {
        event.preventDefault();
        editor?.focus();
      }}
    >
      <AlertDialog.Title class="text-sm font-semibold">
        {tUi(
          failure === undefined
            ? 'stickyNote.discardTitle'
            : 'stickyNote.convertFailed'
        )}
      </AlertDialog.Title>
      <AlertDialog.Description class="mt-1 text-xs text-muted-foreground">
        {failure ?? tUi('stickyNote.discardMessage')}
      </AlertDialog.Description>
      <div class="mt-4 flex justify-end gap-2">
        {#if failure === undefined}
          <AlertDialog.Cancel bind:ref={keepButton}>
            {#snippet child({ props })}
              <Button variant="ghost" size="sm" {...props}>
                {tUi('stickyNote.keep')}
              </Button>
            {/snippet}
          </AlertDialog.Cancel>
        {/if}
        <AlertDialog.Action
          bind:ref={okButton}
          onclick={() => {
            if (failure === undefined) void destroy();
            else dialogOpen = false;
          }}
        >
          {#snippet child({ props })}
            <Button
              variant={failure === undefined ? 'destructive' : 'default'}
              size="sm"
              {...props}
            >
              {tUi(failure === undefined ? 'stickyNote.discard' : 'dialog.ok')}
            </Button>
          {/snippet}
        </AlertDialog.Action>
      </div>
    </AlertDialog.Content>
  </AlertDialog.Portal>
</AlertDialog.Root>

<div class="flex h-screen flex-col bg-background text-foreground">
  <!-- app.html reloads a window that shows no text after 30 seconds, and a
       textarea's text does not count. The title keeps it from doing so. -->
  <header
    data-tauri-drag-region
    class="flex h-9 shrink-0 select-none items-center gap-1 border-b border-border bg-surface-0 px-2"
  >
    <StickyNoteIcon
      class="pointer-events-none ml-1 size-4 shrink-0 text-muted-foreground"
      aria-hidden="true"
    />
    <span data-tauri-drag-region class="ml-1 flex-1 truncate text-xs"
      >{tUi('stickyNote.title')}</span
    >
    <Button
      variant="ghost"
      size="icon"
      disabled={!filled || converting}
      onclick={convert}
      title={tUi('stickyNote.convert')}
      aria-label={tUi('stickyNote.convert')}
    >
      <FilePlus class="size-4" />
    </Button>
    <Button
      variant="ghost"
      size="icon"
      onclick={togglePin}
      title={tUi('stickyNote.pin')}
      aria-label={tUi('stickyNote.pin')}
      aria-pressed={pinned}
    >
      {#if pinned}<Pin class="size-4" />{:else}<PinOff
          class="size-4 text-muted-foreground"
        />{/if}
    </Button>
    <Button
      variant="ghost"
      size="icon"
      onclick={() => void currentWindow().then((win) => win.close())}
      title={tUi('close')}
      aria-label={tUi('close')}
    >
      <X class="size-4" />
    </Button>
  </header>
  <!-- SvelteKit moves focus to the body after loading a page, except when an
       element has autofocus. focus() in onMount comes too early. -->
  <!-- svelte-ignore a11y_autofocus -->
  <textarea
    autofocus
    bind:this={editor}
    bind:value={text}
    readonly={converting}
    class="min-h-0 flex-1 resize-none bg-transparent p-3 font-mono text-sm outline-none placeholder:font-sans placeholder:text-muted-foreground"
    aria-label={tUi('stickyNote.title')}
    placeholder={tUi('stickyNote.placeholder')}
    spellcheck="false"
    autocomplete="off"
    autocapitalize="off"
  ></textarea>
</div>
