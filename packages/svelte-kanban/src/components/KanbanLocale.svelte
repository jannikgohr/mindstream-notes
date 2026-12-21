<script lang="ts">
  import type { Snippet } from 'svelte';
  import { Locale } from '@svar-ui/svelte-core';
  import * as kanbanWords from '@svar-ui/kanban-locales';
  import * as coreWords from '@svar-ui/core-locales';

  /**
   * Puts the board, its card editor and its card menu in `language`, or in
   * English when svar has no words for it. svar reads the words once when it
   * mounts, so key this on the language to switch.
   */
  let { language, children }: { language: string; children: Snippet } =
    $props();

  const pick = (words: Record<string, object>) => words[language] ?? words.en;
</script>

<Locale words={{ ...pick(coreWords), ...pick(kanbanWords) }}>
  {@render children()}
</Locale>
