/**
 * Boundary-editing tests for the wikilink decoration plugin, driven
 * through a real EditorView so handleKeyDown / handleTextInput run
 * exactly like ProseMirror runs them: a key event first goes to the
 * plugin, and only if unhandled does the default behaviour (caret
 * move, `tr.insertText` with storedMarks) apply.
 *
 * Regression focus: editing at the end of a link's display name. The
 * caret enters editing via ArrowLeft, and every typed character must
 * keep the link mark and keep the boundary pinned — typing the second
 * character used to fall out of the link.
 */

import { beforeEach, describe, expect, it, vi } from 'vitest';
import { Schema, type Node as ProseNode } from '@milkdown/kit/prose/model';
import { EditorState, TextSelection } from '@milkdown/kit/prose/state';
import { EditorView } from '@milkdown/kit/prose/view';
import { wikilinkDecorationPlugin } from './decoration';
import { noteHref } from '../../wikilink-href';
import type { WikilinkBridge } from '../../wikilink-bridge.svelte';
import type { NoteSummary } from '$lib/api';
import { subscribeOpenNoteRequest } from '$lib/stores/open-note-intent.svelte';
import { tree } from '$lib/stores/tree.svelte';

const schema = new Schema({
  nodes: {
    doc: { content: 'block+' },
    paragraph: {
      group: 'block',
      content: 'inline*',
      toDOM: () => ['p', 0]
    },
    text: { group: 'inline' }
  },
  marks: {
    // Mirrors @milkdown/preset-commonmark's link mark, which declares no
    // `inclusive` — so it takes ProseMirror's default, *inclusive*. Modelling
    // it as non-inclusive here hid real boundary bugs: the two behaviours
    // differ in exactly the case this suite exists to pin (what happens to
    // characters typed at the edge of a link).
    link: {
      attrs: { href: {}, title: { default: null } },
      toDOM: (mark) => ['a', { href: mark.attrs.href as string }, 0]
    }
  }
});

const linkMark = schema.mark('link', { href: noteHref('note-1') });

function makeDoc(before: string, title: string, after: string): ProseNode {
  const children: ProseNode[] = [];
  if (before) children.push(schema.text(before));
  children.push(schema.text(title, [linkMark]));
  if (after) children.push(schema.text(after));
  return schema.node('doc', null, [schema.node('paragraph', null, children)]);
}

const stubBridge = { cancel() {} } as unknown as WikilinkBridge;

function makeView(doc: ProseNode): EditorView {
  const host = document.createElement('div');
  document.body.append(host);
  const state = EditorState.create({
    doc,
    plugins: [
      wikilinkDecorationPlugin(stubBridge, { openOnClick: () => false })
    ]
  });
  return new EditorView(host, { state });
}

function setCaret(view: EditorView, pos: number): void {
  view.dispatch(
    view.state.tr.setSelection(TextSelection.create(view.state.doc, pos))
  );
}

/** Dispatch a keydown the way ProseMirror does: plugin first, then the
 *  default behaviour (for arrows: a plain caret move that clears
 *  storedMarks — which is what `tr.setSelection` does). */
function pressKey(view: EditorView, key: 'ArrowLeft' | 'ArrowRight'): void {
  const event = new KeyboardEvent('keydown', { key, cancelable: true });
  const handled = view.someProp('handleKeyDown', (f) => f(view, event));
  if (handled || event.defaultPrevented) return;
  const pos = view.state.selection.from + (key === 'ArrowRight' ? 1 : -1);
  setCaret(view, pos);
}

/** Type text the way ProseMirror does: handleTextInput first, then the
 *  default `tr.insertText` (which honours storedMarks). */
function typeText(view: EditorView, text: string): void {
  for (const char of text) {
    const { from, to } = view.state.selection;
    const deflt = () => view.state.tr.insertText(char, from, to);
    const handled = view.someProp('handleTextInput', (f) =>
      f(view, from, to, char, deflt)
    );
    if (!handled) {
      view.dispatch(deflt());
    }
  }
}

/** The text carrying the link mark, concatenated in doc order. */
function linkedText(view: EditorView): string {
  let out = '';
  view.state.doc.descendants((node) => {
    if (node.isText && node.marks.some((m) => m.type.name === 'link')) {
      out += node.text;
    }
  });
  return out;
}

function paragraphText(view: EditorView): string {
  return view.state.doc.firstChild?.textContent ?? '';
}

beforeEach(() => {
  document.body.innerHTML = '';
});

describe('wikilink boundary editing at the end of the display name', () => {
  // Doc: "ab" + link("Title") + "cd" → link text spans pos 3..8.
  const LINK_END = 1 + 2 + 'Title'.length; // = 8

  function enterEndEditing(): EditorView {
    const view = makeView(makeDoc('ab', 'Title', 'cd'));
    setCaret(view, LINK_END);
    // ArrowLeft at the trailing boundary opts into link-text editing.
    pressKey(view, 'ArrowLeft');
    expect(view.dom.dataset.wikilinkBoundary).toBe('inside');
    expect(view.dom.dataset.wikilinkBoundarySide).toBe('end');
    return view;
  }

  it('keeps the first typed character inside the link', () => {
    const view = enterEndEditing();
    typeText(view, 'x');
    expect(linkedText(view)).toBe('Titlex');
    expect(paragraphText(view)).toBe('abTitlexcd');
    expect(view.dom.dataset.wikilinkBoundary).toBe('inside');
  });

  it('keeps the second typed character inside the link (regression)', () => {
    const view = enterEndEditing();
    typeText(view, 'xy');
    expect(linkedText(view)).toBe('Titlexy');
    expect(paragraphText(view)).toBe('abTitlexycd');
    expect(view.dom.dataset.wikilinkBoundary).toBe('inside');
  });

  it('keeps a longer burst of typing inside the link', () => {
    const view = enterEndEditing();
    typeText(view, ' renamed');
    expect(linkedText(view)).toBe('Title renamed');
    expect(view.dom.dataset.wikilinkBoundary).toBe('inside');
  });

  it('stays in editing mode when the caret reaches the end from inside', () => {
    const view = makeView(makeDoc('ab', 'Title', 'cd'));
    // Caret inside the display name, one character before its end —
    // the position an ArrowRight away from the boundary.
    setCaret(view, LINK_END - 1);
    typeText(view, 'x'); // plain typing inside the link text
    expect(linkedText(view)).toBe('Titlxe');
    // Move to the very end of the display name with the arrow key…
    pressKey(view, 'ArrowRight');
    expect(view.state.selection.from).toBe(LINK_END + 1);
    // …and keep typing: the characters must stay part of the link.
    typeText(view, 'yz');
    expect(linkedText(view)).toBe('Titlxeyz');
    expect(view.dom.dataset.wikilinkBoundary).toBe('inside');
  });

  it('keeps every character inside when editing rests on stored marks alone', () => {
    // Same no-pin state as the plain-link case: only the first character used
    // to stay in the link.
    const view = makeView(makeDoc('ab', 'Title', 'cd'));
    setCaret(view, LINK_END);
    view.dispatch(view.state.tr.setStoredMarks([linkMark]));
    typeText(view, 'xy');
    expect(linkedText(view)).toBe('Titlexy');
  });

  it('ArrowRight at the boundary exits editing and types outside', () => {
    const view = enterEndEditing();
    pressKey(view, 'ArrowRight');
    expect(view.dom.dataset.wikilinkBoundary).toBe('outside');
    typeText(view, 'q');
    expect(linkedText(view)).toBe('Title');
    expect(paragraphText(view)).toBe('abTitleqcd');
  });
});

describe('wikilink boundary editing at the start of the display name', () => {
  const LINK_START = 1 + 2; // = 3

  it('ArrowRight at the leading boundary enters editing and typing stays inside', () => {
    const view = makeView(makeDoc('ab', 'Title', 'cd'));
    setCaret(view, LINK_START);
    pressKey(view, 'ArrowRight');
    expect(view.dom.dataset.wikilinkBoundary).toBe('inside');
    expect(view.dom.dataset.wikilinkBoundarySide).toBe('start');
    typeText(view, 'xy');
    expect(linkedText(view)).toBe('xyTitle');
  });
});

describe('plain (non-note) links', () => {
  // Only note links draw the generated `[[` / `]]`, and the caret transform
  // exists purely to compensate for them — applying it at the edge of an
  // ordinary link rendered the caret a bracket-width off. The *behaviour*
  // (typing at the edge stays out of the link) must survive unchanged.
  const plainMark = schema.mark('link', { href: 'https://example.com' });

  function makePlainLinkDoc(before = 'ab', after = 'cd'): ProseNode {
    const children: ProseNode[] = [];
    if (before) children.push(schema.text(before));
    children.push(schema.text('Title', [plainMark]));
    if (after) children.push(schema.text(after));
    return schema.node('doc', null, [schema.node('paragraph', null, children)]);
  }

  const LINK_START = 3;
  const LINK_END = LINK_START + 'Title'.length;

  function offsetClasses(view: EditorView): string[] {
    return [...view.dom.classList].filter((c) =>
      c.startsWith('wikilink-boundary-')
    );
  }

  it('does not shift the caret at either edge', () => {
    const view = makeView(makePlainLinkDoc());
    setCaret(view, LINK_END);
    expect(offsetClasses(view)).toEqual([]);
    setCaret(view, LINK_START);
    expect(offsetClasses(view)).toEqual([]);
  });

  it('still tracks the boundary so typing behaviour is unchanged', () => {
    const view = makeView(makePlainLinkDoc());
    setCaret(view, LINK_END);
    expect(view.dom.dataset.wikilinkBoundary).toBe('outside');
    expect(view.dom.dataset.wikilinkBoundarySide).toBe('end');
  });

  it('typing after the link does not append to the link text', () => {
    // The paste case: caret parked at the end of a freshly inserted link,
    // nothing after it. Continuing to type must produce plain text.
    const view = makeView(makePlainLinkDoc('ab', ''));
    setCaret(view, LINK_END);
    typeText(view, ' rest');
    expect(linkedText(view)).toBe('Title');
    expect(paragraphText(view)).toBe('abTitle rest');
  });

  it('typing before the link does not prepend to the link text', () => {
    const view = makeView(makePlainLinkDoc('', 'cd'));
    setCaret(view, 1);
    typeText(view, 'zz');
    expect(linkedText(view)).toBe('Title');
    expect(paragraphText(view)).toBe('zzTitlecd');
  });

  // Same opt-in editing the note links get: ArrowLeft at the trailing edge
  // enters link-text editing, and *every* character typed from there belongs
  // to the link — not just the first.
  it('keeps a burst of typing inside the link after opting in', () => {
    const view = makeView(makePlainLinkDoc());
    setCaret(view, LINK_END);
    pressKey(view, 'ArrowLeft');
    expect(view.dom.dataset.wikilinkBoundary).toBe('inside');
    typeText(view, 'xyz');
    expect(linkedText(view)).toBe('Titlexyz');
    expect(paragraphText(view)).toBe('abTitlexyzcd');
  });

  // The caret can be "inside" a link on stored marks alone, with no boundary
  // pin: the pin is dropped whenever something moves the caret (a re-render, a
  // sibling plugin's transaction), while the stored marks survive. Typing then
  // used to put the *first* character in the link — stored marks are still
  // there, so nothing pushed it out — and every one after it outside, because
  // inserting cleared the stored marks and no pin had been established.
  it('keeps every character inside when editing rests on stored marks alone', () => {
    const view = makeView(makePlainLinkDoc());
    setCaret(view, LINK_END);
    view.dispatch(view.state.tr.setStoredMarks([plainMark]));
    typeText(view, 'xy');
    expect(linkedText(view)).toBe('Titlexy');
    expect(paragraphText(view)).toBe('abTitlexycd');
  });

  it('keeps typing inside when the caret reaches the end from inside', () => {
    const view = makeView(makePlainLinkDoc());
    setCaret(view, LINK_END - 1);
    typeText(view, 'x');
    expect(linkedText(view)).toBe('Titlxe');
    pressKey(view, 'ArrowRight');
    typeText(view, 'yz');
    expect(linkedText(view)).toBe('Titlxeyz');
  });
});

describe('note links keep the bracket compensation', () => {
  const LINK_END = 1 + 2 + 'Title'.length;

  it('applies the offset classes at the trailing edge', () => {
    const view = makeView(makeDoc('ab', 'Title', 'cd'));
    setCaret(view, LINK_END);
    expect(view.dom.classList.contains('wikilink-boundary-outside')).toBe(true);
    expect(view.dom.classList.contains('wikilink-boundary-end')).toBe(true);
  });
});

describe('the caret at the start of a note link', () => {
  // The browser's selection is elsewhere while another field has the focus.
  it.each([
    ['ab', true],
    ['', false]
  ])('is before the brackets only after other text: "%s"', (before, is) => {
    const view = makeView(makeDoc(before, 'Title', 'cd'));
    document.getSelection()?.removeAllRanges();
    setCaret(view, 1 + before.length);
    expect(
      view.dom.classList.contains('wikilink-boundary-before-brackets')
    ).toBe(is);
  });

  // A press on the first letter moves the browser's caret behind the brackets
  // and leaves the editor's position as it was, so no transaction follows.
  it.each(['Title', 'A'])(
    'is behind the brackets once the browser puts it into the link: "%s"',
    (title) => {
      const view = makeView(makeDoc('ab', title, 'cd'));
      setCaret(view, 3);
      const link = view.dom.querySelector('.wikilink-note-link')!;
      document.getSelection()!.collapse(link.firstChild, 0);
      document.dispatchEvent(new Event('selectionchange'));
      expect(
        view.dom.classList.contains('wikilink-boundary-before-brackets')
      ).toBe(false);
    }
  );
});

describe('note-link navigation guard', () => {
  // On the Android WebView, following a `mindstream://note/…` anchor
  // white-screens the app. The capture-phase guard must cancel the
  // default navigation for note-link clicks regardless of whether the
  // note is opened.
  it('cancels the default navigation for a note-link anchor click', () => {
    const view = makeView(makeDoc('ab', 'Title', 'cd'));
    const anchor = view.dom.querySelector('a[href]');
    expect(anchor).not.toBeNull();
    const event = new MouseEvent('click', { bubbles: true, cancelable: true });
    anchor!.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
  });

  it('leaves clicks that miss a note link navigable', () => {
    const view = makeView(makeDoc('ab', 'Title', 'cd'));
    const event = new MouseEvent('click', { bubbles: true, cancelable: true });
    view.dom.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(false);
  });
});

describe('a `[[Title]]` typed out', () => {
  it('opens the note edited last, though the paragraph is not drawn again', () => {
    const view = makeView(
      schema.node('doc', null, [
        schema.node('paragraph', null, [schema.text('[[Plan]]')])
      ])
    );
    const row = (id: string, modified: string) =>
      ({ id, title: 'Plan', modified, trashed: false }) as NoteSummary;
    tree.collectionsById = {};
    tree.notesById = {
      a: row('a', '2026-01-01T00:00:00Z'),
      b: row('b', '2026-02-01T00:00:00Z')
    };
    const opened = vi.fn();
    const stop = subscribeOpenNoteRequest((id) => opened(id));
    const click = () => {
      const event = new MouseEvent('click', { ctrlKey: true });
      const target = view.dom.querySelector('.wikilink')!;
      Object.defineProperty(event, 'target', { value: target });
      view.someProp('handleClick', (f) => f(view, 1, event));
    };
    click();
    tree.patchNote('a', row('a', '2026-03-01T00:00:00Z'), true);
    click();
    stop();
    expect(opened.mock.calls.flat()).toEqual(['b', 'a']);
  });
});

describe('the icon of a link whose note is in the trash', () => {
  it('keeps its tooltip when a deletion draws it anew in another paragraph', () => {
    tree.ready = true;
    tree.collectionsById = {};
    tree.notesById = {
      'note-1': { id: 'note-1', title: 'Gone', trashed: true } as NoteSummary
    };
    const line = (text: string) =>
      schema.node('paragraph', null, [schema.text(text)]);
    const last = makeDoc('See ', 'Gone', '').firstChild!;
    const doc = schema.node('doc', null, [
      line('See old'),
      ...['two', 'three', 'four', 'five'].map(line),
      last
    ]);
    const view = makeView(doc);
    const icon = () => view.dom.querySelector('.note-link-target-icon')!;
    const before = icon();
    const cleared = vi.spyOn(HTMLElement.prototype, 'removeEventListener');
    view.dispatch(
      view.state.tr.delete(2, doc.content.size - last.nodeSize + 2)
    );
    const targets = [...cleared.mock.contexts];
    cleared.mockRestore();
    tree.ready = false;
    expect(view.state.doc.childCount).toBe(1);
    expect(icon()).not.toBe(before);
    expect(targets).toContain(before);
    expect(targets).not.toContain(icon());
  });
});
