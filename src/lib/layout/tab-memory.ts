import { getContext } from 'svelte';
import type { InkPlace } from '$lib/ink/view-transform';
import type { PdfPlace } from '$lib/pdf/viewer-zoom';

/**
 * What a note tab keeps for its editor, which is built anew after the tab
 * hibernated. It lives as long as the tab.
 */
export interface TabMemory {
  pdfPlace?: PdfPlace;
  inkPlace?: InkPlace;
  /** Called when the tab is back in the page, also in another place. */
  shown?: () => void;
}

const KEY = Symbol('tab-memory');

/** For the `context` of what a tab mounts. */
export function tabMemoryContext(memory: TabMemory): Map<symbol, TabMemory> {
  return new Map([[KEY, memory]]);
}

/** Undefined for an editor that is not in a tab, as on a phone. */
export function tabMemory(): TabMemory | undefined {
  return getContext<TabMemory | undefined>(KEY);
}
