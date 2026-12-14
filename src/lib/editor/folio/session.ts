/**
 * A Folio editor on one note: the core, built to Wasm, owns the document,
 * and a CodeMirror view shows it.
 */
import { APP_REDO_COMMAND, APP_UNDO_COMMAND } from '$lib/hotkeys/bus.svelte';
import {
  createFolio,
  redraw,
  type CreateOptions,
  type Folio
} from 'folio-codemirror';

/** The hotkey bus's Markdown commands that Folio runs as its own. */
export const FOLIO_COMMANDS: Record<string, string> = {
  [APP_UNDO_COMMAND]: 'undo',
  [APP_REDO_COMMAND]: 'redo',
  'editor.markdown.undo': 'undo',
  'editor.markdown.redo': 'redo',
  'editor.markdown.bold': 'strong',
  'editor.markdown.italic': 'em',
  'editor.markdown.strikethrough': 'strike',
  'editor.markdown.inlineCode': 'code',
  'editor.markdown.link': 'link',
  'editor.markdown.exitBlock': 'exit',
  'editor.markdown.insertAbove': 'open_above',
  'editor.markdown.moveBlockUp': 'move_up',
  'editor.markdown.moveBlockDown': 'move_down',
  'editor.markdown.paragraph': 'paragraph',
  'editor.markdown.h1': 'heading_1',
  'editor.markdown.h2': 'heading_2',
  'editor.markdown.h3': 'heading_3',
  'editor.markdown.h4': 'heading_4',
  'editor.markdown.h5': 'heading_5',
  'editor.markdown.h6': 'heading_6',
  'editor.markdown.bulletList': 'bullet_list',
  'editor.markdown.orderedList': 'numbered_list',
  'editor.markdown.taskList': 'task_list',
  'editor.markdown.codeBlock': 'code_block',
  'editor.markdown.math': 'math_block',
  'editor.markdown.mermaidDiagram': 'diagram',
  'editor.markdown.table': 'table',
  'editor.markdown.imageBlock': 'image'
};

export interface FolioSessionOptions extends Omit<
  CreateOptions,
  'state' | 'markdown' | 'mentions' | 'uncheckedLinks' | 'hostKeys'
> {
  /** The note's stored state. Folio seeds an empty one from `markdown`,
   *  alike on every device. */
  state: Uint8Array;
  markdown: string;
}

export interface FolioSession extends Folio {
  /** Draw pictures again, after the files behind them arrived. */
  redraw(): void;
}

export async function createFolioSession(
  options: FolioSessionOptions
): Promise<FolioSession> {
  const folio = await createFolio({
    ...options,
    // Mentions are links in mindstream, see `yrs_doc::folio` in storage-core.
    mentions: false,
    // A note link's text is a title, which the checkers skip.
    uncheckedLinks: ['mindstream://'],
    // Shortcuts are the hotkey bus's, whose bindings the user can change.
    hostKeys: true
  });
  return {
    ...folio,
    redraw: () => folio.view.dispatch({ effects: redraw.of(null) })
  };
}
