/**
 * The icon after a note link whose note is not there to open, on the source
 * surface. The link itself stays as written; the icon follows its `)`.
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

const NOTE_LINK = /\]\((mindstream:\/\/note\/[^\s)]+)\)/g;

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
      const end = from + match.index + match[0].length;
      const noteId = parseNoteHref(match[1]);
      if (!noteId || inCodeContext(view.state, end - 1)) continue;
      const target = noteLinkTarget(noteId);
      if (target === 'note') continue;
      builder.add(
        end,
        end,
        Decoration.widget({ widget: new TargetIcon(noteId, target), side: 1 })
      );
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
