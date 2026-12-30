<script lang="ts">
  import { untrack } from 'svelte';
  import { sourceProbe } from './source-editor-probe';

  import type { SourceUndoJSON } from '$lib/editor/source/source-undo';

  let {
    getInitialText,
    getInitialUndo,
    onInput
  }: {
    getInitialText: () => string;
    getInitialUndo: () => SourceUndoJSON | null;
    onInput: (value: string) => void;
  } = $props();

  sourceProbe.text = untrack(() => getInitialText());
  sourceProbe.undo = untrack(() => getInitialUndo());
  sourceProbe.type = (value) => {
    sourceProbe.text = value;
    onInput(value);
  };

  export function setText(value: string): void {
    sourceProbe.text = value;
  }
  export function flush(): void {
    if (sourceProbe.held !== null) sourceProbe.type(sourceProbe.held);
    sourceProbe.held = null;
  }
  export function captureUndo(): SourceUndoJSON | null {
    return sourceProbe.undo;
  }
  export function focusEnd(): void {}
  export function getView(): null {
    return null;
  }
</script>
