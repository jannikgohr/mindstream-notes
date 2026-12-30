<script lang="ts">
  import { untrack } from 'svelte';
  import { sourceProbe } from './source-editor-probe';

  let {
    getInitialText,
    onInput
  }: { getInitialText: () => string; onInput: (value: string) => void } =
    $props();

  sourceProbe.text = untrack(() => getInitialText());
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
  export function focusEnd(): void {}
  export function getView(): null {
    return null;
  }
</script>
