import type { EditorState, Transaction } from '@milkdown/kit/prose/state';
import type { EditorView } from '@milkdown/kit/prose/view';

const setsTheSameSelection = (tr: Transaction, state: EditorState) =>
  tr.selectionSet &&
  !tr.storedMarksSet &&
  !tr.docChanged &&
  tr.isGeneric &&
  !tr.scrolledIntoView &&
  tr.selection.eq(state.selection);

/**
 * `dispatchTransaction` for the editor. Each of Milkdown's list items sets the
 * selection it found once more, a frame after it is first drawn. On opening a
 * note that is a run through every plugin and a layout for each item, seconds
 * for a few thousand. The first of a frame does it for all of them, so the
 * ones after it with nothing in between are dropped.
 */
export function dispatchReselectOncePerFrame() {
  let reselected: EditorState | null = null;
  return function (this: EditorView, tr: Transaction): void {
    const repeats = setsTheSameSelection(tr, this.state);
    if (repeats && this.state === reselected) return;
    this.updateState(this.state.apply(tr));
    if (!repeats) return;
    reselected = this.state;
    requestAnimationFrame(() => (reselected = null));
  };
}
