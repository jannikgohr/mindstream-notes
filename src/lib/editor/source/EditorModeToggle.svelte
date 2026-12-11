<script lang="ts">
  /**
   * Single button that cycles a plugin note's editor surface
   * Preview → Source → Split → Preview. It shows the CURRENT mode's icon (like
   * the theme toggle) and advances on click. The note's editor owns the state.
   */
  import { BookText, FileText, Code, Columns2 } from '@lucide/svelte';
  import type { Component } from 'svelte';
  import { ToolbarButton } from '$lib/components/ui/toolbar';
  import { tUi } from '$lib/settings/i18n.svelte';
  import type { EditorViewMode } from './view-mode';

  interface Props {
    value: EditorViewMode;
    previewIcon?: 'default' | 'bookText';
    modeLabels?: Partial<Record<EditorViewMode, string>>;
    /** Advance to the next view mode. */
    onCycle: () => void;
  }
  let {
    value,
    previewIcon = 'default',
    modeLabels = {},
    onCycle
  }: Props = $props();

  const previewIcons: Record<NonNullable<Props['previewIcon']>, Component> = {
    default: FileText,
    bookText: BookText
  };
  const icons = $derived<Record<EditorViewMode, Component>>({
    wysiwyg: previewIcons[previewIcon],
    source: Code,
    split: Columns2
  });
  const Icon = $derived(icons[value]);
  const modeLabel = $derived(modeLabels[value] ?? tUi(`editor.mode.${value}`));
  // e.g. "Editor view mode: Split" — current state; clicking advances.
  const title = $derived(`${tUi('editor.mode.label')}: ${modeLabel}`);
</script>

<ToolbarButton holdFocus {title} aria-label={title} onclick={onCycle}>
  <Icon aria-hidden="true" />
</ToolbarButton>
