import type { SourceUndoJSON } from '$lib/editor/source/source-undo';

/** What the source editor stand-in shows, and a way to type into it. */
export const sourceProbe = {
  text: '',
  type: (_value: string): void => {
    throw new Error('the source editor is not mounted');
  },
  /** Typed text the editor has not handed over yet. */
  held: null as string | null,
  undo: null as SourceUndoJSON | null
};
