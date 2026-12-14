/**
 * A Folio editor on one note: the core, built to Wasm, owns the document,
 * and a CodeMirror view shows it. Built from the package's `folioState`
 * rather than `createFolio`, which hides the core that `run`,
 * `insertMarkdown` and `replaceMarkdown` need until the package offers them.
 */
import { Compartment, EditorSelection, EditorState } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import {
  applyAnswer,
  folioState,
  loadFolio,
  redraw,
  seedUpdate,
  setPeers,
  type FolioCore,
  type FolioOptions,
  type Peer
} from 'folio-codemirror';
import { FolioEditor } from 'folio-codemirror/wasm';

export interface FolioSessionOptions extends FolioOptions {
  parent: HTMLElement;
  /** The note's stored state. Empty for none: `markdown` seeds it. */
  state: Uint8Array;
  markdown: string;
  readOnly: boolean;
  /** The document changed: `local` for this user's own change. */
  onChange(local: boolean): void;
}

export interface FolioSession {
  view: EditorView;
  markdown(): string;
  /** The whole state, or what a replica with `remoteState` lacks. */
  encodeUpdate(remoteState?: Uint8Array): Uint8Array;
  stateVector(): Uint8Array;
  /** Take in an update that came from elsewhere. */
  applyUpdate(update: Uint8Array): void;
  /** Run one of the core's commands, such as `undo` or `strong`. */
  run(command: string): boolean;
  insertMarkdown(markdown: string): boolean;
  /** Make the note read `markdown`, outside the user's undo. */
  replaceMarkdown(markdown: string): boolean;
  setReadOnly(readOnly: boolean): void;
  setPeers(peers: Peer[]): void;
  redraw(): void;
  focus(at?: 'start' | 'end'): void;
  destroy(): void;
}

const readOnlyMode = (on: boolean) => [
  EditorState.readOnly.of(on),
  EditorView.editable.of(!on)
];

export async function createFolioSession(
  options: FolioSessionOptions
): Promise<FolioSession> {
  await loadFolio();
  const editor = FolioEditor.replica();
  // The wasm class answers `any` where the package's interface names types.
  const core = editor as unknown as FolioCore & FolioEditor;
  // A note without state is seeded alike on every device that opens it.
  core.applyUpdate(
    options.state.length > 0 ? options.state : seedUpdate(options.markdown)
  );

  let readOnly = options.readOnly;
  let remote = false;
  let version = core.version();
  const lock = new Compartment();
  const view = new EditorView({
    parent: options.parent,
    state: folioState(core, options, [
      lock.of(readOnlyMode(readOnly)),
      EditorView.updateListener.of(() => {
        const now = core.version();
        if (now === version) return;
        version = now;
        options.onChange(!remote);
      })
    ])
  });

  function answer(run: () => unknown): boolean {
    if (readOnly) return false;
    try {
      applyAnswer(view, run() as Parameters<typeof applyAnswer>[1]);
      return true;
    } catch (err) {
      console.error('[folio] command failed', err);
      return false;
    }
  }

  return {
    view,
    markdown: () => core.markdown(),
    encodeUpdate: (remoteState) => core.encodeUpdate(remoteState),
    stateVector: () => core.stateVector(),
    applyUpdate(update) {
      remote = true;
      try {
        applyAnswer(view, core.applyUpdate(update), false);
      } finally {
        remote = false;
      }
    },
    run: (command) =>
      answer(() =>
        command in core.tools() ? core.runTool(command) : core.command(command)
      ),
    insertMarkdown: (markdown) => answer(() => core.paste(markdown)),
    replaceMarkdown(markdown) {
      if (readOnly || core.markdown() === markdown) return !readOnly;
      // Until the core's `sync_markdown` reaches the web: everything
      // selected and pasted over, which gives the blocks new identities.
      return answer(() => {
        applyAnswer(view, core.select(0, view.state.doc.length));
        return core.paste(markdown);
      });
    },
    setReadOnly(next) {
      if (next === readOnly) return;
      readOnly = next;
      view.dispatch({ effects: lock.reconfigure(readOnlyMode(next)) });
    },
    setPeers: (peers) => setPeers(view, peers),
    redraw: () => view.dispatch({ effects: redraw.of(null) }),
    focus(at) {
      if (at) {
        const pos = at === 'start' ? 0 : view.state.doc.length;
        view.dispatch({ selection: EditorSelection.cursor(pos) });
      }
      view.focus();
    },
    destroy() {
      view.destroy();
      editor.free();
    }
  };
}
