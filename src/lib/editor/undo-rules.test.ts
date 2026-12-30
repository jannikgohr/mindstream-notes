/**
 * The rules of `retained-undo`, run for every kind of note that keeps its
 * history there. A new kind joins the list below. Folio parks its core
 * instead, see `folio/parked-cores.test.ts`.
 */
import { afterEach, describe, expect, it } from 'vitest';
import * as Y from 'yjs';
import {
  updateYFragment,
  yXmlFragmentToProseMirrorRootNode
} from 'y-prosemirror';
import { history, redo, undo } from '@codemirror/commands';
import { EditorState as SourceState } from '@codemirror/state';
import { Schema, type Node } from '@milkdown/kit/prose/model';
import { EditorState } from '@milkdown/kit/prose/state';
import * as prose from '@milkdown/kit/prose/history';
import {
  createKanbanUndoManager,
  readBoardFromYDoc,
  removeCardFromYDoc,
  upsertBoardIntoYDoc
} from '$lib/kanban/kanban-yjs';
import { PDF_ANNOTATIONS_MAP } from '$lib/pdf/types';
import { heldBy } from '$lib/sync/held-state';
import {
  captureYjsUndo,
  loadRetainedYjsUndo,
  type YjsUndoJSON
} from '$lib/sync/yjs-undo-snapshot';
import {
  captureSourceUndo,
  restoreSourceUndo,
  type SourceUndoJSON
} from './source/source-undo';
import {
  captureProseMirrorUndo,
  restoreProseMirrorUndo,
  type ProseMirrorUndoJSON
} from './prosemirror-undo-snapshot';
import {
  endUndoForNote,
  retainUndoOnUnload,
  stashRetainedUndoForNote,
  takeRetainedUndo,
  type UndoCapture
} from './retained-undo';

/** A note as Rust stores it. */
interface Stored {
  yrs_state: number[];
  body: string;
}

interface Editor {
  /** The user removes the item. */
  remove(item: string): void;
  undo(): void;
  redo(): void;
  stored(): Stored;
  capture(): UndoCapture | null;
}

interface Kind {
  name: string;
  /** A note with these items. */
  create(items: string[]): Stored;
  /** What another device makes of it by adding an item at the end. */
  added(note: Stored, item: string): Stored;
  items(note: Stored): string[];
  open(note: Stored, key: string): Promise<Editor>;
}

function yDoc(note: Stored, into = new Y.Doc()): Y.Doc {
  Y.applyUpdate(into, new Uint8Array(note.yrs_state));
  return into;
}

const yStored = (doc: Y.Doc): Stored => {
  // Rust keeps no deleted content.
  const collected = new Y.Doc();
  Y.applyUpdate(collected, Y.encodeStateAsUpdate(doc));
  return { yrs_state: [...Y.encodeStateAsUpdate(collected)], body: '' };
};

/** A kind that undoes with Yjs, over a document `put` adds an item to. */
function yjsKind(
  name: string,
  put: (doc: Y.Doc, item: string) => void,
  read: (doc: Y.Doc) => string[],
  remove: (doc: Y.Doc, item: string) => void,
  manager: (doc: Y.Doc) => Y.UndoManager
): Kind {
  return {
    name,
    create(items) {
      const doc = new Y.Doc();
      for (const item of items) put(doc, item);
      return yStored(doc);
    },
    added(note, item) {
      const doc = yDoc(note);
      put(doc, item);
      return yStored(doc);
    },
    items: (note) => read(yDoc(note)),
    async open(note, key) {
      const kept = await takeRetainedUndo<YjsUndoJSON>(key, note);
      const doc = new Y.Doc();
      const restore = kept && loadRetainedYjsUndo(doc, kept);
      yDoc(note, doc);
      const undoing = manager(doc);
      restore?.(undoing);
      return {
        remove: (item) => remove(doc, item),
        undo: () => void undoing.undo(),
        redo: () => void undoing.redo(),
        stored: () => yStored(doc),
        capture: () => captureYjsUndo(undoing)
      };
    }
  };
}

const board = yjsKind(
  'a board',
  (doc, item) =>
    upsertBoardIntoYDoc(
      doc,
      {
        columns: [{ id: 'list', label: 'List', order: 0 }],
        cards: [{ id: item, label: item, column: 'list', order: 0 }]
      },
      'peer'
    ),
  (doc) => readBoardFromYDoc(doc).cards.map((card) => card.label),
  (doc, item) => removeCardFromYDoc(doc, item),
  createKanbanUndoManager
);

const annotations = (doc: Y.Doc) => doc.getMap(PDF_ANNOTATIONS_MAP);
const pdf = yjsKind(
  'the annotations of a PDF',
  (doc, item) => void annotations(doc).set(item, { id: item }),
  (doc) => [...annotations(doc).keys()],
  (doc, item) => doc.transact(() => annotations(doc).delete(item), 'mine'),
  (doc) =>
    new Y.UndoManager(annotations(doc), { trackedOrigins: new Set(['mine']) })
);

const schema = new Schema({
  nodes: {
    doc: { content: 'paragraph+' },
    paragraph: { content: 'text*' },
    text: {}
  }
});
const paragraph = (text: string) =>
  schema.node('paragraph', null, [schema.text(text)]);
const fragment = (doc: Y.Doc) => doc.getXmlFragment('prosemirror');
const rootOf = (doc: Y.Doc) =>
  yXmlFragmentToProseMirrorRootNode(fragment(doc), schema);
const writeInto = (doc: Y.Doc, root: Node) =>
  updateYFragment(doc, fragment(doc), root, {
    mapping: new Map(),
    isOMark: new Map()
  });

const markdown: Kind = {
  name: 'a Markdown note',
  create(items) {
    const doc = new Y.Doc();
    writeInto(doc, schema.node('doc', null, items.map(paragraph)));
    return yStored(doc);
  },
  added(note, item) {
    const doc = yDoc(note);
    const root = rootOf(doc);
    writeInto(doc, root.copy(root.content.addToEnd(paragraph(item))));
    return yStored(doc);
  },
  items: (note) => {
    const found: string[] = [];
    rootOf(yDoc(note)).forEach((block) => void found.push(block.textContent));
    return found;
  },
  async open(note, key) {
    const doc = yDoc(note);
    let state = EditorState.create({
      doc: rootOf(doc),
      plugins: [prose.history()]
    });
    const dispatch = (tr: typeof state.tr) => {
      state = state.apply(tr);
      if (tr.docChanged) writeInto(doc, state.doc);
    };
    const kept = await takeRetainedUndo<ProseMirrorUndoJSON>(key, note);
    const restore = kept && restoreProseMirrorUndo(state, kept);
    if (restore) dispatch(restore);
    return {
      remove(item) {
        state.doc.forEach((block, pos) => {
          if (block.textContent === item)
            dispatch(state.tr.delete(pos, pos + block.nodeSize));
        });
      },
      undo: () => void prose.undo(state, dispatch),
      redo: () => void prose.redo(state, dispatch),
      stored: () => yStored(doc),
      capture() {
        const history = captureProseMirrorUndo(state);
        return history && { history, held: heldBy(doc) };
      }
    };
  }
};

const text = (body: string): Stored => ({ yrs_state: [], body });
const source: Kind = {
  name: 'a plugin document',
  create: (items) => text(items.join('\n')),
  added: (note, item) => text(`${note.body}\n${item}`),
  items: (note) => note.body.split('\n'),
  async open(note, key) {
    const kept = await takeRetainedUndo<SourceUndoJSON>(key, note);
    let state = SourceState.create({
      doc: note.body,
      extensions: kept ? restoreSourceUndo(kept, note.body) : history()
    });
    const run = (command: typeof undo) =>
      void command({ state, dispatch: (tr) => (state = tr.state) });
    return {
      remove(item) {
        const from = state.doc.toString().indexOf(`${item}\n`);
        state = state.update({
          changes: { from, to: from + item.length + 1 }
        }).state;
      },
      undo: () => run(undo),
      redo: () => run(redo),
      stored: () => text(state.doc.toString()),
      capture() {
        const history = captureSourceUndo(state);
        return history && { history };
      }
    };
  }
};

describe.each([markdown, board, pdf, source])('undo in $name', (kind) => {
  const key = 'editor:note';
  afterEach(() => endUndoForNote('note'));

  /** The items another editor of the note shows after `steps`. */
  async function reopened(note: Stored, ...steps: ('undo' | 'redo')[]) {
    const editor = await kind.open(note, key);
    for (const step of steps) editor[step]();
    return kind.items(editor.stored()).sort();
  }

  /** The note after `one` was removed and its tab was hidden for long. */
  async function removedAndHidden(original: Stored): Promise<Stored> {
    const editor = await kind.open(original, key);
    editor.remove('one');
    expect(kind.items(editor.stored())).toEqual(['two']);
    const release = retainUndoOnUnload(key, editor.capture);
    stashRetainedUndoForNote('note');
    release();
    return editor.stored();
  }

  it('comes back with its tab', async () => {
    const note = await removedAndHidden(kind.create(['one', 'two']));
    expect(await reopened(note, 'undo')).toEqual(['one', 'two']);
  });

  it('comes back with redo', async () => {
    const note = await removedAndHidden(kind.create(['one', 'two']));
    expect(await reopened(note, 'undo', 'redo')).toEqual(['two']);
  });

  it('keeps what was written elsewhere meanwhile', async () => {
    const note = await removedAndHidden(kind.create(['one', 'two']));
    const now = kind.added(note, 'theirs');
    expect(await reopened(now, 'undo')).toEqual(['one', 'theirs', 'two']);
  });

  it('does not come back when the note was replaced', async () => {
    const original = kind.create(['one', 'two']);
    await removedAndHidden(original);
    // As after a change to Can view, where the edit never arrived.
    const editor = await kind.open(original, key);
    expect(kind.items(editor.stored()).sort()).toEqual(['one', 'two']);
    editor.undo();
    expect(kind.items(editor.stored()).sort()).toEqual(['one', 'two']);
  });

  it('ends when the tab closes', async () => {
    const note = await removedAndHidden(kind.create(['one', 'two']));
    endUndoForNote('note');
    expect(await reopened(note, 'undo')).toEqual(['two']);
  });
});
