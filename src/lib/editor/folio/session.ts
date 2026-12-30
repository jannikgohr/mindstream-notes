/**
 * A Folio editor on one note: the core, built to Wasm, owns the document,
 * and a CodeMirror view shows it.
 */
import { EditorView } from '@codemirror/view';
import { mobileToolbarRoom } from '../mobile-toolbar-room';
import {
  attachFolio,
  createFolio,
  type CreateOptions,
  type Folio,
  type FolioEditor
} from 'folio-codemirror';

export interface FolioSessionOptions extends Omit<
  CreateOptions,
  | 'state'
  | 'markdown'
  | 'mentions'
  | 'uncheckedLinks'
  | 'hostKeys'
  | 'extensions'
> {
  /** The note's stored state. Folio seeds an empty one from `markdown`,
   *  alike on every device. */
  state: Uint8Array;
  markdown: string;
}

export type FolioSession = Folio;
export type FolioCore = FolioEditor;

const fixed = {
  // Shortcuts are the hotkey bus's, whose bindings the user can change.
  hostKeys: true,
  // The handle is a grip only; `/` adds blocks.
  blockAdd: false,
  extensions: EditorView.scrollMargins.of(() => ({
    bottom: mobileToolbarRoom()
  }))
} as const;

export async function createFolioSession(
  options: FolioSessionOptions
): Promise<FolioSession> {
  return createFolio({
    ...options,
    // Mentions are links in mindstream, see `yrs_doc::folio` in storage-core.
    mentions: false,
    // A note link's text is a title, which the checkers skip.
    uncheckedLinks: ['mindstream://'],
    ...fixed
  });
}

/** A session on a core a hibernated tab left, which keeps its undo
 *  history. `stored` is applied first, as an update from another device. */
export function attachFolioSession(
  core: FolioCore,
  stored: Uint8Array,
  options: Omit<FolioSessionOptions, 'state' | 'markdown'>
): FolioSession {
  if (stored.length > 0) core.applyUpdate(stored);
  return attachFolio(core, { ...options, ...fixed });
}
