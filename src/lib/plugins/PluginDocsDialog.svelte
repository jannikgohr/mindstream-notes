<script lang="ts">
  /**
   * Plugin documentation modal. Renders a plugin's file-backed docs
   * (`contributes.documentation`) read-only with Milkdown. When a plugin ships
   * more than one section, a left-hand list lets the user navigate between them;
   * a single-section plugin renders just the content.
   *
   * Section content + nav titles are loaded lazily when the dialog opens (see
   * docs-loader): the manifest only carries file references, and titles come
   * from each file's first `# H1`. Stacks above the settings dialog.
   *
   * On phones it fills the screen like a drilled-in settings page, with Back
   * at the top left. It opens on the requested or first section; with
   * several, a Contents menu at the top right switches between them in
   * place, so Back always closes the docs.
   */
  import { Dialog } from 'bits-ui';
  import { ArrowLeft, Check, ListTree, X } from '@lucide/svelte';
  import { isTauri } from '$lib/api/core';
  import { toErrorMessage } from '$lib/api/errors';
  import LoadFailed from '$lib/components/LoadFailed.svelte';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import ReadonlyNoteView from '$lib/components/history/ReadonlyNoteView.svelte';
  import { isMobile } from '$lib/platform';
  import { useNavOverlay } from '$lib/mobile/state.svelte';
  import { loadPluginDocs, type LoadedDocSection } from './docs-loader';
  import type { PluginDocSection } from './types';
  import { tooltip } from '$lib/actions/tooltip';

  interface Props {
    open: boolean;
    /** The plugin's display name — the modal heading. */
    title: string;
    pluginId: string;
    sections: PluginDocSection[];
    /** The section to open on, by file, as a setting's link does. */
    initialFile?: string;
  }
  let {
    open = $bindable(),
    title,
    pluginId,
    sections,
    initialFile
  }: Props = $props();

  let loaded = $state<LoadedDocSection[]>([]);
  let selected = $state(0);
  let loading = $state(false);
  let failure = $state<string | null>(null);
  // Counted up to load the same docs again.
  let attempt = $state(0);

  // (Re)load whenever the dialog opens for a plugin. Keyed on open + pluginId so
  // switching plugins without closing (unlikely, but cheap) still refreshes.
  let loadToken = 0;
  $effect(() => {
    if (!open) return;
    void attempt;
    const token = ++loadToken;
    const id = pluginId;
    const secs = sections;
    const file = initialFile;
    loaded = [];
    selected = 0;
    failure = null;
    loading = true;
    void loadPluginDocs(id, secs)
      .then((result) => {
        if (token !== loadToken) return;
        loaded = result;
        selected = Math.max(
          0,
          result.findIndex((s) => s.file === file)
        );
        loading = false;
      })
      .catch((err) => {
        console.error('[plugins] loading docs failed', id, err);
        if (token !== loadToken) return;
        failure = toErrorMessage(err);
        loading = false;
      });
  });

  const current = $derived(loaded[selected]);
  const showNav = $derived(loaded.length > 1);

  const mobile = isMobile();
  let contentsOpen = $state(false);
  let pageEl = $state<HTMLElement | null>(null);
  $effect(() => {
    if (!open) contentsOpen = false;
  });
  useNavOverlay(
    () => mobile && open,
    () => (open = false)
  );
  useNavOverlay(
    () => contentsOpen,
    () => (contentsOpen = false)
  );

  function showSection(i: number) {
    selected = i;
    contentsOpen = false;
    pageEl?.scrollTo({ top: 0 });
  }

  const closeButton =
    'flex size-11 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring';
</script>

<Dialog.Root bind:open>
  <Dialog.Portal>
    <Dialog.Overlay
      class="fixed inset-0 z-[400] bg-scrim backdrop-blur-sm data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0"
    />
    {#if mobile}
      <Dialog.Content
        class="safe-top safe-bottom safe-x fixed inset-0 z-[400] flex flex-col bg-background text-foreground focus:outline-none"
      >
        <header
          class="relative grid h-14 shrink-0 grid-cols-[2.75rem_1fr_2.75rem] items-center border-b border-border bg-card px-1.5"
        >
          <Dialog.Close class={closeButton} aria-label={tUi('back')}>
            <ArrowLeft class="size-5" />
          </Dialog.Close>
          <Dialog.Title class="truncate text-center text-base font-semibold">
            {title}
          </Dialog.Title>
          {#if showNav}
            <button
              type="button"
              class={closeButton}
              onclick={() => (contentsOpen = !contentsOpen)}
              aria-label={tUi('plugins.docs.contents')}
              aria-haspopup="menu"
              aria-expanded={contentsOpen}
              use:tooltip={tUi('plugins.docs.contents')}
            >
              <ListTree class="size-5" />
            </button>
          {/if}
          {#if contentsOpen}
            <!-- Inside the dialog, so a tap on it is not a tap outside. -->
            <button
              type="button"
              class="fixed inset-0 z-10 cursor-default"
              aria-label={tUi('close')}
              onclick={() => (contentsOpen = false)}
            ></button>
            <div
              class="absolute right-1.5 top-full z-20 mt-1 flex w-64 max-w-[calc(100vw-1rem)] flex-col rounded-lg border border-border bg-popover py-1 text-popover-foreground shadow-overlay"
              role="menu"
              aria-label={tUi('plugins.docs.contents')}
            >
              {#each loaded as section, i (section.file)}
                <button
                  type="button"
                  role="menuitemradio"
                  aria-checked={i === selected}
                  class="flex min-h-11 items-center gap-2 px-3 text-left text-sm transition-colors hover:bg-accent"
                  onclick={() => showSection(i)}
                >
                  <span class="min-w-0 flex-1 truncate">{section.title}</span>
                  {#if i === selected}
                    <Check class="size-4 shrink-0 text-accent-brand" />
                  {/if}
                </button>
              {/each}
            </div>
          {/if}
        </header>

        {#if loading}
          <p class="py-8 text-center text-sm text-muted-foreground">
            {tUi('plugins.docs.loading')}
          </p>
        {:else if current}
          <!-- The mobile editor's gutters and heading scale; no toolbar sits
               under this page, whatever an open note below has set. -->
          <section
            bind:this={pageEl}
            class="docs-md mobile-editor flex-1 overflow-y-auto pb-6"
            style:--mobile-toolbar-height="0px"
          >
            <div class="mx-auto w-full max-w-2xl">
              {#key current.file}
                <ReadonlyNoteView markdown={current.markdown} />
              {/key}
            </div>
          </section>
        {:else}
          {@render noDocs()}
        {/if}
      </Dialog.Content>
    {:else}
      <Dialog.Content
        class="fixed left-1/2 top-1/2 z-[400] grid h-[80vh] w-[min(880px,94vw)] -translate-x-1/2 -translate-y-1/2 grid-rows-[auto_1fr] overflow-hidden rounded-lg border border-border bg-background text-foreground shadow-xl focus:outline-none"
      >
        <header
          class="flex items-center justify-between gap-3 border-b border-border bg-card px-4 py-3"
        >
          <Dialog.Title class="truncate text-base font-semibold">
            {title}
          </Dialog.Title>
          <Dialog.Close
            class="rounded-md p-1.5 text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            aria-label={tUi('close')}
          >
            <X class="size-4" />
          </Dialog.Close>
        </header>

        <div
          class="grid min-h-0 {showNav
            ? 'grid-cols-[200px_1fr] divide-x divide-border'
            : 'grid-cols-1'}"
        >
          {#if showNav}
            <nav class="themed-scrollbar overflow-y-auto bg-card/40 py-2">
              <ul class="flex flex-col">
                {#each loaded as section, i (section.file)}
                  <li>
                    <button
                      type="button"
                      onclick={() => (selected = i)}
                      class="flex w-full items-center border-l-2 px-3 py-2 text-left text-sm transition-colors {i ===
                      selected
                        ? 'border-primary bg-accent text-accent-foreground'
                        : 'border-transparent text-foreground hover:bg-accent/60'}"
                    >
                      <span class="truncate">{section.title}</span>
                    </button>
                  </li>
                {/each}
              </ul>
            </nav>
          {/if}

          <section class="themed-scrollbar min-h-0 overflow-y-auto px-6 py-4">
            {#if loading}
              <p class="py-8 text-center text-sm text-muted-foreground">
                {tUi('plugins.docs.loading')}
              </p>
            {:else if current}
              <div class="docs-md">
                {#key current.file}
                  <ReadonlyNoteView markdown={current.markdown} />
                {/key}
              </div>
            {:else}
              {@render noDocs()}
            {/if}
          </section>
        </div>
      </Dialog.Content>
    {/if}
  </Dialog.Portal>
</Dialog.Root>

{#snippet noDocs()}
  {#if failure !== null}
    <!-- The web build ships the docs as script chunks, and Chromium does not
         fetch a chunk again once it failed. -->
    <LoadFailed
      class="items-center px-4 py-8 text-center text-sm"
      message={isTauri()
        ? tUiFormat('plugins.docs.failed', { error: failure })
        : tUi('plugins.docs.failedReload')}
      onRetry={isTauri() ? () => (attempt += 1) : undefined}
    />
  {:else}
    <p class="py-8 text-center text-sm text-muted-foreground">
      {tUi('plugins.docs.empty')}
    </p>
  {/if}
{/snippet}

<style>
  /* The reused read-only view scrolls internally with an unthemed bar; let this
     dialog's themed-scrollbar container own the scrolling instead. */
  .docs-md :global(.milkdown-readonly) {
    height: auto;
    overflow: visible;
  }
  /* On a phone the section's own heading opens the page, right under the
     header, the way a note's title opens the mobile editor. */
  .docs-md.mobile-editor :global(.milkdown) {
    padding-top: 0;
  }
  .docs-md.mobile-editor :global(.milkdown .ProseMirror) {
    padding-top: 1.25rem;
  }
  /* Crepe puts a widget node before the first block. */
  .docs-md.mobile-editor
    :global(.milkdown .ProseMirror > :first-child:not(.ProseMirror-widget)),
  .docs-md.mobile-editor
    :global(.milkdown .ProseMirror > .ProseMirror-widget:first-child + *) {
    margin-top: 0;
  }
</style>
