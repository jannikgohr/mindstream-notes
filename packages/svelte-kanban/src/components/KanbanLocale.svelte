<script module lang="ts">
  import * as kanbanWords from '@svar-ui/kanban-locales';
  import * as coreWords from '@svar-ui/core-locales';
  import { getPriorityOptions } from '../defaults.js';

  const pick = (words: Record<string, object>, language: string) =>
    words[language] ?? words.en;

  /**
   * The priority options in `language`. Pass them as the card shape's
   * priority data, so badges and filters match the card editor's words.
   */
  export function localizedPriorityOptions(language: string) {
    const words = (
      pick(kanbanWords, language) as { kanban: Record<string, string> }
    ).kanban;
    return getPriorityOptions().map((option) => ({
      ...option,
      label: words[option.label] ?? option.label
    }));
  }
</script>

<script lang="ts">
  import type { Snippet } from 'svelte';
  import { Locale } from '@svar-ui/svelte-core';

  /**
   * Puts the board, its card editor and its card menu in `language`, or in
   * English when svar has no words for it. svar reads the words once when it
   * mounts, so key this on the language to switch. `newCardLabel` is the title
   * a new card starts with, which svar's words lack.
   */
  let {
    language,
    newCardLabel,
    children
  }: { language: string; newCardLabel: string; children: Snippet } = $props();

  const words = $derived({
    ...pick(coreWords, language),
    kanban: {
      ...(pick(kanbanWords, language) as { kanban: object }).kanban,
      'New card': newCardLabel
    }
  });
</script>

<Locale {words}>
  {@render children()}
</Locale>
