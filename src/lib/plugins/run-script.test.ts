import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// Runs the shipped `plugins/*/plugin.wasm` through the browser host. The
// settings and the Worker are stand-ins; everything from the context merge
// down is real.
const { settings } = vi.hoisted(() => ({
  settings: {} as Record<string, unknown>
}));
vi.mock('$lib/settings/store.svelte', () => ({
  getSettingValue: (id: string) => settings[id]
}));
const noteIndex = vi.hoisted(
  () => [] as { noteId: string; key: string; json: string }[]
);
vi.mock('$lib/api/plugin-note-data', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api/plugin-note-data')>()),
  noteDataIndex: async () => noteIndex
}));
// The compiler itself is Wasm the unit tests do not build; this engine
// stands in for it behind the real argument handling.
const compile = vi.hoisted(() =>
  vi.fn(
    (source: string, format: string, page?: number, _deadline?: number) => ({
      status: source.includes('#bad') ? 1 : 0,
      output: new TextEncoder().encode(`${format}:${page ?? ''}`),
      stderr: source.includes('#bad') ? 'error: unknown variable: bad\n' : '',
      free() {}
    })
  )
);
vi.mock('./browser-tools', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./browser-tools')>();
  return {
    ...actual,
    loadBrowserTool: async (name: string) =>
      actual.browserProvidesTool(name)
        ? (options: import('./browser-tools').ToolRunOptions) =>
            actual.runTypst({ compile }, options)
        : undefined
  };
});

import {
  handlePluginRequest,
  type PluginRequest,
  type PluginResponse
} from './browser-runtime';
import { bundledWasmManifests } from './bundled-manifests';
import { resetPluginRunner } from './plugin-runner';
import {
  registerPlugin,
  resetPluginRegistry,
  setPluginEnabled
} from './registry.svelte';
import { browserNativeToolStatus, runPluginScript } from './run-script';
import { indexGraph } from './schema-graph';
import type { ViewNode } from './view-schema';
import { tree as liveTree } from '$lib/stores/tree.svelte';

// The real store; the rows here carry only the fields the host reads.
const tree = liveTree as unknown as {
  notesById: Record<string, unknown>;
  collectionsById: Record<string, unknown>;
};

const JOURNAL = 'com.mindstream.journal';
const TEMPLATES = 'com.mindstream.templates.core';
const TYPST = 'com.mindstream.typst';

function note(id: string, title: string, extra: Record<string, unknown> = {}) {
  return {
    id,
    title,
    tags: [],
    trashed: false,
    note_kind: 'markdown',
    parent_collection_id: null,
    created: '2026-01-01T00:00:00Z',
    modified: '2026-01-02T00:00:00Z',
    ...extra
  };
}

const posted: PluginResponse[] = [];
const requests: PluginRequest[] = [];

/** Runs the Worker's handler in-process, behind the clone a real one applies. */
class InlineWorker {
  onmessage: ((event: { data: PluginResponse }) => void) | null = null;
  postMessage(request: PluginRequest) {
    requests.push(request);
    void handlePluginRequest(structuredClone(request), (data) => {
      posted.push(data);
      this.onmessage?.({ data: structuredClone(data) });
    });
  }
  terminate() {}
}

beforeEach(() => {
  vi.stubGlobal('Worker', InlineWorker);
  for (const manifest of bundledWasmManifests()) registerPlugin(manifest);
  tree.collectionsById = {
    root: { id: 'root', name: 'Templates', parent_collection_id: null },
    child: { id: 'child', name: 'Daily', parent_collection_id: 'root' },
    gone: {
      id: 'gone',
      name: 'Old',
      parent_collection_id: null,
      trashed: true
    }
  };
  tree.notesById = {
    z: note('z', 'Zulu', { parent_collection_id: 'child' }),
    a: note('a', 'Alpha', { tags: ['template'] }),
    t: note('t', 'Trashed', { tags: ['template'], trashed: true }),
    g: note('g', 'In trashed folder', {
      tags: ['template'],
      parent_collection_id: 'gone'
    }),
    o: note('o', 'Other')
  };
});
afterEach(() => {
  posted.length = 0;
  requests.length = 0;
  resetPluginRunner();
  vi.unstubAllGlobals();
  resetPluginRegistry();
  for (const key of Object.keys(settings)) delete settings[key];
});

it('runs every bundled Wasm plugin', () => {
  expect(bundledWasmManifests().map((m) => (m as { id: string }).id)).toEqual([
    'com.mindstream.graph',
    'com.mindstream.handwriting',
    JOURNAL,
    TEMPLATES,
    TYPST
  ]);
});

it("starts a call's deadline only after the call before it is done", async () => {
  await Promise.all([
    runPluginScript(TYPST, 'exportDocument', { format: 'typ', body: 'a' }),
    runPluginScript(TYPST, 'exportDocument', { format: 'typ', body: 'b' })
  ]);
  expect(posted.map((message) => Object.keys(message)[1])).toEqual([
    'started',
    'ended',
    'output',
    'started',
    'ended',
    'output'
  ]);
});

it('sends the notes again only after one changed', async () => {
  settings[`plugins.${TEMPLATES}.source-folder`] = 'root';
  settings[`plugins.${TEMPLATES}.source-tag`] = 'template';
  const labels = async () => {
    requests.length = 0;
    const menu = (await runPluginScript(TEMPLATES, 'newFromTemplate', {})) as {
      items: { label: string }[];
    };
    const sent = requests.flatMap((r) => ('call' in r ? [r.call.notes] : []));
    return {
      labels: menu.items.map((item) => item.label),
      sent: sent.map((notes) => notes?.length)
    };
  };
  expect(await labels()).toEqual({ labels: ['Alpha', 'Zulu'], sent: [3] });
  expect(await labels()).toEqual({
    labels: ['Alpha', 'Zulu'],
    sent: [undefined]
  });

  liveTree.patchNote('a', note('a', 'Beta', { tags: ['template'] }) as never);
  expect(await labels()).toEqual({ labels: ['Beta', 'Zulu'], sent: [3] });

  liveTree.patchCollection('child', {
    ...liveTree.collectionsById.child,
    parent_collection_id: null
  });
  expect(await labels()).toEqual({ labels: ['Beta'], sent: [3] });

  // A new Worker has no notes yet.
  resetPluginRunner();
  expect(await labels()).toEqual({ labels: ['Beta'], sent: [3] });
});

describe('Templates', () => {
  it('lists template notes from the folder tree and the tag', async () => {
    settings[`plugins.${TEMPLATES}.source-folder`] = 'root';
    settings[`plugins.${TEMPLATES}.source-tag`] = 'template';
    expect(await runPluginScript(TEMPLATES, 'newFromTemplate', {})).toEqual({
      effect: 'openMenu',
      items: [
        {
          label: 'Alpha',
          run: { effect: 'createNoteFromNote', sourceNoteId: 'a' }
        },
        {
          label: 'Zulu',
          run: { effect: 'createNoteFromNote', sourceNoteId: 'z' }
        }
      ]
    });
  });

  it('renders dates through the host clock in local time', async () => {
    vi.useFakeTimers({ now: new Date(2026, 0, 31, 12), toFake: ['Date'] });
    try {
      expect(
        await runPluginScript(TEMPLATES, 'renderTemplate', {
          locale: 'de',
          title: 'Log {{date:YYYY}}',
          body: '{{title|upper}} {{date+1M}} {{date-1y+2w:dddd}} {{word|slug}}',
          vars: { word: ' hÄllo WORLD ' }
        })
      ).toEqual({
        title: 'Log 2026',
        body: 'LOG 2026 2026-02-28 Freitag h-llo-world'
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it('reports a plugin error as the call failure', async () => {
    await expect(runPluginScript(TEMPLATES, 'nope', {})).rejects.toThrow(
      'unknown export nope'
    );
  });

  it('refuses a disabled plugin', async () => {
    setPluginEnabled(TEMPLATES, false);
    await expect(
      runPluginScript(TEMPLATES, 'newFromTemplate', {})
    ).rejects.toThrow(`plugin ${TEMPLATES} is not enabled`);
  });
});

describe('Graph', () => {
  const GRAPH = 'com.mindstream.graph';
  type Graph = Extract<ViewNode, { type: 'graph' }>;
  async function local(depth: number, focus?: string) {
    settings[`plugins.${GRAPH}.depth`] = depth;
    const { view } = (await runPluginScript(GRAPH, 'render', {
      activeNoteId: 'a',
      state: focus ? { focus } : null
    })) as { view: { children: Graph[] } };
    return view.children[0];
  }
  const tagsOf = (graph: Graph) =>
    graph.nodes.map((n) => n.id).filter((id) => id.startsWith('tag:'));

  beforeEach(() => {
    settings[`plugins.${GRAPH}.color-by`] = 'tag';
    tree.notesById = {
      a: note('a', 'Alpha', { tags: ['x', 'y'] }),
      b: note('b', 'Beta', { tags: ['x', 'z'] }),
      c: note('c', 'Gamma', { tags: ['z'] }),
      d: note('d', 'Delta', { tags: ['w'] })
    };
  });

  it('names only the tags one step from the open note', async () => {
    expect(tagsOf(await local(1))).toEqual(['tag:x', 'tag:y']);
    expect(tagsOf(await local(1, 'tag:z'))).toEqual(['tag:z']);
    expect(tagsOf(await local(2))).toHaveLength(4);
  });

  it.each([
    ['the open note', undefined, ''],
    ['a clicked tag', 'tag:z', ''],
    ['the open note, searched by a tag', undefined, 'z']
  ])('draws the same around %s without the others', async (_, focus, query) => {
    settings[`plugins.${GRAPH}.search`] = query;
    // The notes linked to the open one share a tag it does not have.
    const outgoing = new Map([
      ['a', ['b', 'c']],
      ['d', ['b']]
    ]);
    const every = await local(2, focus);
    const near = await local(1, focus);
    expect(tagsOf(near).length).toBeLessThan(tagsOf(every).length);
    expect(indexGraph(near, outgoing)).toEqual(
      indexGraph({ ...every, depth: 1 }, outgoing)
    );
  });
});

describe('Journal', () => {
  beforeEach(() => {
    vi.useFakeTimers({ now: new Date(2026, 10, 19, 12), toFake: ['Date'] });
    settings[`plugins.${JOURNAL}.folder`] = 'child';
    tree.notesById = {
      d: note('d', '2026-11-19', {
        parent_collection_id: 'child',
        created: new Date(2026, 10, 19, 8).toISOString()
      }),
      o: note('o', 'Ideas', {
        created: new Date(2026, 10, 19, 9).toISOString()
      })
    };
    noteIndex.splice(0, noteIndex.length, {
      noteId: 'd',
      key: 'day',
      json: '"2026-11-19"'
    });
  });
  afterEach(() => vi.useRealTimers());

  it("draws today's calendar from the tree's notes", async () => {
    const { state, view } = (await runPluginScript(JOURNAL, 'render', {
      state: null
    })) as {
      state: unknown;
      view: { children: Record<string, unknown>[] };
    };
    expect(state).toEqual({ month: '2026-11', selected: '2026-11-19' });
    expect(view.children[0]).toMatchObject({
      type: 'calendar',
      days: { '2026-11-19': { marks: ['accent', 'muted'], strong: true } }
    });
    expect(view.children[2]).toMatchObject({
      items: [
        { label: '2026-11-19', on: { effect: 'openNote', noteId: 'd' } },
        { label: 'Ideas', on: { effect: 'openNote', noteId: 'o' } }
      ]
    });
  });

  it('opens or creates a double-clicked day in its folder', async () => {
    expect(
      await runPluginScript(JOURNAL, 'onEvent', {
        state: { month: '2026-11', selected: '2026-11-19' },
        event: 'open',
        value: '2026-11-23'
      })
    ).toEqual({
      state: { month: '2026-11', selected: '2026-11-23' },
      effect: {
        effect: 'openOrCreateNote',
        title: '2026-11-23',
        parentId: 'child',
        data: { day: '2026-11-23' },
        match: 'day'
      }
    });
  });
});

describe('Typst', () => {
  it('falls back to source only without the typst binary', async () => {
    expect(
      await runPluginScript(TYPST, 'renderDocument', { body: '= Hi' })
    ).toEqual({ sourceOnly: true, diagnostics: [] });
  });

  it('compiles through the browser Typst compiler in a build that has it', async () => {
    vi.stubEnv('VITE_TYPST_COMPILER', '/typst/abc/');
    try {
      expect(browserNativeToolStatus(TYPST, 'typst')).toMatchObject({
        binaryName: 'typst',
        available: true
      });
      expect(
        await runPluginScript(TYPST, 'renderDocument', { body: '= Hi' })
      ).toEqual({
        preview: { mime: 'application/pdf', dataBase64: btoa('pdf:') },
        diagnostics: []
      });
      expect(compile).toHaveBeenLastCalledWith(
        '= Hi',
        'pdf',
        undefined,
        expect.any(Number)
      );
      expect(
        await runPluginScript(TYPST, 'exportDocument', {
          format: 'svg',
          page: 2,
          body: '= Hi'
        })
      ).toEqual({
        file: { mime: 'image/svg+xml', dataBase64: btoa('svg:2') },
        diagnostics: []
      });
      expect(
        await runPluginScript(TYPST, 'renderDocument', { body: '#bad' })
      ).toEqual({
        preview: { mime: 'application/pdf', dataBase64: '' },
        diagnostics: [{ severity: 'error', message: 'unknown variable: bad' }]
      });
    } finally {
      vi.unstubAllEnvs();
    }
    expect(browserNativeToolStatus(TYPST, 'typst').available).toBe(false);
  });

  it('reports a compile that runs past its own limit as a timeout', async () => {
    vi.stubEnv('VITE_TYPST_COMPILER', '/typst/abc/');
    vi.useFakeTimers({ toFake: ['Date'] });
    try {
      // The plugin asks for 30 s, which its 5 s + 30 s ceiling leaves it.
      compile.mockImplementationOnce((_source, _format, _page, deadline) => {
        expect(deadline).toBe(Date.now() + 30_000);
        vi.setSystemTime(deadline!);
        throw new WebAssembly.RuntimeError('unreachable');
      });
      expect(
        await runPluginScript(TYPST, 'renderDocument', { body: '= Hi' })
      ).toEqual({
        preview: { mime: 'application/pdf', dataBase64: '' },
        diagnostics: [
          { severity: 'error', message: 'Typst timed out while compiling.' }
        ]
      });
    } finally {
      vi.useRealTimers();
      vi.unstubAllEnvs();
    }
  });

  it('exports its source', async () => {
    expect(
      await runPluginScript(TYPST, 'exportDocument', {
        format: 'typ',
        body: '= Hi'
      })
    ).toEqual({ file: { mime: 'text/plain', text: '= Hi' } });
  });
});
