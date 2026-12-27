import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { Schema } from '@milkdown/kit/prose/model';
import { EditorState, TextSelection } from '@milkdown/kit/prose/state';
import { EditorView } from '@milkdown/kit/prose/view';
import { dispatchReselectOncePerFrame } from './list-item-reselect';

const schema = new Schema({
  nodes: {
    doc: { content: 'paragraph' },
    paragraph: { content: 'text*', toDOM: () => ['p', 0] },
    text: {}
  },
  marks: { strong: { toDOM: () => ['strong', 0] } }
});

let view: EditorView;
let nextFrame: () => void;

beforeEach(() => {
  let callbacks: FrameRequestCallback[] = [];
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) =>
    callbacks.push(callback)
  );
  nextFrame = () => callbacks.splice(0).forEach((callback) => callback(0));
  callbacks = [];
  view = new EditorView(document.createElement('div'), {
    state: EditorState.create({
      doc: schema.node('doc', null, [
        schema.node('paragraph', null, [schema.text('some text')])
      ])
    }),
    dispatchTransaction: dispatchReselectOncePerFrame()
  });
});

afterEach(() => {
  view.destroy();
  vi.unstubAllGlobals();
});

/** What a list item sends: the selection the editor has already. */
const reselect = () => {
  const { doc, selection, tr } = view.state;
  return tr.setSelection(
    TextSelection.create(doc, selection.anchor, selection.head)
  );
};
/** Whether dispatching `tr` reached the editor. */
const applies = (tr: Parameters<EditorView['dispatch']>[0]) => {
  const before = view.state;
  view.dispatch(tr);
  return view.state !== before;
};

it('applies the first reselect of a frame and drops the rest', () => {
  expect(applies(reselect())).toBe(true);
  expect(applies(reselect())).toBe(false);
  expect(applies(reselect())).toBe(false);
  nextFrame();
  expect(applies(reselect())).toBe(true);
});

it('applies a reselect after any other change in the frame', () => {
  applies(reselect());
  applies(view.state.tr.insertText('a', 1));
  expect(applies(reselect())).toBe(true);
});

it('drops nothing that does more than set the same selection', () => {
  applies(reselect());
  const more = [
    () => view.state.tr.insertText('a', 1),
    () => view.state.tr.setSelection(TextSelection.atEnd(view.state.doc)),
    () => reselect().setMeta('refresh', true),
    () => reselect().scrollIntoView(),
    () => reselect().setStoredMarks([schema.mark('strong')]),
    () => view.state.tr
  ];
  for (const tr of more) {
    applies(reselect());
    expect(applies(tr())).toBe(true);
  }
});
