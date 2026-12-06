/**
 * Callouts: a blockquote whose first line starts with `[!type]`, as Obsidian
 * and GitHub write them.
 *
 * The document keeps an ordinary blockquote. Drawing it as a callout is only
 * decoration, so a note never holds a node an app without the Callouts plugin
 * would lack, and turning the plugin off shows plain blockquotes again.
 *
 * The serializer half is not optional: mdast escapes every `[` in text, so
 * without {@link calloutBlockquoteHandler} the first save rewrites `[!note]`
 * to `\[!note]` and the note stops being a callout everywhere else.
 */

import type { Node as ProseNode } from '@milkdown/kit/prose/model';
import { Plugin, PluginKey } from '@milkdown/kit/prose/state';
import {
  Decoration,
  DecorationSet,
  type EditorView
} from '@milkdown/kit/prose/view';
import { $prose } from '@milkdown/kit/utils';
import { defaultHandlers, type Handle } from 'mdast-util-to-markdown';

/**
 * `[!type]`, then an optional fold sign, at the very start of the quote. It
 * must end the line or be followed by a space: unescaped, `[!x]:` would start
 * a link definition.
 */
export const CALLOUT_MARKER = /^\[!([A-Za-z][\w-]*)\]([+-]?)(?=\s|$)/;

export type CalloutTone =
  | 'info'
  | 'accent'
  | 'success'
  | 'warning'
  | 'destructive'
  | 'neutral';

const TONES: Record<string, CalloutTone> = {
  note: 'info',
  info: 'info',
  todo: 'info',
  abstract: 'info',
  summary: 'info',
  tldr: 'info',
  tip: 'accent',
  hint: 'accent',
  important: 'accent',
  example: 'accent',
  success: 'success',
  check: 'success',
  done: 'success',
  question: 'warning',
  help: 'warning',
  faq: 'warning',
  warning: 'warning',
  caution: 'warning',
  attention: 'warning',
  failure: 'destructive',
  fail: 'destructive',
  missing: 'destructive',
  danger: 'destructive',
  error: 'destructive',
  bug: 'destructive',
  quote: 'neutral',
  cite: 'neutral'
};

/** Unknown types look like a note, as in Obsidian. */
export function calloutTone(type: string): CalloutTone {
  const key = type.toLowerCase();
  return Object.hasOwn(TONES, key) ? TONES[key] : 'info';
}

/* --- serialize ------------------------------------------------------------ */

interface MdastText {
  type: 'text';
  value: string;
}
interface MdastParent {
  type: string;
  children?: unknown[];
}

/**
 * Writes a blockquote's leading `[!type]` as raw text instead of letting the
 * text handler escape its `[`. Passed in remark-stringify's `handlers`, which
 * win over the defaults.
 */
export const calloutBlockquoteHandler: Handle = (node, parent, state, info) => {
  const quote = node as MdastParent;
  const paragraph = quote.children?.[0] as MdastParent | undefined;
  const text = paragraph?.children?.[0] as MdastText | undefined;
  const marker =
    paragraph?.type === 'paragraph' && text?.type === 'text'
      ? CALLOUT_MARKER.exec(text.value)?.[0]
      : undefined;
  // `$` in the marker only means the end of this text node; the line may go on.
  // Milkdown writes a soft line break as a `\n` text node.
  const next = paragraph?.children?.[1] as
    | { type: string; value?: string }
    | undefined;
  const lineEnds =
    !next ||
    next.type === 'break' ||
    (next.type === 'text' && next.value?.startsWith('\n'));
  const lineGoesOn = marker?.length === text?.value.length && !lineEnds;
  if (!paragraph || !text || !marker || lineGoesOn) {
    return defaultHandlers.blockquote(node as never, parent, state, info);
  }
  const rest = text.value.slice(marker.length);
  const head = [
    { type: 'html', value: marker },
    ...(rest ? [{ ...text, value: rest }] : [])
  ];
  const copy = {
    ...quote,
    children: [
      {
        ...paragraph,
        children: [...head, ...(paragraph.children ?? []).slice(1)]
      },
      ...(quote.children ?? []).slice(1)
    ]
  };
  return defaultHandlers.blockquote(copy as never, parent, state, info);
};

/* --- decorate ------------------------------------------------------------- */

const HARD_BREAK = 'hardbreak';

/** "my-type" → "My type", the title Obsidian shows when none is given. */
function defaultTitle(type: string): string {
  const words = type.replace(/[-_]+/g, ' ');
  return words.charAt(0).toUpperCase() + words.slice(1).toLowerCase();
}

function titleWidget(label: string): HTMLElement {
  const el = document.createElement('span');
  el.className = 'callout-title callout-default-title';
  el.textContent = label;
  return el;
}

function decorateQuote(quote: ProseNode, pos: number, out: Decoration[]) {
  const paragraph = quote.firstChild;
  const text = paragraph?.firstChild;
  // A marked marker, such as inline code, is not one: the serializer keeps it.
  if (paragraph?.type.name !== 'paragraph' || !text?.isText) return;
  if (text.marks.length > 0) return;
  const match = CALLOUT_MARKER.exec(text.text ?? '');
  if (!match) return;
  const next = paragraph.childCount > 1 ? paragraph.child(1) : null;
  const atNodeEnd = match[0].length === text.text?.length;
  if (atNodeEnd && next && next.type.name !== HARD_BREAK) return;

  const type = match[1].toLowerCase();
  out.push(
    Decoration.node(pos, pos + quote.nodeSize, {
      class: 'callout',
      'data-callout': type,
      'data-callout-tone': calloutTone(type)
    })
  );

  // +1 into the blockquote, +1 into its paragraph.
  const start = pos + 2;
  const markerEnd = start + match[0].length;
  out.push(Decoration.inline(start, markerEnd, { class: 'callout-marker' }));

  let lineEnd = start + paragraph.content.size;
  paragraph.forEach((child, offset) => {
    if (child.type.name === HARD_BREAK && start + offset < lineEnd) {
      lineEnd = start + offset;
    }
  });
  // Milkdown keeps a soft line break as an inline hardbreak drawn as a space,
  // which would run the body on behind the title.
  if (lineEnd < start + paragraph.content.size) {
    out.push(
      Decoration.node(lineEnd, lineEnd + 1, { class: 'callout-title-break' })
    );
  }
  const title = paragraph.textBetween(markerEnd - start, lineEnd - start);
  if (title.trim()) {
    out.push(Decoration.inline(markerEnd, lineEnd, { class: 'callout-title' }));
  } else {
    out.push(
      Decoration.widget(markerEnd, () => titleWidget(defaultTitle(type)), {
        side: 1,
        key: `callout-title-${type}`
      })
    );
  }
}

export function calloutDecorations(doc: ProseNode): DecorationSet {
  const out: Decoration[] = [];
  doc.descendants((node, pos) => {
    if (node.type.name === 'blockquote') decorateQuote(node, pos, out);
    // Callouts are blocks, so text never needs walking.
    return !node.isTextblock;
  });
  return DecorationSet.create(doc, out);
}

const calloutsKey = new PluginKey<DecorationSet>('mindstream-callouts');

/**
 * Draws `> [!type]` blockquotes as callouts while `enabled()` holds. Plugins
 * register after an editor may already be open, so call
 * {@link refreshCallouts} when the answer changes.
 */
export const callouts = (enabled: () => boolean) =>
  $prose(() => {
    const build = (doc: ProseNode) =>
      enabled() ? calloutDecorations(doc) : DecorationSet.empty;
    return new Plugin<DecorationSet>({
      key: calloutsKey,
      state: {
        init: (_, state) => build(state.doc),
        apply: (tr, set) =>
          tr.docChanged || tr.getMeta(calloutsKey) ? build(tr.doc) : set
      },
      props: {
        decorations: (state) => calloutsKey.getState(state)
      }
    });
  });

/** Re-ask `enabled()` and redraw. */
export function refreshCallouts(view: EditorView): void {
  view.dispatch(view.state.tr.setMeta(calloutsKey, true));
}
