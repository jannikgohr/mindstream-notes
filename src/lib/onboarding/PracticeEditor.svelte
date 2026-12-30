<script lang="ts">
  import { onMount } from 'svelte';
  import '$lib/editor/crepe-theme.css';
  import { Crepe } from '@milkdown/crepe';
  import { Bold, Italic, Heading1, List } from '@lucide/svelte';
  import { useNoteLinkRules } from '$lib/editor/note-link-schema';
  import { registerEditor, type EditorListener } from '$lib/hotkeys/bus.svelte';
  import { MARKDOWN_ACTIONS } from '$lib/hotkeys/markdown-actions';
  import type { FolioSession } from '$lib/editor/folio/session';
  import { FOLIO_COMMANDS } from '$lib/editor/folio/commands';
  import {
    Toolbar,
    ToolbarButton,
    ToolbarSeparator
  } from '$lib/components/ui/toolbar';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { toErrorMessage } from '$lib/api/errors';

  interface Props {
    /** Practise in Folio, the editor of the vault's new notes. */
    folio?: boolean;
  }
  let { folio = false }: Props = $props();

  let host: HTMLDivElement;
  let crepe = $state<Crepe | null>(null);
  let session = $state<FolioSession | null>(null);
  let error = $state('');
  const ready = $derived(crepe !== null || session !== null);
  function handles(id: string) {
    return folio ? id in FOLIO_COMMANDS : id in MARKDOWN_ACTIONS;
  }
  function run(id: string) {
    if (session) {
      session.run(FOLIO_COMMANDS[id]);
      return;
    }
    const action = MARKDOWN_ACTIONS[id];
    if (crepe && action) crepe.editor.action(action);
  }
  async function open(): Promise<() => void> {
    const body = tUi('onboarding.practice.body');
    if (folio) {
      const { createFolioSession } = await import('$lib/editor/folio/session');
      const created = await createFolioSession({
        parent: host,
        state: new Uint8Array(),
        markdown: body,
        selectionToolbar: false
      });
      session = created;
      return () => created.destroy();
    }
    const instance = new Crepe({
      root: host,
      defaultValue: body,
      features: {
        [Crepe.Feature.ImageBlock]: false,
        [Crepe.Feature.BlockEdit]: false,
        [Crepe.Feature.Toolbar]: false,
        [Crepe.Feature.Latex]: false
      }
    });
    useNoteLinkRules(instance.editor);
    await instance.create();
    crepe = instance;
    return () => void instance.destroy();
  }
  onMount(() => {
    let disposed = false;
    let close: (() => void) | undefined;
    let unregister: (() => void) | undefined;
    let promote: (() => void) | undefined;
    const listener: EditorListener = {
      kind: 'markdown',
      host,
      onCommand(id) {
        if (!handles(id)) return false;
        run(id);
        return true;
      }
    };
    void open()
      .then((destroy) => {
        if (disposed) {
          destroy();
          crepe = null;
          return;
        }
        close = destroy;
        unregister = registerEditor(listener);
        promote = () => {
          registerEditor(listener);
        };
        host.addEventListener('focusin', promote);
      })
      .catch((cause) => {
        if (!disposed) error = toErrorMessage(cause);
      });
    return () => {
      disposed = true;
      unregister?.();
      if (promote) host.removeEventListener('focusin', promote);
      close?.();
      crepe = null;
      session = null;
    };
  });
</script>

<div class="overflow-hidden rounded-lg border border-border bg-surface-1">
  <Toolbar
    class="border-b border-border"
    aria-label={tUi('onboarding.preview.toolbar')}
  >
    <ToolbarButton
      holdFocus
      disabled={!ready}
      aria-label={tUi('onboarding.preview.bold')}
      onclick={() => run('editor.markdown.bold')}><Bold /></ToolbarButton
    >
    <ToolbarButton
      holdFocus
      disabled={!ready}
      aria-label={tUi('onboarding.preview.italic')}
      onclick={() => run('editor.markdown.italic')}><Italic /></ToolbarButton
    >
    <ToolbarSeparator />
    <ToolbarButton
      holdFocus
      disabled={!ready}
      aria-label={tUi('onboarding.practice.heading')}
      onclick={() => run('editor.markdown.h1')}><Heading1 /></ToolbarButton
    >
    <ToolbarButton
      holdFocus
      disabled={!ready}
      aria-label={tUi('onboarding.practice.list')}
      onclick={() => run('editor.markdown.bulletList')}><List /></ToolbarButton
    >
  </Toolbar>
  <div
    bind:this={host}
    class="practice-editor mobile-editor"
    class:folio-note={folio}
    data-testid="onboarding-practice"
    aria-busy={!ready}
  ></div>
</div>
{#if error}<p role="alert" class="text-sm text-destructive">{error}</p>{/if}

<style>
  .practice-editor {
    min-height: 12rem;
  }
  .practice-editor :global(.milkdown .ProseMirror) {
    min-height: 12rem;
    padding: 1.25rem;
  }
</style>
