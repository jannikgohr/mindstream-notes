/**
 * Markdown round-trip fidelity through the editor the app runs: the real
 * Crepe setup, its parser and its serializer. The serialized text is what a
 * save stores as the note body, and what history and exports read. Each case
 * pins a bug that shipped once:
 *
 *   - `*` bullets / loose (blank-line-separated) bullet lists   → 925913c
 *   - empty paragraphs leaking a literal `<br />` into markdown → b8e269f
 *   - blank lines vanishing when the note is edited             → fa69619
 *   - trailing blank lines being trimmed away                   → b6d9e61
 *
 * The blank-line mapping is `k empty paragraphs <-> (k + 1) blank lines`; the
 * parse half of that is unit tested in ./plugins/prose/blank-lines.test.ts.
 */

import { afterEach, beforeEach, expect, it } from 'vitest';
import type { Crepe } from '@milkdown/crepe';
import {
  editorViewCtx,
  getDoc,
  parserCtx,
  schemaCtx,
  serializerCtx
} from '@milkdown/kit/core';
import { codeBlockConfig } from '@milkdown/kit/component/code-block';
import { Selection } from '@milkdown/kit/prose/state';
import { buildCrepe } from './crepe-setup';
import {
  createMarkdownSearchBridge,
  createUserMentionBridge,
  createWikilinkBridge
} from './plugins';

let crepe: Crepe;
let host: HTMLElement;

beforeEach(async () => {
  host = document.createElement('div');
  document.body.append(host);
  crepe = buildCrepe({
    host,
    mobile: false,
    mathEnabled: true,
    autoPairEnabled: true,
    mermaidEnabled: true,
    wikilinksEnabled: true,
    wikilinkOpenOnClick: () => true,
    wikilinkBridge: createWikilinkBridge(),
    userMentionsEnabled: true,
    userMentionBridge: createUserMentionBridge(),
    currentUsername: () => 'ada',
    searchBridge: createMarkdownSearchBridge(),
    assetBridge: {
      uploadFile: async () => '',
      resolveUrl: (url) => url,
      invalidate: () => [],
      dispose: () => {}
    }
  });
  await crepe.create();
});

afterEach(async () => {
  await crepe.destroy();
  host.remove();
});

/** Replace the document with `markdown`, parsed the way a restore is. */
function load(markdown: string) {
  crepe.editor.action((ctx) => {
    const view = ctx.get(editorViewCtx);
    const next = getDoc(markdown, ctx.get(parserCtx), ctx.get(schemaCtx));
    if (!next) throw new Error('markdown did not parse');
    view.dispatch(
      view.state.tr.replaceWith(0, view.state.doc.content.size, next.content)
    );
  });
}

function serialize(): string {
  return crepe.editor.action((ctx) =>
    ctx.get(serializerCtx)(ctx.get(editorViewCtx).state.doc)
  );
}

function roundTrip(): string {
  load(serialize());
  return serialize();
}

/** Press Enter `count` times at the end of the document, then type `text`. */
function typeAtEnd(enters: number, text: string) {
  crepe.editor.action((ctx) => {
    const view = ctx.get(editorViewCtx);
    view.dispatch(view.state.tr.setSelection(Selection.atEnd(view.state.doc)));
    for (let i = 0; i < enters; i++) {
      view.someProp('handleKeyDown', (handler) =>
        handler(view, new KeyboardEvent('keydown', { key: 'Enter' }))
      );
    }
    view.dispatch(view.state.tr.insertText(text));
  });
}

it('keeps canonical markdown byte for byte', () => {
  // Tight bullet list + `-` markers + ordered list: the exact shape that used
  // to come back as `* alpha` with a blank line between every item.
  const doc = [
    '# Title',
    '',
    'Para text',
    '',
    '- alpha',
    '- beta',
    '',
    '1. one',
    '2. two',
    '',
    'Closing para'
  ].join('\n');
  load(doc);
  expect(roundTrip()).toBe(`${doc}\n`);
});

it('keeps a document ending in a list stable', () => {
  const doc = ['# Title', '', '- alpha', '- beta'].join('\n');
  load(doc);
  // ProseMirror may keep a structural trailing paragraph after a list, which
  // serializes to one extra blank line. The content itself stays untouched.
  const first = roundTrip();
  expect(first.startsWith(doc)).toBe(true);
  expect(first).not.toContain('<br');
  expect(first).not.toContain('* alpha');
  expect(roundTrip()).toBe(first);
});

it('never serializes empty paragraphs to a literal <br />', () => {
  load('Start');
  typeAtEnd(3, 'End');
  expect(serialize()).not.toContain('<br');
});

it('keeps blank lines added in the editor through later edits', () => {
  load('Start');
  // Enter x3 leaves two empty paragraphs → k + 1 = 3 blank lines.
  typeAtEnd(3, 'End');
  expect(serialize()).toMatch(/\n\n\n\nEnd/);
  expect(roundTrip()).toMatch(/\n\n\n\nEnd/);
  typeAtEnd(0, '!');
  expect(roundTrip()).toMatch(/\n\n\n\nEnd!/);
});

it('keeps trailing blank lines without accumulating them', () => {
  load('Body text\n\n\n\n');
  const first = roundTrip();
  expect(first).toBe('Body text\n\n\n\n');
  expect(roundTrip()).toBe(first);
});

it('adds no trailing blank line to a document without one', () => {
  load('Plain doc no trailing');
  const first = roundTrip();
  expect(first).toBe('Plain doc no trailing\n');
  expect(roundTrip()).toBe(first);
});

it('keeps an empty task item a task', () => {
  // GFM only reads `- [ ]` as a task when something follows the checkbox, so a
  // half-typed task used to come back as a bullet whose text was the literal
  // `[ ]` — escaped to `- \[ ]`, which could never become a task.
  load(['- [ ]', '- [x]', '- [ ] done later'].join('\n'));
  const first = roundTrip();
  expect(first).not.toContain('\\[');
  expect(first.startsWith('- [ ]\n- [x]\n- [ ] done later')).toBe(true);
  expect(roundTrip()).toBe(first);

  load('- [ ]');
  const item = crepe.editor.action(
    (ctx) => ctx.get(editorViewCtx).state.doc.firstChild?.firstChild
  );
  expect(item?.type.name).toBe('list_item');
  expect(item?.attrs.checked).toBe(false);
  expect(item?.textContent).toBe('');
});

it('keeps a plain text block as written and marks it for its style', () => {
  const doc = [
    '`````plain-text',
    'KEY=pa*ss*_word_\\_<b>',
    '',
    '  ````',
    '# not a heading',
    '`````',
    '',
    '```text',
    'code',
    '```'
  ].join('\n');
  load(doc);
  expect(roundTrip().trimEnd()).toBe(doc);
  expect(host.querySelectorAll('.milkdown-code-block')).toHaveLength(2);
  expect(
    host.querySelectorAll('.milkdown-code-block.plain-text-block')
  ).toHaveLength(1);
});

it('adds its languages to the picker without dropping any', () => {
  const names = crepe.editor.ctx
    .get(codeBlockConfig.key)
    .languages.map((language) => language.name);
  expect(names.slice(0, 3)).toEqual(['plain-text', 'Mermaid', 'C']);
});
