/**
 * A Folio editor on one note: the core, built to Wasm, owns the document,
 * and a CodeMirror view shows it.
 */
import { keymap } from '@codemirror/view';
import {
  createFolio,
  redraw,
  seedUpdate,
  type CreateOptions,
  type Folio
} from 'folio-codemirror';

export interface FolioSessionOptions extends Omit<
  CreateOptions,
  'markdown' | 'mentions' | 'hostKeys'
> {
  /** The note's stored state. Empty for none: `markdown` seeds it. */
  state: Uint8Array;
  markdown: string;
}

export interface FolioSession extends Folio {
  /** Draw pictures again, after the files behind them arrived. */
  redraw(): void;
}

/** Mentions are links in mindstream, see `yrs_doc::folio` in storage-core. */
const syntax = { mentions: false };

export async function createFolioSession({
  state,
  markdown,
  extensions,
  ...options
}: FolioSessionOptions): Promise<FolioSession> {
  const folio = await createFolio({
    ...options,
    ...syntax,
    // Undo, redo, bold and italic are the hotkey bus's, whose bindings the
    // user can change. Code and strike have no command there.
    hostKeys: true,
    extensions: [
      keymap.of([
        { key: 'Mod-e', run: () => folio.run('code') },
        { key: 'Mod-Shift-x', run: () => folio.run('strike') }
      ]),
      extensions ?? []
    ]
  });
  // A note without state is seeded alike on every device that opens it.
  folio.applyUpdate(state.length > 0 ? state : seedUpdate(markdown, syntax));
  return {
    ...folio,
    redraw: () => folio.view.dispatch({ effects: redraw.of(null) })
  };
}
