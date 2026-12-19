import { EditorSelection, type Text } from '@codemirror/state';
import { EditorView } from '@codemirror/view';

/**
 * Where a Folio note is scrolled to: the block at the top of its pane, and
 * how far below the pane's top it starts (negative when it starts above). A
 * pixel offset alone doesn't hold for a new view, which estimates the
 * heights of lines it hasn't drawn yet. A block, not a line: a table or
 * code block is one widget over several lines. The block's text finds it
 * again after edits that came in while the tab was hidden.
 */
export interface ScrollAnchor {
  pos: number;
  below: number;
  text: string;
}

/** Null at the top of the note. */
export function scrollAnchor(
  view: EditorView,
  pane: HTMLElement
): ScrollAnchor | null {
  if (pane.scrollTop === 0) return null;
  const paneTop = pane.getBoundingClientRect().top;
  const block = view.lineBlockAtHeight(paneTop - view.documentTop);
  // Measured as scrollIntoView will, which can differ from the block's top.
  const at =
    view.coordsAtPos(block.from, 1)?.top ?? view.documentTop + block.top;
  const text = view.state.doc.sliceString(block.from, block.to);
  return { pos: block.from, below: at - paneTop, text };
}

/** The start of the block with the anchor's text nearest to its position,
 *  or the position itself when no block has that text. `blockAt` gives the
 *  block around a position, which can be a widget over several lines. */
export function anchorPos(
  doc: Text,
  anchor: ScrollAnchor,
  blockAt: (pos: number) => { from: number; to: number } = (pos) =>
    doc.lineAt(pos)
): number {
  const pos = Math.min(anchor.pos, doc.length);
  const { text } = anchor;
  if (!text) return pos;
  const holds = (from: number) => {
    const block = blockAt(from);
    return (
      block.from === from &&
      block.to === from + text.length &&
      doc.sliceString(from, block.to) === text
    );
  };
  // Edits above can leave the position inside its own block.
  const at = doc.lineAt(pos);
  if (holds(at.from)) return at.from;
  for (let step = 1; step < doc.lines; step++) {
    for (const n of [at.number - step, at.number + step]) {
      if (n < 1 || n > doc.lines) continue;
      const { from } = doc.line(n);
      if (holds(from)) return from;
    }
  }
  return pos;
}

export function scrollToAnchor(view: EditorView, anchor: ScrollAnchor) {
  const pos = anchorPos(view.state.doc, anchor, (at) => view.lineBlockAt(at));
  view.dispatch({
    effects: EditorView.scrollIntoView(EditorSelection.cursor(pos, 1), {
      y: 'start',
      yMargin: anchor.below
    })
  });
}
