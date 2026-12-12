/**
 * A demo note is stored as the document the editor would settle on (see
 * ./demo-notes.ts), so that opening one writes nothing: a note the user has
 * not touched should not show up as changed and sync again.
 *
 * These run the editor the app runs, on every file under `./demo-notes/`.
 */

import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import type { DemoNote } from '$lib/api/onboarding';
import {
  editorViewCtx,
  getDoc,
  parserCtx,
  schemaCtx,
  serializerCtx
} from '@milkdown/kit/core';
import { collabServiceCtx } from '@milkdown/plugin-collab';
import { prosemirrorToYXmlFragment } from 'y-prosemirror';
import * as Y from 'yjs';
import { buildCrepe } from '$lib/editor/crepe-setup';
import {
  createMarkdownSearchBridge,
  createUserMentionBridge,
  createWikilinkBridge
} from '$lib/editor/plugins';
import { AVAILABLE_LANGUAGES } from '$lib/settings/i18n.svelte';
import {
  demoNotes,
  demoSources,
  parseDemoSource,
  renderDemoNote
} from './demo-notes';

/** Every node a demo note may use: plain Markdown that every version of the
 *  app knows. An editor deletes a node it doesn't know, and the deletion
 *  syncs. Images need attachments, which demo notes don't have. */
const PLAIN_NODES = new Set([
  'paragraph',
  'heading',
  'blockquote',
  'code_block',
  'hr',
  'hardbreak',
  'bullet_list',
  'ordered_list',
  'list_item',
  'table',
  'table_header_row',
  'table_row',
  'table_header',
  'table_cell'
]);

// Every Milkdown editor leaves a 3 s timeout per startup step that nothing
// clears. Fired after this file's environment is gone, it throws, and the
// run fails with every test green. Fake ones are dropped unfired.
beforeAll(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
});
afterAll(() => {
  vi.useRealTimers();
});

function nodeNames(state: number[]): Set<string> {
  const doc = new Y.Doc();
  Y.applyUpdate(doc, Uint8Array.from(state));
  const names = new Set<string>();
  const walk = (node: Y.XmlFragment | Y.XmlElement) => {
    for (const child of node.toArray()) {
      if (child instanceof Y.XmlElement) {
        names.add(child.nodeName);
        walk(child);
      }
    }
  };
  walk(doc.getXmlFragment('prosemirror'));
  doc.destroy();
  return names;
}

/** Open a note's state the way NoteEditor does, with every plugin on, and
 *  count what the editor writes back to the document. */
async function open(
  state: Uint8Array,
  mathEnabled: boolean
): Promise<{ updates: number; markdown: string }> {
  const doc = new Y.Doc();
  Y.applyUpdate(doc, state);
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
  await crepe.create();
  let updates = 0;
  doc.on('update', () => updates++);
  crepe.editor.action((ctx) => {
    const collab = ctx.get(collabServiceCtx);
    collab.bindDoc(doc);
    collab.connect();
    // connect() renders the note, and the plugins answer that render, but
    // y-prosemirror writes their answers back only on the next transaction,
    // whatever the user does first.
    const view = ctx.get(editorViewCtx);
    view.dispatch(view.state.tr);
  });
  const markdown = crepe.editor.action((ctx) =>
    ctx.get(serializerCtx)(ctx.get(editorViewCtx).state.doc)
  );
  await crepe.destroy();
  host.remove();
  doc.destroy();
  return { updates, markdown };
}

describe('the demo-notes directory', () => {
  const rendered = new Map<string, DemoNote[]>();
  beforeAll(async () => {
    for (const lang of AVAILABLE_LANGUAGES)
      rendered.set(lang, await demoNotes(lang));
  });
  it('holds notes, each with an English file to fall back to', () => {
    expect(demoSources('en').length).toBeGreaterThan(0);
    expect(demoSources('xx').map((note) => note.lang)).toEqual(
      demoSources('en').map(() => 'en')
    );
  });

  it.each(AVAILABLE_LANGUAGES)('has every note in %s', (lang) => {
    const notes = demoSources(lang);
    expect(notes.map((note) => note.lang)).toEqual(notes.map(() => lang));
    expect(notes.map((note) => note.slug)).toEqual(
      demoSources('en').map((note) => note.slug)
    );
  });

  it.each(AVAILABLE_LANGUAGES.flatMap((lang) => demoSources(lang)))(
    '$slug in $lang opens without a change and uses plain Markdown',
    async ({ slug, lang }) => {
      const sources = demoSources(lang);
      const note =
        rendered.get(lang)![sources.findIndex((note) => note.slug === slug)];
      for (const node of nodeNames(note.yrsState)) {
        expect(PLAIN_NODES, node).toContain(node);
      }
      for (const mathEnabled of [false, true]) {
        const opened = await open(Uint8Array.from(note.yrsState), mathEnabled);
        expect(opened.updates).toBe(0);
        expect(opened.markdown).toBe(note.body);
      }
    }
  );
});

describe('renderDemoNote', () => {
  it('settles what opening would otherwise change', async () => {
    // The check above would pass for nothing if opening never wrote
    // anything. Unsettled, this text gets a heading id and a trailing
    // paragraph on open.
    const markdown = '# Title\n\n- ends in a list\n';
    const host = document.createElement('div');
    const crepe = buildCrepe({
      host,
      mobile: true,
      mathEnabled: false,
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
    const raw = new Y.Doc();
    crepe.editor.action((ctx) => {
      const node = getDoc(markdown, ctx.get(parserCtx), ctx.get(schemaCtx))!;
      prosemirrorToYXmlFragment(node, raw.getXmlFragment('prosemirror'));
    });
    await crepe.destroy();
    expect(
      (await open(Y.encodeStateAsUpdate(raw), false)).updates
    ).toBeGreaterThan(0);
    const settled = await renderDemoNote(markdown);
    expect((await open(Uint8Array.from(settled.yrsState), false)).updates).toBe(
      0
    );
  });
});

describe('demoSources', () => {
  const files = {
    './demo-notes/welcome/en.md': '---\ntitle: Welcome\n---\n\n# Hi\n',
    './demo-notes/welcome/de.md':
      '---\r\ntitle: Willkommen\r\n---\r\n\r\n# Hallo\r\n',
    './demo-notes/basics/en.md': '---\ntitle: Basics\n---\nText\n'
  };

  it('picks the language, falls back to English and opens welcome first', () => {
    expect(demoSources('de', files)).toEqual([
      {
        slug: 'welcome',
        lang: 'de',
        title: 'Willkommen',
        markdown: '\n# Hallo\n'
      },
      { slug: 'basics', lang: 'en', title: 'Basics', markdown: 'Text\n' }
    ]);
  });

  it('refuses a file outside the rules', () => {
    expect(() =>
      parseDemoSource('/demo-notes/Welcome/en.md', '---\ntitle: A\n---\n')
    ).toThrow(/expected demo-notes/);
    expect(() =>
      parseDemoSource('/demo-notes/welcome/en-GB.md', '---\ntitle: A\n---\n')
    ).toThrow(/expected demo-notes/);
    expect(() =>
      parseDemoSource('/demo-notes/welcome/en.md', '# No front matter\n')
    ).toThrow(/front matter/);
    expect(() =>
      parseDemoSource(
        '/demo-notes/welcome/en.md',
        '---\ntitle: A\nauthor: B\n---\n'
      )
    ).toThrow(/front matter/);
  });
});

describe('demoNotes', () => {
  it.each(AVAILABLE_LANGUAGES)(
    'renders linked notes in %s for the backend',
    async (lang) => {
      const notes = await demoNotes(lang);
      const sources = demoSources(lang);
      expect(notes.map((note) => note.title)).toEqual(
        sources.map((source) => source.title)
      );
      expect(sources[0].slug).toBe('welcome');
      const ids = new Set(notes.map((note) => note.id));
      expect(ids.size).toBe(notes.length);
      for (const note of notes) {
        expect(note.id).toMatch(/^note_[\da-f-]{36}$/);
        expect(note.title).not.toBe('');
        expect(note.yrsState.length).toBeGreaterThan(0);
        expect(note.body).toContain('#');
        expect(note.body).not.toContain('](demo:');
        for (const match of note.body.matchAll(
          /mindstream:\/\/note\/([^\s)]+)/g
        ))
          expect(ids.has(match[1]), `${note.title} links to ${match[1]}`).toBe(
            true
          );
      }
      const sync = notes[sources.findIndex((note) => note.slug === 'sync')];
      expect(notes[0].body).toContain(`mindstream://note/${sync.id}`);
    }
  );

  const files = {
    './demo-notes/welcome/de.md':
      '---\ntitle: Willkommen\n---\n[Sync](demo:sync)\n\n`[Example](demo:missing)`\n',
    './demo-notes/welcome/en.md':
      '---\ntitle: Welcome\n---\n[Sync](demo:sync)\n',
    './demo-notes/sync/en.md': '---\ntitle: Sync\n---\n# Offline edits\n'
  };

  it('links to the English fallback and leaves code examples untouched', async () => {
    const notes = await demoNotes('de', files);
    expect(notes.map((note) => note.title)).toEqual(['Willkommen', 'Sync']);
    expect(notes[0].body).toContain(`mindstream://note/${notes[1].id}`);
    expect(notes[0].body).toContain('`[Example](demo:missing)`');
  });

  it('gives every run its own notes', async () => {
    const first = await demoNotes('en', files);
    const second = await demoNotes('en', files);
    expect(second.map((note) => note.id)).not.toEqual(
      first.map((note) => note.id)
    );
    expect(second[0].body).toContain(`mindstream://note/${second[1].id}`);
  });

  it('links notes to each other and rejects a link to none', async () => {
    const linked = (welcome: string) =>
      demoNotes('en', {
        './demo-notes/welcome/en.md': `---\ntitle: Welcome\n---\n${welcome}\n`,
        './demo-notes/sync/en.md':
          '---\ntitle: Sync\n---\n[Welcome](demo:welcome)\n'
      });
    await expect(linked('[Missing](demo:missing)')).rejects.toThrow(
      'unknown demo note'
    );
    const [welcome, sync] = await linked('[Sync](demo:sync)');
    expect(welcome.body).toContain(`mindstream://note/${sync.id}`);
    expect(sync.body).toContain(`mindstream://note/${welcome.id}`);
  });
});
