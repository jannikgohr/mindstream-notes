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
import {
  Plugin,
  PluginKey,
  TextSelection,
  type Selection
} from '@milkdown/kit/prose/state';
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
  // Only a text run can hold a marker. Other first children (bold, a link,
  // a list) have no `value` to measure.
  const lineGoesOn =
    marker !== undefined && marker.length === text?.value.length && !lineEnds;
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

// Lucide icons, by name.
const SVG = {
  pencil:
    '<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/>',
  'clipboard-list':
    '<rect width="8" height="4" x="8" y="2" rx="1" ry="1"/><path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/><path d="M12 11h4"/><path d="M12 16h4"/><path d="M8 11h.01"/><path d="M8 16h.01"/>',
  info: '<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>',
  'circle-check': '<circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/>',
  flame:
    '<path d="M12 3q1 4 4 6.5t3 5.5a1 1 0 0 1-14 0 5 5 0 0 1 1-3 1 1 0 0 0 5 0c0-2-1.5-3-1.5-5q0-2 2.5-4"/>',
  check: '<path d="M20 6 9 17l-5-5"/>',
  'circle-question-mark':
    '<circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><path d="M12 17h.01"/>',
  'triangle-alert':
    '<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>',
  x: '<path d="M18 6 6 18"/><path d="m6 6 12 12"/>',
  zap: '<path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"/>',
  bug: '<path d="M12 20v-9"/><path d="M14 7a4 4 0 0 1 4 4v3a6 6 0 0 1-12 0v-3a4 4 0 0 1 4-4z"/><path d="M14.12 3.88 16 2"/><path d="M21 21a4 4 0 0 0-3.81-4"/><path d="M21 5a4 4 0 0 1-3.55 3.97"/><path d="M22 13h-4"/><path d="M3 21a4 4 0 0 1 3.81-4"/><path d="M3 5a4 4 0 0 0 3.55 3.97"/><path d="M6 13H2"/><path d="m8 2 1.88 1.88"/><path d="M9 7.13V6a3 3 0 1 1 6 0v1.13"/>',
  list: '<path d="M3 5h.01"/><path d="M3 12h.01"/><path d="M3 19h.01"/><path d="M8 5h13"/><path d="M8 12h13"/><path d="M8 19h13"/>',
  quote:
    '<path d="M16 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/><path d="M5 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/>'
};

const ICONS: Record<string, keyof typeof SVG> = {
  note: 'pencil',
  abstract: 'clipboard-list',
  summary: 'clipboard-list',
  tldr: 'clipboard-list',
  info: 'info',
  todo: 'circle-check',
  tip: 'flame',
  hint: 'flame',
  important: 'flame',
  success: 'check',
  check: 'check',
  done: 'check',
  question: 'circle-question-mark',
  help: 'circle-question-mark',
  faq: 'circle-question-mark',
  warning: 'triangle-alert',
  caution: 'triangle-alert',
  attention: 'triangle-alert',
  failure: 'x',
  fail: 'x',
  missing: 'x',
  danger: 'zap',
  error: 'zap',
  bug: 'bug',
  example: 'list',
  quote: 'quote',
  cite: 'quote'
};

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

/**
 * The icon stands where the hidden marker would be. Pressing it puts the
 * cursor at the end of the type, which shows the marker again for editing.
 * Right after `]` a typed letter would end the callout.
 *
 * `label` names the type to a screen reader, which doesn't get the hidden
 * marker. Null when the title says it.
 */
function iconWidget(
  name: keyof typeof SVG,
  typeEnd: number,
  label: string | null
): (view: EditorView, getPos: () => number | undefined) => HTMLElement {
  return (view, getPos) => {
    const el = document.createElement('span');
    el.className = 'callout-icon';
    el.dataset.icon = name;
    el.contentEditable = 'false';
    if (label !== null) {
      el.setAttribute('role', 'img');
      el.setAttribute('aria-label', label);
    }
    el.innerHTML = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${SVG[name]}</svg>`;
    el.addEventListener('mousedown', (event) => {
      const pos = getPos();
      const plain =
        event.button === 0 &&
        !event.shiftKey &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.altKey;
      if (pos === undefined || !view.editable || !plain) return;
      event.preventDefault();
      const { doc } = view.state;
      view.dispatch(
        view.state.tr.setSelection(TextSelection.create(doc, pos + typeEnd))
      );
      view.focus();
    });
    return el;
  };
}

/** A callout's first line: `[!type]`, then its title up to the line end. */
interface Header {
  quoteFrom: number;
  quoteTo: number;
  start: number;
  markerEnd: number;
  lineEnd: number;
  paragraphEnd: number;
  type: string;
  hasTitle: boolean;
}

function findHeader(quote: ProseNode, pos: number): Header | null {
  const paragraph = quote.firstChild;
  const text = paragraph?.firstChild;
  // A marked marker, such as inline code, is not one: the serializer keeps it.
  if (paragraph?.type.name !== 'paragraph' || !text?.isText) return null;
  if (text.marks.length > 0) return null;
  const match = CALLOUT_MARKER.exec(text.text ?? '');
  if (!match) return null;
  const next = paragraph.childCount > 1 ? paragraph.child(1) : null;
  const atNodeEnd = match[0].length === text.text?.length;
  if (atNodeEnd && next && next.type.name !== HARD_BREAK) return null;

  // +1 into the blockquote, +1 into its paragraph.
  const start = pos + 2;
  const markerEnd = start + match[0].length;
  const paragraphEnd = start + paragraph.content.size;
  let lineEnd = paragraphEnd;
  paragraph.forEach((child, offset) => {
    if (child.type.name === HARD_BREAK && start + offset < lineEnd) {
      lineEnd = start + offset;
    }
  });
  const title = paragraph.textBetween(markerEnd - start, lineEnd - start);
  return {
    quoteFrom: pos,
    quoteTo: pos + quote.nodeSize,
    start,
    markerEnd,
    lineEnd,
    paragraphEnd,
    type: match[1].toLowerCase(),
    hasTitle: Boolean(title.trim())
  };
}

function findHeaders(doc: ProseNode): Header[] {
  const out: Header[] = [];
  doc.descendants((node, pos) => {
    if (node.type.name === 'blockquote') {
      const header = findHeader(node, pos);
      if (header) out.push(header);
    }
    // Callouts are blocks, so text never needs walking.
    return !node.isTextblock;
  });
  return out;
}

/** Whether the selection touches each header, which shows its marker. */
function revealed(headers: Header[], selection: Selection): boolean[] {
  const { from, to } = selection;
  return headers.map((h) => from <= h.lineEnd && to >= h.start);
}

function draw(
  doc: ProseNode,
  headers: Header[],
  shown: boolean[]
): DecorationSet {
  const out: Decoration[] = [];
  headers.forEach((h, i) => {
    const { type } = h;
    const icon = Object.hasOwn(ICONS, type) ? ICONS[type] : undefined;
    out.push(
      Decoration.node(h.quoteFrom, h.quoteTo, {
        class: 'callout',
        'data-callout': type,
        'data-callout-tone': calloutTone(type)
      })
    );
    // Only a marker with an icon in its place hides: an unknown type would
    // otherwise lose the only sign of what it is.
    const hide = icon && !shown[i];
    if (icon) {
      const label = hide && h.hasTitle ? defaultTitle(type) : null;
      out.push(
        Decoration.widget(h.start, iconWidget(icon, h.type.length + 2, label), {
          side: -1,
          key: `callout-icon-${type}-${label !== null}`
        })
      );
    }
    out.push(
      Decoration.inline(h.start, h.markerEnd, {
        class: hide ? 'callout-marker callout-marker-hidden' : 'callout-marker'
      })
    );
    // Milkdown keeps a soft line break as an inline hardbreak drawn as a
    // space, which would run the body on behind the title.
    if (h.lineEnd < h.paragraphEnd) {
      out.push(
        Decoration.node(h.lineEnd, h.lineEnd + 1, {
          class: 'callout-title-break'
        })
      );
    }
    if (h.hasTitle) {
      out.push(
        Decoration.inline(h.markerEnd, h.lineEnd, { class: 'callout-title' })
      );
    } else {
      out.push(
        Decoration.widget(h.markerEnd, () => titleWidget(defaultTitle(type)), {
          side: 1,
          key: `callout-title-${type}`
        })
      );
    }
  });
  return DecorationSet.create(doc, out);
}

interface CalloutState {
  headers: Header[];
  shown: boolean[];
  set: DecorationSet;
}

const calloutsKey = new PluginKey<CalloutState>('mindstream-callouts');

const sameShown = (a: boolean[], b: boolean[]) =>
  a.length === b.length && a.every((v, i) => v === b[i]);

const hides = (h: Header) => Object.hasOwn(ICONS, h.type);

const modified = (event: MouseEvent | KeyboardEvent) =>
  event.shiftKey || event.ctrlKey || event.metaKey || event.altKey;

/**
 * Where a click on a header whose marker was hidden puts the caret, or null
 * to leave it. The user aimed at the title they saw: a click at its left edge
 * lands right after the marker, where a typed letter would end the callout,
 * and one to the right of a title can land on the next line.
 */
function titleCaret(
  view: EditorView,
  h: Header,
  pos: number,
  event: MouseEvent
): number | null {
  // A title always starts with the space the marker needs.
  if (pos >= h.start && pos <= h.markerEnd) {
    return h.hasTitle ? h.markerEnd + 1 : h.markerEnd;
  }
  if (pos > h.lineEnd && pos < h.quoteTo) {
    const line = view.coordsAtPos(h.lineEnd, -1);
    if (event.clientY < line.bottom) return h.lineEnd;
  }
  return null;
}

/**
 * Draws `> [!type]` blockquotes as callouts while `enabled()` holds. Plugins
 * register after an editor may already be open, so call
 * {@link refreshCallouts} when the answer changes.
 */
export const callouts = (enabled: () => boolean) =>
  $prose(() => {
    const build = (doc: ProseNode, selection: Selection): CalloutState => {
      const headers = enabled() ? findHeaders(doc) : [];
      const shown = revealed(headers, selection);
      return { headers, shown, set: draw(doc, headers, shown) };
    };
    // Headers whose marker was hidden when the mouse went down. By the click
    // the press has moved the caret into the header and shown the marker.
    let pressed: number[] = [];
    const headerAt = (view: EditorView, pos: number) =>
      calloutsKey
        .getState(view.state)
        ?.headers.find((h) => pos >= h.start && pos <= h.lineEnd);
    const moveTo = (view: EditorView, pos: number) =>
      view.dispatch(
        view.state.tr.setSelection(TextSelection.create(view.state.doc, pos))
      );
    return new Plugin<CalloutState>({
      key: calloutsKey,
      state: {
        init: (_, state) => build(state.doc, state.selection),
        apply: (tr, prev, _old, state) => {
          if (tr.docChanged || tr.getMeta(calloutsKey)) {
            return build(state.doc, state.selection);
          }
          if (!tr.selectionSet) return prev;
          const shown = revealed(prev.headers, state.selection);
          if (sameShown(shown, prev.shown)) return prev;
          return { ...prev, shown, set: draw(state.doc, prev.headers, shown) };
        }
      },
      props: {
        decorations: (state) => calloutsKey.getState(state)?.set,
        handleDOMEvents: {
          mousedown: (view) => {
            const state = calloutsKey.getState(view.state);
            pressed = (state?.headers ?? [])
              .filter((h, i) => hides(h) && !state?.shown[i])
              .map((h) => h.start);
            return false;
          }
        },
        handleClick: (view, pos, event) => {
          const hidden = pressed;
          pressed = [];
          if (event.button !== 0 || modified(event)) return false;
          for (const h of calloutsKey.getState(view.state)?.headers ?? []) {
            if (!hidden.includes(h.start)) continue;
            const caret = titleCaret(view, h, pos, event);
            if (caret === null) continue;
            moveTo(view, caret);
            return true;
          }
          return false;
        },
        // With no title the line is the marker alone, and the browser's End
        // goes past the default title to the next line.
        handleKeyDown: (view, event) => {
          const { empty, from } = view.state.selection;
          if (event.key !== 'End' || modified(event) || !empty) return false;
          const h = headerAt(view, from);
          if (!h || h.hasTitle) return false;
          if (from !== h.lineEnd) moveTo(view, h.lineEnd);
          return true;
        },
        // A letter typed right after a marker with no title starts the title,
        // instead of running into the marker and ending the callout. The
        // text then goes to the other handlers, such as auto-pair, which
        // register after this plugin.
        handleTextInput: (view, from, to, text) => {
          const h = headerAt(view, from);
          if (!h || h.hasTitle || from !== to || from !== h.markerEnd) {
            return false;
          }
          if (/^\s/.test(text)) return false;
          // A fold sign belongs to the marker, if it has none yet.
          const unfolded = view.state.doc.textBetween(from - 1, from) === ']';
          if (unfolded && /^[+-]$/.test(text)) return false;
          view.dispatch(view.state.tr.insertText(' ', from));
          const at = from + 1;
          const insert = () => view.state.tr.insertText(text, at);
          const handled = view.someProp('handleTextInput', (f) =>
            f(view, at, at, text, insert)
          );
          if (!handled) view.dispatch(insert());
          return true;
        }
      }
    });
  });

/** Re-ask `enabled()` and redraw. */
export function refreshCallouts(view: EditorView): void {
  view.dispatch(view.state.tr.setMeta(calloutsKey, true));
}
