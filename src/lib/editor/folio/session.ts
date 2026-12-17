/**
 * A Folio editor on one note: the core, built to Wasm, owns the document,
 * and a CodeMirror view shows it.
 */
import { createFolio, type CreateOptions, type Folio } from 'folio-codemirror';

export interface FolioSessionOptions extends Omit<
  CreateOptions,
  'state' | 'markdown' | 'mentions' | 'uncheckedLinks' | 'hostKeys'
> {
  /** The note's stored state. Folio seeds an empty one from `markdown`,
   *  alike on every device. */
  state: Uint8Array;
  markdown: string;
}

export type FolioSession = Folio;

export async function createFolioSession(
  options: FolioSessionOptions
): Promise<FolioSession> {
  return createFolio({
    ...options,
    // Mentions are links in mindstream, see `yrs_doc::folio` in storage-core.
    mentions: false,
    // A note link's text is a title, which the checkers skip.
    uncheckedLinks: ['mindstream://'],
    // Shortcuts are the hotkey bus's, whose bindings the user can change.
    hostKeys: true,
    // The handle is a grip only; `/` adds blocks.
    blockAdd: false
  });
}
