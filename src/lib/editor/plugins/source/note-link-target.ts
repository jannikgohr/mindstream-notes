/**
 * The icon after a note link whose note is not there to open, on the source
 * surface. The link itself stays as written; the icon goes before its `[`.
 */

import {
  RangeSetBuilder,
  StateEffect,
  type Extension
} from '@codemirror/state';
import {
  Decoration,
  ViewPlugin,
  WidgetType,
  type DecorationSet,
  type EditorView,
  type ViewUpdate
} from '@codemirror/view';
import { parseNoteHref } from '../wikilink-href';
import { followMissingNoteLink, noteLinkTargetIcon } from '../note-link-target';
import {
  noteLinkTarget,
  type NoteLinkTarget
} from '../prose/wikilink/note-resolve';
import { inCodeContext } from './code-context';

/** Dispatch when whether a link's note is there may have changed. */
export const refreshNoteLinkTargets = StateEffect.define<null>();

const NOTE_LINK =
  /\[((?:[^[\]\\\n]|\\.)*)\]\((mindstream:\/\/note\/[^\s)]+)\)/g;
const DELETED = Decoration.mark({ class: 'cm-note-link-deleted' });

class TargetIcon extends WidgetType {
  private destroyers = new WeakMap<HTMLElement, () => void>();

  constructor(
    readonly noteId: string,
    readonly target: Exclude<NoteLinkTarget, 'note'>
  ) {
    super();
  }

  eq(other: TargetIcon): boolean {
    return other.noteId === this.noteId && other.target === this.target;
  }

  toDOM(): HTMLElement {
    const { dom, destroy } = noteLinkTargetIcon(this.noteId, this.target);
    this.destroyers.set(dom, destroy);
    // Keep the caret where it is: the icon only explains.
    dom.addEventListener('mousedown', (event) => event.preventDefault());
    dom.addEventListener('click', (event) => {
      event.preventDefault();
      followMissingNoteLink(this.noteId);
    });
    return dom;
  }

  destroy(dom: HTMLElement): void {
    this.destroyers.get(dom)?.();
  }

  ignoreEvent(): boolean {
    return true;
  }
}

function build(view: EditorView): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>();
  for (const { from, to } of view.visibleRanges) {
    const text = view.state.doc.sliceString(from, to);
    for (const match of text.matchAll(NOTE_LINK)) {
      const start = from + match.index;
      const noteId = parseNoteHref(match[2]);
      if (!noteId || inCodeContext(view.state, start)) continue;
      const target = noteLinkTarget(noteId);
      if (target === 'note') continue;
      builder.add(
        start,
        start,
        Decoration.widget({
          widget: new TargetIcon(noteId, target),
          side: -1
        })
      );
      if (target === 'deleted' && match[1])
        builder.add(start + 1, start + 1 + match[1].length, DELETED);
    }
  }
  return builder.finish();
}

export function sourceNoteLinkTargets(): Extension {
  return ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      constructor(view: EditorView) {
        this.decorations = build(view);
      }
      update(update: ViewUpdate) {
        if (
          update.docChanged ||
          update.viewportChanged ||
          update.transactions.some((tr) =>
            tr.effects.some((effect) => effect.is(refreshNoteLinkTargets))
          )
        ) {
          this.decorations = build(update.view);
        }
      }
    },
    { decorations: (plugin) => plugin.decorations }
  );
}
