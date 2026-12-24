/**
 * storage-core renders a Markdown note's body from its Yjs state
 * (`src-tauri/storage-core/src/yrs_doc/markdown.rs`). It has to match what
 * this editor saves byte for byte, or two devices keep rewriting each other's
 * bodies. Both sides check the same cases: an editor document in, the saved
 * Markdown out. The document goes through Yjs and back first, as it does when
 * a note is opened.
 */

import { afterAll, beforeAll, expect, it } from 'vitest';
import type { Crepe } from '@milkdown/crepe';
import { schemaCtx, serializerCtx } from '@milkdown/kit/core';
import {
  prosemirrorToYXmlFragment,
  yXmlFragmentToProseMirrorRootNode
} from 'y-prosemirror';
import * as Y from 'yjs';
import cases from '../../../src-tauri/storage-core/src/yrs_doc/markdown_cases.json';
import { buildCrepe } from './crepe-setup';
import { createMarkdownSearchBridge } from './plugins';
import { trimTrailing } from './trim-trailing';

let crepe: Crepe;

beforeAll(async () => {
  crepe = buildCrepe({
    host: document.createElement('div'),
    mobile: true,
    // The default. A device with math off spells `$` and LaTeX blocks differently.
    mathEnabled: true,
    autoPairEnabled: false,
    mermaidEnabled: false,
    wikilinksEnabled: false,
    wikilinkOpenOnClick: () => false,
    wikilinkBridge: null,
    userMentionsEnabled: false,
    userMentionBridge: null,
    currentUsername: () => null,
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

afterAll(async () => {
  await crepe.destroy();
});

it.each(cases)('$name', ({ doc, markdown }) => {
  const schema = crepe.editor.action((ctx) => ctx.get(schemaCtx));
  const serialize = crepe.editor.action((ctx) => ctx.get(serializerCtx));
  const yDoc = new Y.Doc();
  const fragment = yDoc.getXmlFragment('prosemirror');
  prosemirrorToYXmlFragment(schema.nodeFromJSON(doc), fragment);
  const stored = yXmlFragmentToProseMirrorRootNode(fragment, schema);
  // What NoteEditor saves with `editor.trimTrailing` on, the default.
  expect(trimTrailing(serialize(stored))).toBe(markdown);
});
