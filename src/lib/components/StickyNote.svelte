<script lang="ts">
  /**
   * A small window for text that is only needed for a moment. The text lives
   * in this component and nowhere else: no vault, no browser storage, no IPC.
   */
  import { onMount } from 'svelte';
  import { Pin, PinOff, X } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import { isTauri } from '$lib/api/core';
  import { setStickyNoteFilled } from '$lib/api/sticky-note';
  import { setLanguage, tUi } from '$lib/settings/i18n.svelte';

  let text = $state('');
  let pinned = $state(true);
  let confirming = $state(false);
  let editor = $state<HTMLTextAreaElement>();
  let discardButton = $state<HTMLElement | null>(null);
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
        confirming = true;
      })
    );
    return () => void unlisten.then((dispose) => dispose());
  });

  async function togglePin() {
    const next = !pinned;
    await (await currentWindow()).setAlwaysOnTop(next);
    pinned = next;
  }

  function keep() {
    confirming = false;
    editor?.focus();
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
    if (key === 'escape' && confirming) keep();
  }

  /** The webview's menu offers Reload anywhere but in the text. */
  function oncontextmenu(event: MouseEvent) {
    if (event.target !== editor) event.preventDefault();
  }

  $effect(() => discardButton?.focus());
</script>

<svelte:window {onkeydown} {oncontextmenu} />

<div class="flex h-screen flex-col bg-background text-foreground">
  <!-- app.html reloads a window that shows no text after 30 seconds, and a
       textarea's text does not count. The title keeps it from doing so. -->
  <header
    data-tauri-drag-region
    class="flex h-9 shrink-0 select-none items-center gap-1 border-b border-border bg-surface-0 px-2"
  >
    <span data-tauri-drag-region class="ml-1 flex-1 truncate text-xs"
      >{tUi('stickyNote.title')}</span
    >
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
    class="min-h-0 flex-1 resize-none bg-transparent p-3 font-mono text-sm outline-none placeholder:font-sans placeholder:text-muted-foreground"
    aria-label={tUi('stickyNote.title')}
    placeholder={tUi('stickyNote.placeholder')}
    spellcheck="false"
    autocomplete="off"
    autocapitalize="off"
  ></textarea>
  {#if confirming}
    <div
      role="alert"
      class="flex shrink-0 flex-wrap items-center gap-2 border-t border-border bg-surface-0 p-2 text-xs"
    >
      <span class="flex-1">{tUi('stickyNote.discardQuestion')}</span>
      <Button variant="ghost" size="sm" onclick={keep}
        >{tUi('stickyNote.keep')}</Button
      >
      <Button
        bind:ref={discardButton}
        variant="destructive"
        size="sm"
        onclick={() => void currentWindow().then((win) => win.destroy())}
        >{tUi('stickyNote.discard')}</Button
      >
    </div>
  {/if}
</div>
