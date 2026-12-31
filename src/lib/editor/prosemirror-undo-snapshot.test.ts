import { describe, expect, it } from 'vitest';
import * as Y from 'yjs';
import { prosemirrorToYXmlFragment, ySyncPlugin } from 'y-prosemirror';
import { Schema, type Node as ProseNode } from '@milkdown/kit/prose/model';
import { EditorState, TextSelection } from '@milkdown/kit/prose/state';
import { EditorView } from '@milkdown/kit/prose/view';
import {
  closeHistory,
  history,
  redo,
  redoDepth,
  undo,
  undoDepth
} from '@milkdown/kit/prose/history';
import { minimalDocDiff } from './doc-diff';
import {
  captureProseMirrorUndo,
  endUndo,
  restoreProseMirrorUndo,
  undoEndsAtRemoteEdit
} from './prosemirror-undo-snapshot';

const schema = new Schema({
  nodes: {
    doc: { content: 'block+' },
    paragraph: {
      content: 'inline*',
      group: 'block',
      toDOM: () => ['p', 0]
    },
    list: { content: 'paragraph+', group: 'block' },
    item: {
      content: 'paragraph+',
      group: 'block',
      attrs: { checked: { default: false } }
    },
    text: { group: 'inline' }
  },
  marks: { strong: {} }
});

function doc(...paragraphs: string[]): ProseNode {
  return schema.node(
    'doc',
    null,
    paragraphs.map((t) =>
      schema.node('paragraph', null, t ? [schema.text(t)] : [])
    )
  );
}

function editor(start: ProseNode) {
  let state = EditorState.create({ doc: start, plugins: [history()] });
  return {
    get state() {
      return state;
    },
    type(at: number, text: string) {
      state = state.apply(closeHistory(state.tr.insertText(text, at)));
    },
    run(command: typeof undo) {
      return command(state, (tr) => (state = state.apply(tr)));
    },
    load(next: EditorState) {
      state = next;
    }
  };
}

/** The window is unloaded and built again: same document, fresh history. */
function reopen(from: EditorState, current = from.doc) {
  const saved = JSON.parse(JSON.stringify(captureProseMirrorUndo(from)));
  const fresh = editor(current);
  const restore = restoreProseMirrorUndo(fresh.state, saved);
  expect(restore).not.toBeNull();
  fresh.load(fresh.state.apply(restore!));
  return fresh;
}

describe('ProseMirror undo across an unload', () => {
  it('undoes and redoes what was typed before', () => {
    const before = editor(doc('hello'));
    before.type(6, ' world');
    before.type(12, '!');
    before.run(undo);

    const after = reopen(before.state);
    expect(undoDepth(after.state)).toBe(1);
    expect(redoDepth(after.state)).toBe(1);
    after.run(redo);
    expect(after.state.doc.textContent).toBe('hello world!');
    after.run(undo);
    after.run(undo);
    expect(after.state.doc.textContent).toBe('hello');
  });

  it('puts the selection back where the undone edit began', () => {
    const before = editor(doc('ab'));
    before.load(
      before.state.apply(
        before.state.tr.setSelection(TextSelection.create(before.state.doc, 2))
      )
    );
    before.type(2, 'X');
    const after = reopen(before.state);
    after.run(undo);
    expect(after.state.selection.from).toBe(2);
  });

  it('follows an edit made elsewhere while it was unloaded', () => {
    const before = editor(doc('one', 'two'));
    before.type(9, ' more');
    const changed = before.state.tr.insertText('zero ', 1).doc;

    const after = reopen(before.state, changed);
    after.run(undo);
    expect(after.state.doc.textContent).toBe('zero onetwo');
  });

  it('takes no mark off text that was written into it elsewhere', () => {
    const before = editor(doc('one two'));
    const strong = schema.mark('strong');
    before.load(before.state.apply(before.state.tr.addMark(1, 8, strong)));
    const changed = before.state.tr.insertText('PEER', 4).doc;

    const after = reopen(before.state, changed);
    expect(after.run(undo)).toBe(false);
    expect(after.state.doc.eq(changed)).toBe(true);
  });

  it('takes back nothing written into an edit elsewhere, nor what came before it', () => {
    const before = editor(doc('one', 'two'));
    before.type(4, ' mine words');
    before.type(20, '!');
    const changed = before.state.tr.insertText('PEER', 9).doc;

    const after = reopen(before.state, changed);
    after.run(undo);
    expect(after.state.doc.textContent).toBe('one minePEER wordstwo');
    expect(after.run(undo)).toBe(false);
    after.run(redo);
    expect(after.state.doc.textContent).toBe('one minePEER wordstwo!');
  });

  it.each([
    ['a paragraph', doc('task', 'tasks'), 5, doc('tasks')],
    ['a word', doc('cat cats'), 4, doc('cats')],
    [
      'a paragraph beside a new one',
      doc('task', 'tasks'),
      5,
      doc('tasks', 'new')
    ],
    [
      'a paragraph further on',
      doc('task', 'break', 'tasks', 'tasks', 'end'),
      5,
      doc('tasks', 'tasks')
    ]
  ])('leaves %s alone that looks like the edited one', (_, start, at, now) => {
    const before = editor(start);
    before.type(at, 's');
    const after = reopen(before.state, now);
    expect(after.run(undo)).toBe(false);
  });

  it('keeps what was written into an edit that came out as the text before', () => {
    const before = editor(doc('aa'));
    before.load(before.state.apply(before.state.tr.insertText('a', 2, 4)));
    const now = doc('aaPEER');
    const after = reopen(before.state, now);
    after.run(undo);
    expect(after.state.doc.eq(now)).toBe(true);
  });

  it.each([
    ['a word', doc('one two three'), 5, 9, ''],
    ['a paragraph', doc('one', 'two', 'three'), 4, 9, ''],
    ['the start of a list of the same', doc('task', 'a task'), 1, 9, ''],
    ['a word made shorter', doc('cats'), 1, 5, 'cat'],
    ['paragraphs cut down to one', doc('one', 'two', 'three'), 1, 16, 'two']
  ])('does not put back twice %s', (_, start, from, to, insert) => {
    const before = editor(start);
    before.load(
      before.state.apply(before.state.tr.insertText(insert, from, to))
    );
    const after = reopen(before.state, start);
    expect(after.run(undo)).toBe(false);
  });

  it('leaves the letters of a paragraph alone that replaced the edited one', () => {
    const before = editor(doc('x', 'buy milk'));
    before.type(12, 's');
    const after = reopen(before.state, doc('x', 'theirs'));
    expect(after.run(undo)).toBe(false);
  });

  it('leaves a list alone that changed elsewhere', () => {
    const list = (...items: string[]) =>
      schema.node('doc', null, [
        schema.node('list', null, doc(...items).content)
      ]);
    const before = editor(list('task', 'tasks'));
    before.type(6, 's');
    const after = reopen(before.state, list('tasks', 'new'));
    expect(after.run(undo)).toBe(false);
  });

  it('checks no box of an item that took the place of another', () => {
    const items = (...texts: [string, boolean][]) =>
      schema.node(
        'doc',
        null,
        texts.map(([text, checked]) =>
          schema.node('item', { checked }, doc(text).content)
        )
      );
    const before = editor(items(['milk', false], ['eggs', true]));
    before.load(
      before.state.apply(before.state.tr.setNodeAttribute(0, 'checked', true))
    );
    const after = reopen(before.state, items(['eggs and bread', true]));
    expect(after.run(undo)).toBe(false);
  });

  it('does not put a paragraph back beside one with the same text', () => {
    const before = editor(doc('old'));
    before.load(before.state.apply(before.state.tr.insertText('new', 1, 4)));
    const after = reopen(before.state, doc('old', 'new'));
    expect(after.run(undo)).toBe(false);
  });

  it('does not put a paragraph back beside the same text in bold', () => {
    const before = editor(doc('old', 'end'));
    before.load(before.state.apply(before.state.tr.delete(0, 5)));
    const bold = schema.node('paragraph', null, [
      schema.text('old', [schema.mark('strong')])
    ]);
    const { doc: changed } = before.state.tr.insert(5, bold);
    const after = reopen(before.state, changed);
    after.run(undo);
    expect(after.state.doc.eq(changed)).toBe(true);
  });

  it('undoes an edit between two made elsewhere', () => {
    const before = editor(doc('one', 'two', 'three'));
    before.type(9, ' more');
    const changed = before.state.tr
      .insertText(' last', 21)
      .insertText('zero ', 1).doc;
    expect(changed.textContent).toBe('zero onetwo morethree last');

    const after = reopen(before.state, changed);
    after.run(undo);
    expect(after.state.doc.textContent).toBe('zero onetwothree last');
  });

  it('has nothing to restore when nothing was done', () => {
    const fresh = editor(doc('x'));
    expect(captureProseMirrorUndo(fresh.state)).toBeNull();
  });
});

it('undoes nothing written elsewhere into an open note', () => {
  const note = new Y.Doc();
  const shared = note.getXmlFragment('prosemirror');
  prosemirrorToYXmlFragment(doc('old'), shared);
  const view = new EditorView(document.createElement('div'), {
    state: EditorState.create({
      schema,
      plugins: [ySyncPlugin(shared), history(), undoEndsAtRemoteEdit()]
    })
  });
  const { tr } = view.state;
  view.dispatch(tr.replaceWith(0, tr.doc.content.size, doc('mine').children));
  expect(undoDepth(view.state)).toBe(1);

  const peer = new Y.Doc();
  Y.applyUpdate(peer, Y.encodeStateAsUpdate(note));
  const theirs = new Y.XmlElement('paragraph');
  theirs.insert(0, [new Y.XmlText('PEER')]);
  peer.getXmlFragment('prosemirror').push([theirs]);
  Y.applyUpdate(note, Y.encodeStateAsUpdate(peer));
  undo(view.state, view.dispatch);
  expect(view.state.doc.eq(doc('mine', 'PEER'))).toBe(true);

  view.dispatch(view.state.tr.insertText('!', 5));
  undo(view.state, view.dispatch);
  expect(view.state.doc.eq(doc('mine', 'PEER'))).toBe(true);
  view.destroy();
});

it('undoes nothing from before a version was brought back', () => {
  const open = editor(doc('cat dog'));
  open.load(open.state.apply(open.state.tr.insertText('Hi', 1, 8)));
  const { from, to, slice } = minimalDocDiff(open.state.doc, doc('Here I am'))!;
  const tr = open.state.tr.replace(from, to, slice);
  tr.setMeta('addToHistory', false);
  open.load(open.state.apply(endUndo(open.state, tr)));
  open.run(undo);
  expect(open.state.doc.textContent).toBe('Here I am');
  open.type(10, '!');
  open.run(undo);
  expect(open.state.doc.textContent).toBe('Here I am');
});
