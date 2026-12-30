import { expect, it } from 'vitest';
import {
  history,
  isolateHistory,
  redo,
  undo,
  undoDepth
} from '@codemirror/commands';
import { EditorState } from '@codemirror/state';
import {
  captureSourceUndo,
  restoreSourceUndo,
  type SourceUndoJSON
} from './source-undo';

function editor(state: EditorState) {
  return {
    get text() {
      return state.doc.toString();
    },
    get state() {
      return state;
    },
    edit(from: number, to: number, insert: string) {
      this.editAll([{ from, to, insert }]);
    },
    editAll(changes: { from: number; to: number; insert: string }[]) {
      state = state.update({
        changes,
        annotations: isolateHistory.of('full')
      }).state;
    },
    run: (command: typeof undo) =>
      command({ state, dispatch: (tr) => (state = tr.state) })
  };
}

const open = (doc: string) =>
  editor(EditorState.create({ doc, extensions: history() }));

function reopen(before: ReturnType<typeof open>, text = before.text) {
  const saved = JSON.parse(
    JSON.stringify(captureSourceUndo(before.state))
  ) as SourceUndoJSON;
  return editor(
    EditorState.create({
      doc: text,
      extensions: restoreSourceUndo(saved, text)
    })
  );
}

it('undoes and redoes what was typed before', () => {
  const before = open('one');
  before.edit(3, 3, ' two');
  before.edit(0, 1, 'O');
  before.run(undo);

  const after = reopen(before);
  after.run(redo);
  expect(after.text).toBe('One two');
  after.run(undo);
  after.run(undo);
  expect(after.text).toBe('one');
});

it('undoes past lines written elsewhere, which stay', () => {
  const before = open('one\ntwo\nthree');
  before.edit(7, 7, ' mine');
  const after = reopen(before, 'zero\none\ntwo mine\nthree\nfour');
  after.run(undo);
  expect(after.text).toBe('zero\none\ntwo\nthree\nfour');
  expect(after.run(undo)).toBe(false);
});

it('drops a step in a line changed elsewhere, and the steps before it', () => {
  const before = open('one\ntwo\nthree');
  before.edit(3, 3, '!');
  before.edit(8, 8, ' mine');
  before.edit(19, 19, '?');
  const after = reopen(before, 'one!\ntwo miPEERne\nthree?');
  expect(undoDepth(after.state)).toBe(1);
  after.run(undo);
  expect(after.text).toBe('one!\ntwo miPEERne\nthree');
});

it.each([
  ['the first line', 0, 4],
  ['the last line', 7, 13],
  ['the start of a line', 4, 5],
  ['the end of a line', 6, 7],
  ['a line with the break after it', 4, 8],
  ['the end of the first line', 2, 3],
  ['parts of two lines', 2, 5]
])('does not put %s back twice when the note was replaced', (_, from, to) => {
  const text = 'one\ntwo\nthree';
  const before = open(text);
  before.edit(from, to, '');
  const after = reopen(before, text);
  expect(after.run(undo)).toBe(false);
  expect(after.text).toBe(text);
});

it.each([
  ['a word that starts like the next line', 'task\na task', 0, 7, ''],
  ['two lines cut down to one', 'cat\ndog', 0, 7, 'cat'],
  ['a word made shorter', 'cats', 0, 4, 'cat'],
  ['lines cut down to one between them', 'one\ntwo\nthree', 0, 13, 'two']
])('does not put back twice %s', (_, text, from, to, insert) => {
  const before = open(text);
  before.edit(from, to, insert);
  const after = reopen(before, text);
  expect(after.run(undo)).toBe(false);
  expect(after.text).toBe(text);
});

it.each([
  ['the rest of a line', 'hello, world', 5, 12, '\n', 'hello, world\n'],
  ['a line beside the one here now', 'old', 0, 3, 'new', 'old\nnew']
])('does not put %s back twice', (_, text, from, to, insert, now) => {
  const before = open(text);
  before.edit(from, to, insert);
  expect(reopen(before, now).run(undo)).toBe(false);
});

it('puts a redone word where it was when lines were added after it', () => {
  const before = open('one');
  before.edit(3, 3, ' two');
  before.run(undo);
  const after = reopen(before, 'one\nthree');
  after.run(redo);
  expect(['one\nthree', 'one two\nthree']).toContain(after.text);
});

it.each([
  ['task\ntasks', 'tasks'],
  ['task\ntasks', 'tasks\nnew'],
  ['task\nbreak\ntasks\ntasks\nend', 'tasks\ntasks']
])(
  'does not undo in a line that looks like the edited one of %j, in %j',
  (text, now) => {
    const before = open(text);
    before.edit(4, 4, 's');
    expect(reopen(before, now).run(undo)).toBe(false);
  }
);

it('reads a line of spaces that came in elsewhere as a blank one', () => {
  const before = open('one\ntwo');
  before.edit(3, 3, '\n');
  const after = reopen(before, 'one\n\ntwo\n   ');
  after.run(undo);
  expect(after.text).toBe('one\n\ntwo\n   ');
});

it.each([
  ['two lines', 'cat\nmiddle\ndog', 3, 3, 's'],
  ['two places that touch', 'cat\ndog', 6, 7, 'G']
])(
  'writes nothing into a line added at the end after changing %s',
  (_, text, from, to, insert) => {
    const before = open(text);
    before.editAll([
      { from, to, insert },
      { from: text.length, to: text.length, insert: 's' }
    ]);
    before.run(undo);
    const after = reopen(before, `${text}\nPEER`);
    after.run(redo);
    expect(after.text.split('\n')).toContain('PEER');
  }
);

it('undoes a new paragraph when another one came in elsewhere', () => {
  const before = open('one\n\ntwo');
  before.edit(3, 3, '\n\nmine');
  const after = reopen(before, 'one\n\nmine\n\ntwo\n\ntheirs');
  after.run(undo);
  expect(after.text).toBe('one\n\ntwo\n\ntheirs');
});

it('reads the line breaks of Windows as the editor does', () => {
  const before = open('one\ntwo\nthree');
  before.edit(13, 13, '!');
  const after = reopen(before, 'one\r\ntwo\nthree!');
  after.run(undo);
  expect(after.text).toBe('one\ntwo\nthree');
});

it('has nothing to keep when nothing was done', () => {
  expect(captureSourceUndo(open('one').state)).toBeNull();
});
