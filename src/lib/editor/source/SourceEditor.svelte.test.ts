import { cleanup, render } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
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
