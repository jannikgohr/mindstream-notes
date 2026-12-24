<script lang="ts">
  import { onMount } from 'svelte';
  import '$lib/editor/crepe-theme.css';
  import { Crepe } from '@milkdown/crepe';
  import { Bold, Italic, Heading1, List } from '@lucide/svelte';
  import { useNoteLinkRules } from '$lib/editor/note-link-schema';
  import { registerEditor, type EditorListener } from '$lib/hotkeys/bus.svelte';
  import { MARKDOWN_ACTIONS } from '$lib/hotkeys/markdown-actions';
  import {
    Toolbar,
    ToolbarButton,
    ToolbarSeparator
  } from '$lib/components/ui/toolbar';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { toErrorMessage } from '$lib/api/errors';

  let host: HTMLDivElement;
  let crepe = $state<Crepe | null>(null);
  let error = $state('');
  function run(id: string) {
    const action = MARKDOWN_ACTIONS[id];
    if (crepe && action) crepe.editor.action(action);
  }
  onMount(() => {
    let disposed = false;
    let unregister: (() => void) | undefined;
    let promote: (() => void) | undefined;
    const instance = new Crepe({
      root: host,
      defaultValue: tUi('onboarding.practice.body'),
      features: {
        [Crepe.Feature.ImageBlock]: false,
        [Crepe.Feature.BlockEdit]: false,
        [Crepe.Feature.Toolbar]: false,
        [Crepe.Feature.Latex]: false
      }
    });
    useNoteLinkRules(instance.editor);
    void instance
      .create()
      .then(async () => {
        if (disposed) {
          await instance.destroy();
          return;
        }
        const listener: EditorListener = {
          kind: 'markdown',
          host,
          onCommand(id) {
            if (!MARKDOWN_ACTIONS[id]) return false;
            run(id);
            return true;
          }
        };
        unregister = registerEditor(listener);
        promote = () => {
          registerEditor(listener);
        };
        host.addEventListener('focusin', promote);
        crepe = instance;
      })
      .catch((cause) => {
        if (!disposed) error = toErrorMessage(cause);
      });
    return () => {
      disposed = true;
      unregister?.();
      if (promote) host.removeEventListener('focusin', promote);
      if (crepe) void instance.destroy();
      crepe = null;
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
      disabled={!crepe}
      aria-label={tUi('onboarding.preview.bold')}
      onclick={() => run('editor.markdown.bold')}><Bold /></ToolbarButton
    >
    <ToolbarButton
      holdFocus
      disabled={!crepe}
      aria-label={tUi('onboarding.preview.italic')}
      onclick={() => run('editor.markdown.italic')}><Italic /></ToolbarButton
    >
    <ToolbarSeparator />
    <ToolbarButton
      holdFocus
      disabled={!crepe}
      aria-label={tUi('onboarding.practice.heading')}
      onclick={() => run('editor.markdown.h1')}><Heading1 /></ToolbarButton
    >
    <ToolbarButton
      holdFocus
      disabled={!crepe}
      aria-label={tUi('onboarding.practice.list')}
      onclick={() => run('editor.markdown.bulletList')}><List /></ToolbarButton
    >
  </Toolbar>
  <div
    bind:this={host}
    class="practice-editor mobile-editor"
    data-testid="onboarding-practice"
    aria-busy={!crepe}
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
