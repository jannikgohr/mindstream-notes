import '$lib/editor/crepe-theme.css';
import { Crepe } from '@milkdown/crepe';
import { editorViewOptionsCtx } from '@milkdown/kit/core';
import { useNoteLinkRules } from '$lib/editor/note-link-schema';
import { dispatchReselectOncePerFrame } from '$lib/editor/plugins';

/** Characters up to which the text is drawn before a "Loading…" could be read. */
const DRAWN_AT_ONCE = 40_000;

export const drawnAtOnce = (...texts: string[]) =>
  texts.reduce((sum, text) => sum + text.length, 0) <= DRAWN_AT_ONCE;

/**
 * Resolves once the page has painted what is on it now. Building an editor for
 * a large note blocks the page for seconds, and nothing new shows until then.
 */
export const painted = () =>
  new Promise<void>((resolve) =>
    requestAnimationFrame(() => setTimeout(resolve))
  );

/** A Crepe for the history window, to be made read-only once it is created. */
export function historyCrepe(root: HTMLElement, markdown: string): Crepe {
  const crepe = new Crepe({ root, defaultValue: markdown });
  useNoteLinkRules(crepe.editor);
  crepe.editor.config((ctx) => {
    ctx.update(editorViewOptionsCtx, (prev) => ({
      ...prev,
      dispatchTransaction: dispatchReselectOncePerFrame()
    }));
  });
  return crepe;
}
