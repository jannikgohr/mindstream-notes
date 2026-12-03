/**
 * y-prosemirror deletes what the schema can't build and drops attributes it
 * lacks on the next edit, and the deletion syncs. These run the editor the
 * app runs (buildCrepe + plugin-collab) against notes a newer version might
 * write, the way NoteEditor guards it.
 */

import { afterEach, describe, expect, it } from 'vitest';
import { editorViewCtx, schemaCtx } from '@milkdown/kit/core';
import type { Schema } from '@milkdown/kit/prose/model';
import { $nodeSchema } from '@milkdown/kit/utils';
import { collabServiceCtx } from '@milkdown/plugin-collab';
import * as Y from 'yjs';
import { buildCrepe, MATH_NODE } from '$lib/editor/crepe-setup';
import {
  createMarkdownSearchBridge,
  createUserMentionBridge,
  createWikilinkBridge
} from '$lib/editor/plugins';
import {
  EDITOR_FRAGMENT,
  findUnknownContent,
  watchUnknownContent,
  type UnknownContent
} from './unknown-content';

type Crepe = ReturnType<typeof buildCrepe>;
const open: Crepe[] = [];
afterEach(async () => {
  for (const crepe of open.splice(0)) await crepe.destroy();
});

/** The node a newer version adds, as that version's schema has it. */
const calloutSchema = $nodeSchema('callout', () => ({
  content: 'block+',
  group: 'block',
  parseDOM: [{ tag: 'aside' }],
  toDOM: () => ['aside', 0],
  parseMarkdown: { match: () => false, runner: () => {} },
  toMarkdown: {
    match: (node) => node.type.name === 'callout',
    runner: (state, node) => {
      state.openNode('blockquote');
      state.next(node.content);
      state.closeNode();
    }
  }
}));

async function editor(
  mathEnabled = true,
  knowsCallout = false
): Promise<Crepe> {
  const host = document.createElement('div');
  document.body.append(host);
  const crepe = buildCrepe({
    host,
    mobile: false,
    mathEnabled,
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
  if (knowsCallout) crepe.editor.use(calloutSchema);
  await crepe.create();
  open.push(crepe);
  return crepe;
}

const schemaOf = (crepe: Crepe): Schema =>
  crepe.editor.action((ctx) => ctx.get(schemaCtx));
const fragmentOf = (doc: Y.Doc) => doc.getXmlFragment(EDITOR_FRAGMENT);

function text(value: string, format?: Record<string, unknown>) {
  const t = new Y.XmlText();
  t.insert(0, value, format);
  return t;
}
function element(name: string, children: (Y.XmlElement | Y.XmlText)[] = []) {
  const el = new Y.XmlElement(name);
  el.insert(0, children);
  return el;
}

/** A note this version made: two paragraphs and a heading. */
function knownNote(): Y.Doc {
  const doc = new Y.Doc();
  const heading = element('heading', [text('title')]);
  heading.setAttribute('level', 2 as unknown as string);
  fragmentOf(doc).insert(0, [
    element('paragraph', [text('before')]),
    heading,
    element('paragraph', [text('after')])
  ]);
  return doc;
}

type Kind = 'node' | 'mark' | 'attribute';

/** What a newer version adds to a note, one kind at a time. */
function addNewer(doc: Y.Doc, kind: Kind) {
  const fragment = fragmentOf(doc);
  if (kind === 'node') {
    fragment.insert(1, [
      element('callout', [element('paragraph', [text('inside')])])
    ]);
  } else if (kind === 'mark') {
    fragment.insert(1, [
      element('paragraph', [text('marked', { highlight: { color: 'red' } })])
    ]);
  } else {
    const heading = fragment.get(1) as Y.XmlElement;
    heading.setAttribute('collapsed', true as unknown as string);
  }
}

const expected: Record<Kind, UnknownContent> = {
  node: { nodes: ['callout'], marks: [], attributes: [] },
  mark: { nodes: [], marks: ['highlight'], attributes: [] },
  attribute: { nodes: [], marks: [], attributes: ['heading.collapsed'] }
};

/** Bind the way NoteEditor does: the watch first, unbinding on a find. */
function bind(crepe: Crepe, doc: Y.Doc) {
  const found: UnknownContent[] = [];
  crepe.editor.action((ctx) => {
    const stop = watchUnknownContent(doc, ctx.get(schemaCtx), (unknown) => {
      ctx.get(collabServiceCtx).disconnect();
      stop();
      found.push(unknown);
    });
    const collab = ctx.get(collabServiceCtx);
    collab.bindDoc(doc);
    collab.connect();
  });
  return found;
}

/** Type at the end of every textblock: an edit of every node. */
function typeEverywhere(crepe: Crepe) {
  crepe.editor.action((ctx) => {
    const view = ctx.get(editorViewCtx);
    const ends: number[] = [];
    view.state.doc.descendants((node, pos) => {
      if (node.isTextblock) ends.push(pos + node.nodeSize - 1);
    });
    const tr = view.state.tr;
    for (const end of ends.reverse()) tr.insertText('!', end);
    view.dispatch(tr);
  });
}

describe('findUnknownContent', () => {
  it.each(['node', 'mark', 'attribute'] as const)(
    'names an unknown %s',
    async (kind) => {
      const schema = schemaOf(await editor());
      const doc = knownNote();
      expect(findUnknownContent(fragmentOf(doc), schema)).toBeNull();
      addNewer(doc, kind);
      expect(findUnknownContent(fragmentOf(doc), schema)).toEqual(
        expected[kind]
      );
    }
  );

  it('reads overlapping marks by name and checks mark attributes', async () => {
    const schema = schemaOf(await editor());
    const doc = new Y.Doc();
    fragmentOf(doc).insert(0, [
      element('paragraph', [
        text('a', { 'link--Ab3+/x9=': { href: 'x', title: null } }),
        // Not y-prosemirror's hash suffix, so a mark of that whole name.
        text('b', { 'link--abc': { href: 'x', title: null } }),
        text('c', { link: { href: 'x', title: null, rel: 'nofollow' } })
      ])
    ]);
    expect(findUnknownContent(fragmentOf(doc), schema)).toEqual({
      nodes: [],
      marks: ['link--abc'],
      attributes: ['link.rel']
    });
  });

  it('knows math only while the math feature is on', async () => {
    const doc = new Y.Doc();
    const math = element(MATH_NODE);
    math.setAttribute('value', 'x^2');
    fragmentOf(doc).insert(0, [element('paragraph', [math])]);
    expect(
      findUnknownContent(fragmentOf(doc), schemaOf(await editor(false)))
    ).toEqual({ nodes: [MATH_NODE], marks: [], attributes: [] });
    expect(
      findUnknownContent(fragmentOf(doc), schemaOf(await editor(true)))
    ).toBeNull();
  });
});

describe('unknown content in a bound note', () => {
  it.each(['node', 'mark', 'attribute'] as const)(
    'binding deletes an unknown %s without the guard',
    async (kind) => {
      const doc = knownNote();
      addNewer(doc, kind);
      const before = fragmentOf(doc).toString();
      const crepe = await editor();
      crepe.editor.action((ctx) => {
        const collab = ctx.get(collabServiceCtx);
        collab.bindDoc(doc);
        collab.connect();
      });
      typeEverywhere(crepe);
      expect(fragmentOf(doc).toString()).not.toContain(
        kind === 'node' ? 'callout' : kind === 'mark' ? 'marked' : 'collapsed'
      );
      expect(before).not.toEqual(fragmentOf(doc).toString());
    }
  );

  it.each(['node', 'mark', 'attribute'] as const)(
    'an unknown %s arriving mid-session unbinds the editor and stays',
    async (kind) => {
      const doc = knownNote();
      const crepe = await editor();
      const found = bind(crepe, doc);

      // Typing before the content arrives reaches the document.
      typeEverywhere(crepe);
      expect(fragmentOf(doc).toString()).toContain('before!');

      const newer = new Y.Doc();
      Y.applyUpdate(newer, Y.encodeStateAsUpdate(doc));
      addNewer(newer, kind);
      const remote = Y.encodeStateAsUpdate(newer, Y.encodeStateVector(doc));
      const writes: unknown[] = [];
      doc.on('update', (_update, origin) => {
        if (origin !== 'remote') writes.push(origin);
      });
      Y.applyUpdate(doc, remote, 'remote');

      expect(found).toEqual([expected[kind]]);
      expect(fragmentOf(doc).toString()).toEqual(fragmentOf(newer).toString());
      // The unbound editor no longer writes to the document.
      typeEverywhere(crepe);
      expect(writes).toEqual([]);
      expect(fragmentOf(doc).toString()).toEqual(fragmentOf(newer).toString());
    }
  );

  it('keeps math a device with math off finds in a note', async () => {
    const doc = knownNote();
    const crepe = await editor(false);
    const found = bind(crepe, doc);
    const newer = new Y.Doc();
    Y.applyUpdate(newer, Y.encodeStateAsUpdate(doc));
    const math = element(MATH_NODE);
    math.setAttribute('value', 'x^2');
    fragmentOf(newer).insert(1, [element('paragraph', [math])]);
    Y.applyUpdate(
      doc,
      Y.encodeStateAsUpdate(newer, Y.encodeStateVector(doc)),
      'remote'
    );
    expect(found).toEqual([{ nodes: [MATH_NODE], marks: [], attributes: [] }]);
    expect(fragmentOf(doc).toString()).toContain('x^2');
  });

  it('binds and edits once the schema knows the content', async () => {
    const doc = knownNote();
    addNewer(doc, 'node');
    const crepe = await editor(true, true);
    expect(findUnknownContent(fragmentOf(doc), schemaOf(crepe))).toBeNull();
    const found = bind(crepe, doc);
    typeEverywhere(crepe);
    expect(found).toEqual([]);
    expect(fragmentOf(doc).toString()).toContain(
      '<callout><paragraph>inside!</paragraph></callout>'
    );
  });
});
