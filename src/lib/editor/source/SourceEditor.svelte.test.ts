import { cleanup, render } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { redoSource, undoSource } from './plugin-source-actions';
import { isolateHistory } from '@codemirror/commands';
import SourceEditor from './SourceEditor.svelte';

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it('hands steady typing to the document at least once a second', () => {
  const onInput = vi.fn();
  const { component } = render(SourceEditor, {
    props: { getInitialText: () => '', onInput }
  });
  const view = component.getView();
  if (!view) throw new Error('no editor view');

  // A key every 100 ms keeps resetting the 150 ms debounce.
  for (let key = 0; key < 15; key += 1) {
    view.dispatch({ changes: { from: view.state.doc.length, insert: 'a' } });
    vi.advanceTimersByTime(100);
  }

  expect(onInput).toHaveBeenCalled();
  const [first] = onInput.mock.calls[0];
  expect(first.length).toBeGreaterThanOrEqual(10);
});

it('hands over what was typed right before it closes', () => {
  const onInput = vi.fn();
  const { component, unmount } = render(SourceEditor, {
    props: { getInitialText: () => '', onInput }
  });
  component.getView()!.dispatch({ changes: { from: 0, insert: 'last' } });
  unmount();
  expect(onInput.mock.calls).toEqual([['last']]);
});

it('undoes what was typed here, not what a sync brought', () => {
  const { component } = render(SourceEditor, {
    props: { getInitialText: () => 'one\ntwo\nthree', onInput: vi.fn() }
  });
  const view = component.getView()!;
  view.dispatch({ changes: { from: 7, insert: ' mine' } });
  component.setText('one theirs\ntwo mine\nthree theirs');
  undoSource(view);
  expect(view.state.doc.toString()).toBe('one theirs\ntwo\nthree theirs');
  undoSource(view);
  expect(view.state.doc.toString()).toBe('one theirs\ntwo\nthree theirs');
  redoSource(view);
  expect(view.state.doc.toString()).toBe('one theirs\ntwo mine\nthree theirs');
});

it.each([
  ['', false],
  [' in an editor opened again', true]
])('does not mix an undone word with a synced one%s', (_, again) => {
  const props = { getInitialText: () => 'dog\nend', onInput: vi.fn() };
  const first = render(SourceEditor, { props });
  let { component } = first;
  let view = component.getView()!;
  view.dispatch({ changes: { from: 0, to: 3, insert: 'cat' } });
  view.dispatch({
    changes: { from: 7, insert: '!' },
    annotations: isolateHistory.of('full')
  });
  if (again) {
    const kept = component.captureUndo();
    first.unmount();
    ({ component } = render(SourceEditor, {
      props: {
        ...props,
        getInitialText: () => 'cat\nend!',
        getInitialUndo: () => kept
      }
    }));
    view = component.getView()!;
  }
  component.setText('fox\nend!');
  undoSource(view);
  undoSource(view);
  expect(view.state.doc.toString()).toBe('fox\nend');
  view.dispatch({ changes: { from: 7, insert: '?' } });
  undoSource(view);
  expect(view.state.doc.toString()).toBe('fox\nend');
});

it('undoes a version that was brought back', () => {
  const { component } = render(SourceEditor, {
    props: { getInitialText: () => 'now', onInput: vi.fn() }
  });
  const view = component.getView()!;
  component.setText('before', { undoable: true });
  undoSource(view);
  expect(view.state.doc.toString()).toBe('now');
});
