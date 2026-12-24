// @vitest-environment node
import { execFileSync } from 'node:child_process';
import { readFile, readdir } from 'node:fs/promises';
import { join } from 'node:path';
import { beforeAll, describe, expect, it } from 'vitest';
import { checkPackage } from '../typescript/lib/check.js';
import { loadPlugin } from '../typescript/lib/testing.js';
import type { HostOptions } from '../typescript/lib/testing';

const root = join(import.meta.dirname, '../..');
// Also validate downloaded CI rebuilds with the same package/behavior assertions.
const bundledRoot =
  process.env.MINDSTREAM_TEST_BUNDLED_DIR ?? join(root, 'plugins');
const component = (name: string, language = 'Rust') =>
  language === 'Rust'
    ? join(bundledRoot, name, 'plugin.wasm')
    : join(root, 'plugin-sdk/examples', `${name}-typescript`, 'plugin.wasm');
const now = '2026-07-25T10:00:00Z';

// The TypeScript examples are built from source, not committed.
beforeAll(() => {
  execFileSync(process.execPath, [join(root, 'plugin-sdk/examples/build.mjs')]);
}, 120_000);
const loadTemplates = (language: string, options: HostOptions = {}) =>
  loadPlugin(component('templates', language), {
    now,
    timeZone: 'UTC',
    permissions: ['notes.read', 'notes.create'],
    ...options
  });

// Each test transpiles and instantiates actual components, including on cold CI.
describe.each(['Rust', 'TypeScript'])(
  'Templates component (%s)',
  { timeout: 60_000 },
  (language) => {
    const templates = (options: HostOptions = {}) =>
      loadTemplates(language, options);
    it('interpolates title first, dates, chained offsets, filters and missing variables', async () => {
      const plugin = await templates();
      expect(
        await plugin.call('renderTemplate', {
          title: 'Log {{date:YYYY}}',
          body: '{{title|upper}}\n{{date+7d:YYYY-MM-DD}}\n{{date-1M+2d:YYYY-MM-DD}}\n{{date:dddd, D MMMM}}\n{{word|trim|capitalize}}\n{{word|slug}}\n{{unknown}}\n{{number}}\n{{flag}}\n{{word|unknown}}',
          vars: { word: '  hello WORLD  ', number: 42, flag: false },
          locale: 'de'
        })
      ).toEqual({
        title: 'Log 2026',
        body: 'LOG 2026\n2026-08-01\n2026-06-27\nSamstag, 25 Juli\nHello WORLD\nhello-world\n\n42\nfalse\n  hello WORLD  '
      });
      expect(
        await plugin.call('renderTemplate', {
          title: '{{date}}',
          body: '{{date+1d}} {{time}}',
          date: '2026-12-24T18:30:00Z'
        })
      ).toEqual({ title: '2026-12-24', body: '2026-12-25 18:30' });
      const result = await plugin.call<{ body: string }>('renderTemplate', {
        body: '{{uuid}}\n{{uuid}}'
      });
      const [first, second] = result.body.split('\n');
      expect(first).toMatch(
        /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/
      );
      expect(first).not.toBe(second);
      expect(
        await plugin.call('renderTemplate', {
          body: '{{name+999999999999999999999999999999999999999d}}/{{emoji|capitalize}}/{{array}}/{{object}}/{{float}}',
          vars: {
            name: 'Ada',
            emoji: '😀café',
            array: [1, null, true, ['a', 'b']],
            object: {},
            float: 1.0
          }
        })
      ).toEqual({
        title: '',
        body: 'Ada/😀café/1,,true,a,b/[object Object]/1'
      });
    });

    it('finds any note kind by tag or nested folder, sorts and stops on folder cycles', async () => {
      const plugin = await templates({
        settings: { 'source-folder': 'root', 'source-tag': 'template' },
        folders: [
          { id: 'root', name: 'Templates', parentId: null },
          { id: 'child', name: 'Nested', parentId: 'root' },
          { id: 'loop', name: 'Loop', parentId: 'loop' }
        ],
        notes: [
          { id: 'z', title: 'Zulu', folderId: 'child', kind: 'kanban' },
          {
            id: 'a',
            title: 'Alpha',
            tags: ['template'],
            kind: 'plugin.com.mindstream.typst.document'
          },
          { id: 'other', title: 'Other', folderId: 'loop' }
        ]
      });
      expect(await plugin.call('newFromTemplate')).toEqual({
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
      expect(await (await templates()).call('newFromTemplate')).toMatchObject({
        effect: 'toast',
        message: expect.stringContaining('Set a template')
      });
      expect(
        await (
          await templates({ settings: { 'source-tag': 'empty' } })
        ).call('newFromTemplate')
      ).toEqual({ effect: 'toast', message: 'No template notes found.' });
      await expect(
        (
          await templates({
            permissions: [],
            settings: { 'source-tag': 'template' }
          })
        ).call('newFromTemplate')
      ).rejects.toThrow(/^permission notes\.read was not granted$/);
    });
  }
);

describe.each(['Rust', 'TypeScript'])(
  'Typst component (%s)',
  { timeout: 60_000 },
  (language) => {
    const typst = (options: HostOptions = {}) =>
      loadPlugin(component('typst', language), {
        permissions: ['nativeTools.runDeclared'],
        ...options
      });

    it('keeps source editing available without a desktop tool or tool permission', async () => {
      for (const options of [{ tools: { typst: null } }, { permissions: [] }]) {
        const plugin = await typst(options);
        for (const name of ['renderDocument', 'exportDocument']) {
          expect(await plugin.call(name, { body: '= Hello' })).toEqual({
            sourceOnly: true,
            diagnostics: []
          });
        }
      }
    });

    it('sends PDF compile arguments and source, and keeps binary output and diagnostics', async () => {
      const calls: unknown[] = [];
      const plugin = await typst({
        tools: {
          typst: (options) => {
            calls.push(options);
            return {
              stdout: new Uint8Array([37, 80, 68, 70, 0, 255]),
              stderr:
                'warning: careful  \n  context\n\nerror: example\n  details\n'
            };
          }
        }
      });
      const input = { body: '= Hello' };
      const rendered = await plugin.call('renderDocument', input);
      expect(rendered).toEqual({
        preview: { mime: 'application/pdf', dataBase64: 'JVBERgD/' },
        diagnostics: [
          { severity: 'warning', message: 'careful\n  context' },
          { severity: 'error', message: 'example\n  details' }
        ]
      });
      expect(await plugin.call('exportDocument', input)).toEqual(rendered);
      expect(calls).toEqual(
        Array(2).fill({
          args: ['compile', '--format', 'pdf', '-', '-'],
          stdin: '= Hello',
          timeoutMs: 30_000
        })
      );
      const unusual = await typst({
        tools: {
          typst: () => ({
            stderr: 'error: x\u2028\nwarning:\u2028valid\nerror: x\ry'
          })
        }
      });
      expect(await unusual.call('renderDocument')).toMatchObject({
        diagnostics: [
          { severity: 'error', message: 'error: x\u2028' },
          { severity: 'warning', message: 'valid\nerror: x\ry' }
        ]
      });
    });

    it('exports source without a native tool or permission', async () => {
      const plugin = await typst({ permissions: [] });
      for (const body of ['', '= Grüße 😀']) {
        expect(
          await plugin.call('exportDocument', { format: 'typ', body })
        ).toEqual({
          file: { mime: 'text/plain', text: body }
        });
      }
      await expect(
        plugin.call('exportDocument', { format: 'unknown' })
      ).rejects.toThrow(/Unsupported export format: unknown/);
    });

    it('bootstraps image exports with a PDF and compiles each requested page', async () => {
      const calls: unknown[] = [];
      const plugin = await typst({
        tools: {
          typst: (options) => {
            calls.push(options);
            return {
              stdout: new Uint8Array([0, 255]),
              stderr: 'warning: careful'
            };
          }
        }
      });
      for (const format of ['png', 'svg']) {
        expect(
          await plugin.call('exportDocument', { format, body: '= Hello' })
        ).toEqual({
          pagesPdf: { mime: 'application/pdf', dataBase64: 'AP8=' },
          diagnostics: [{ severity: 'warning', message: 'careful' }]
        });
        expect(
          await plugin.call('exportDocument', {
            format,
            body: '= Hello',
            page: 2
          })
        ).toEqual({
          file: {
            mime: format === 'png' ? 'image/png' : 'image/svg+xml',
            dataBase64: 'AP8='
          },
          diagnostics: [{ severity: 'warning', message: 'careful' }]
        });
      }
      expect(calls).toEqual(
        ['png', 'svg'].flatMap((format) => [
          {
            args: ['compile', '--format', 'pdf', '-', '-'],
            stdin: '= Hello',
            timeoutMs: 30_000
          },
          {
            args: ['compile', '--format', format, '--pages', '2', '-', '-'],
            stdin: '= Hello',
            timeoutMs: 30_000
          }
        ])
      );
    });

    it('reports failed compiles and timeouts without returning file bytes', async () => {
      const failed = await typst({
        tools: {
          typst: () => ({
            statusCode: 1,
            stdout: 'discard',
            stderr: 'error: broken\n at line 1'
          })
        }
      });
      expect(await failed.call('renderDocument')).toMatchObject({
        preview: { dataBase64: '' },
        diagnostics: [{ severity: 'error', message: 'broken\n at line 1' }]
      });
      expect(
        await failed.call('exportDocument', { format: 'png', page: 1 })
      ).toEqual({
        file: { mime: 'image/png', dataBase64: '' },
        diagnostics: [{ severity: 'error', message: 'broken\n at line 1' }]
      });
      const timed = await typst({
        tools: { typst: () => ({ timedOut: true }) }
      });
      expect(await timed.call('renderDocument')).toMatchObject({
        preview: { dataBase64: '' },
        diagnostics: [
          { severity: 'error', message: 'Typst timed out while compiling.' }
        ]
      });
      await expect(
        timed.call('exportDocument', { format: 'svg', page: 3 })
      ).rejects.toThrow(/Typst timed out while exporting page 3/);
    });
  }
);

describe('Graph component', { timeout: 60_000 }, () => {
  const notes = [
    {
      id: 'a',
      title: 'Alpha',
      folderPath: 'Work / Projects',
      tags: ['z', 'b']
    },
    { id: 'b', title: 'Beta', folderPath: '', tags: ['b'] }
  ];
  const graph = (options: HostOptions = {}) =>
    loadPlugin(component('graph'), {
      permissions: ['notes.read'],
      notes,
      ...options
    });
  type Rendered = {
    state: { focus?: string };
    view: { children: Record<string, unknown>[] };
  };

  it('draws the whole vault in its tab: notes by top-level folder, and tags linked to their notes', async () => {
    const plugin = await graph();
    const tab = await plugin.call<Rendered>('renderTab', { state: null });
    expect(tab.state).toEqual({});
    expect(tab.view.children).toEqual([
      {
        type: 'graph',
        nodes: [
          { id: 'a', group: 'Work / Projects' },
          { id: 'b' },
          { id: 'tag:b', label: '#b' },
          { id: 'tag:z', label: '#z' }
        ],
        links: [
          ['a', 'tag:z'],
          ['a', 'tag:b'],
          ['b', 'tag:b']
        ],
        depth: 1,
        orphans: true,
        directions: true,
        forces: { centre: 1, repel: 1, link: 1, linkDistance: 40 },
        onSelect: 'open'
      }
    ]);

    const plain = await graph({
      settings: {
        'color-by': 'tag',
        tags: false,
        orphans: false,
        depth: 3,
        directions: false,
        'center-force': 50,
        'repel-force': 200,
        'link-force': 0,
        'link-distance': 150
      }
    });
    const [node] = (await plain.call<Rendered>('renderTab', { state: null }))
      .view.children;
    expect(node).toMatchObject({
      nodes: [
        { id: 'a', group: 'b' },
        { id: 'b', group: 'b' }
      ],
      links: [],
      depth: 3,
      orphans: false,
      directions: false,
      forces: { centre: 0.5, repel: 2, link: 0, linkDistance: 60 }
    });
  });

  it('colours by the folders in the top one when there is only one', async () => {
    const groups = async (...folderPaths: string[]) => {
      const plugin = await graph({
        notes: folderPaths.map((folderPath, i) => ({
          id: `n${i}`,
          title: `n${i}`,
          folderPath
        }))
      });
      const { view } = await plugin.call<Rendered>('renderTab', {
        state: null
      });
      const nodes = view.children[0].nodes as { group?: string }[];
      return nodes.map((node) => node.group);
    };
    expect(await groups('Vault / A / Deep', 'Vault / B', 'Vault', '')).toEqual([
      'Vault / A',
      'Vault / B',
      'Vault',
      undefined
    ]);
    expect(await groups('Vault / A', 'Vault / B', 'Other')).toEqual([
      'Vault',
      'Vault',
      'Other'
    ]);
  });

  it('shows only the notes the search finds, by title, folder or tag', async () => {
    const shown = async (search: string, activeNoteId?: string) => {
      const plugin = await graph({ settings: { search, tags: false } });
      const view = activeNoteId
        ? await plugin.call<Rendered>('render', { state: null, activeNoteId })
        : await plugin.call<Rendered>('renderTab', { state: null });
      const nodes = view.view.children[0].nodes as { id: string }[];
      return nodes.map((node) => node.id);
    };
    expect(await shown(' ALPH ')).toEqual(['a']);
    expect(await shown('projects')).toEqual(['a']);
    expect(await shown('z')).toEqual(['a']);
    expect(await shown('nothing')).toEqual([]);
    // The note a local graph is drawn around shows whatever the search says.
    expect(await shown('alpha', 'b')).toEqual(['a', 'b']);
  });

  it('follows the open note in the sidebar, and never shows the whole vault there', async () => {
    const plugin = await graph();
    // A state from when the sidebar could show the vault changes nothing.
    const local = await plugin.call<Rendered>('render', {
      state: { local: false },
      activeNoteId: 'b'
    });
    expect(local.state).toEqual({});
    expect(local.view.children).toMatchObject([{ type: 'graph', focus: 'b' }]);
    // With no note open there is nothing to draw, and the vault isn't read.
    const blind = await graph({ permissions: [] });
    await expect(
      blind.call('render', { state: null, activeNoteId: 'b' })
    ).rejects.toThrow();
    const none = await blind.call<Rendered>('render', { state: null });
    expect(none.view).toMatchObject({
      type: 'text',
      text: { key: 'view.noActiveNote' }
    });
  });

  it('narrows to a clicked tag, opens a clicked note and opens its tab', async () => {
    const plugin = await graph();
    const state = {};
    const tagged = await plugin.call<Rendered>('onEvent', {
      state,
      event: 'open',
      value: 'tag:b'
    });
    expect(tagged).toEqual({ state: { focus: 'tag:b' } });
    const tab = await plugin.call<Rendered>('renderTab', {
      state: tagged.state
    });
    expect(tab.view.children).toMatchObject([
      {
        focus: 'tag:b',
        action: { label: { key: 'view.showVault' }, on: { event: 'unfocus' } }
      }
    ]);
    const side = await plugin.call<Rendered>('render', {
      state: tagged.state,
      activeNoteId: 'b'
    });
    expect(side.view.children).toMatchObject([
      { focus: 'tag:b', action: { label: { key: 'view.showLocal' } } }
    ]);
    expect(
      await plugin.call('onEvent', { state: tagged.state, event: 'unfocus' })
    ).toEqual({ state: {} });

    expect(
      await plugin.call('onEvent', { state, event: 'open', value: 'a' })
    ).toEqual({
      state,
      effect: { effect: 'openNote', noteId: 'a', preview: true }
    });
    await expect(
      plugin.call('onEvent', { state, event: 'open', value: 'gone' })
    ).rejects.toThrow(/no such note/);

    const opened = { effect: 'openTabView', viewId: 'graph' };
    expect(
      await plugin.call('onEvent', { state, event: 'open-graph' })
    ).toEqual({ state, effect: opened });
    expect(await plugin.call('openGraph')).toEqual(opened);
  });
});

describe('Journal component', { timeout: 60_000 }, () => {
  const journal = (options: HostOptions = {}) =>
    loadPlugin(component('journal'), {
      now: '2026-11-19T10:00:00Z',
      timeZone: 'UTC',
      permissions: [
        'notes.read',
        'notes.create',
        'noteData.read',
        'noteData.write'
      ],
      ...options
    });
  const marked = (note: string, day: string) => ({
    note,
    key: 'day',
    value: JSON.stringify(day)
  });

  it('asks the host to open or create the day’s note, from the template', async () => {
    const plugin = await journal({
      settings: {
        folder: 'daily',
        'title-format': 'dddd, D MMMM YYYY',
        template: 'tpl'
      }
    });
    expect(
      await plugin.call('onEvent', { event: 'open', value: '2026-11-23' })
    ).toMatchObject({
      effect: {
        effect: 'openOrCreateNote',
        title: 'Monday, 23 November 2026',
        parentId: 'daily',
        template: { sourceNoteId: 'tpl', date: '2026-11-23' },
        data: { day: '2026-11-23' },
        match: 'day'
      }
    });
    await expect(
      plugin.call('onEvent', { event: 'open', value: '23.11.2026' })
    ).rejects.toThrow(/YYYY-MM-DD/);
    expect(await (await journal()).call('openToday')).toEqual({
      effect: 'openOrCreateNote',
      title: '2026-11-19',
      parentId: null,
      data: { day: '2026-11-19' },
      match: 'day'
    });
  });

  it('files a daily note in the folders its path format names', async () => {
    const open = async (format: string) => {
      const plugin = await journal({ settings: { 'title-format': format } });
      return (
        await plugin.call<{ effect: Record<string, unknown> }>('onEvent', {
          event: 'open',
          value: '2026-12-08'
        })
      ).effect;
    };
    expect(await open('YYYY/MM-MMM/YYYY-MM-DD')).toMatchObject({
      title: '2026-12-08',
      folders: ['2026', '12-Dec'],
      data: { day: '2026-12-08' },
      match: 'day'
    });
    expect(await open('YYYY[/]MM/DD')).toMatchObject({
      title: '08',
      folders: ['2026/12']
    });
    expect(await open('/YYYY//DD/')).toMatchObject({
      title: '08',
      folders: ['2026']
    });
    expect(await open('YYYY-MM-DD')).not.toHaveProperty('folders');
  });

  it('draws the calendar as a schema view and keeps its state in the host', async () => {
    const plugin = await journal({
      settings: { folder: 'daily' },
      notes: [
        {
          id: 'd19',
          title: '2026-11-19',
          folderId: 'daily',
          created: '2026-11-19T08:00:00Z'
        },
        {
          id: 'n19',
          title: 'Ideas',
          folderPath: 'Work',
          created: '2026-11-19T09:00:00Z'
        }
      ],
      noteIndex: [marked('d19', '2026-11-19')]
    });
    type Rendered = {
      state: { month: string; selected: string };
      view: { children: Record<string, unknown>[] };
    };
    const first = await plugin.call<Rendered>('render', { state: null });
    expect(first.state).toEqual({ month: '2026-11', selected: '2026-11-19' });
    const [calendar, heading, list] = first.view.children;
    expect(calendar).toMatchObject({
      type: 'calendar',
      month: '2026-11',
      selected: '2026-11-19',
      onSelect: 'select',
      onOpen: 'open',
      days: {
        '2026-11-19': {
          marks: ['accent', 'muted'],
          strong: true,
          title: { key: 'view.notes', count: 1 }
        }
      }
    });
    // Text is keys and dates for the host to resolve in the app's language.
    expect(heading).toEqual({
      type: 'heading',
      text: {
        date: '2026-11-19',
        format: { weekday: 'long', month: 'long', day: 'numeric' }
      }
    });
    expect(list.items).toEqual([
      {
        label: '2026-11-19',
        icon: 'icons/calendar.svg',
        tone: 'accent',
        on: { effect: 'openNote', noteId: 'd19' }
      },
      {
        label: 'Ideas',
        noteKind: 'markdown',
        detail: 'Work',
        on: { effect: 'openNote', noteId: 'n19', preview: true }
      }
    ]);

    // A click or Today only moves the calendar; nothing is created.
    expect(
      await plugin.call('onEvent', {
        state: first.state,
        event: 'select',
        value: '2026-12-02'
      })
    ).toEqual({
      state: { month: '2026-12', selected: '2026-12-02' },
      effect: null
    });
    expect(
      await plugin.call('onEvent', {
        state: { month: '2027-01', selected: '2026-12-02' },
        event: 'today'
      })
    ).toEqual({
      state: { month: '2026-11', selected: '2026-11-19' },
      effect: null
    });
    // Create daily note acts on the selected day, and shows it.
    expect(
      await plugin.call('onEvent', {
        state: { month: '2027-01', selected: '2026-12-02' },
        event: 'create'
      })
    ).toEqual({
      state: { month: '2026-12', selected: '2026-12-02' },
      effect: {
        effect: 'openOrCreateNote',
        title: '2026-12-02',
        parentId: 'daily',
        data: { day: '2026-12-02' },
        match: 'day'
      }
    });
    expect(
      await plugin.call('onEvent', {
        state: first.state,
        event: 'month',
        value: '2027-01'
      })
    ).toEqual({
      state: { month: '2027-01', selected: '2026-11-19' },
      effect: null
    });
    const empty = await plugin.call<Rendered>('render', {
      state: { month: '2026-12', selected: '2026-12-02' }
    });
    expect(empty.view.children[2].items).toEqual([
      {
        label: { key: 'view.createDailyNote' },
        icon: 'icons/calendar.svg',
        tone: 'muted',
        on: { event: 'open', value: '2026-12-02' }
      }
    ]);
  });

  it('marks daily notes and counts the other notes created or edited each day', async () => {
    const plugin = await journal({
      settings: { folder: 'daily' },
      notes: [
        {
          id: 'd19',
          title: '2026-11-19',
          folderId: 'daily',
          folderPath: 'Daily',
          created: '2026-11-19T08:00:00Z'
        },
        // Yesterday's daily note, written today.
        {
          id: 'd18',
          title: '2026-11-18',
          folderId: 'daily',
          folderPath: 'Daily',
          created: '2026-11-19T07:00:00Z'
        },
        {
          id: 'loose',
          title: '2026-11-20',
          folderPath: '',
          created: '2026-11-20T08:00:00Z',
          modified: '2026-11-21T08:00:00Z'
        },
        {
          id: 'n19',
          title: 'Ideas',
          folderId: 'work',
          folderPath: 'Areas / Work',
          created: '2026-11-19T09:00:00Z',
          modified: '2026-11-21T09:00:00Z'
        }
      ],
      noteIndex: [marked('d19', '2026-11-19'), marked('d18', '2026-11-18')]
    });
    type Calendar = {
      days: Record<string, { marks: string[]; strong: boolean }>;
    };
    const render = (selected: string) =>
      plugin.call<{
        view: { children: [Calendar, unknown, { items: unknown[] }] };
      }>('render', { state: { month: '2026-11', selected } });
    const [calendar, , list] = (await render('2026-11-19')).view.children;
    // A daily note shows only on its own day. A note titled like one but not
    // marked is an ordinary note, and an edit counts on the day it happened.
    expect(calendar.days).toEqual({
      '2026-11-18': { marks: ['accent'], strong: true, title: null },
      '2026-11-19': {
        marks: ['accent', 'muted'],
        strong: true,
        title: { key: 'view.notes', count: 1 }
      },
      '2026-11-20': {
        marks: ['muted'],
        strong: false,
        title: { key: 'view.notes', count: 1 }
      },
      '2026-11-21': {
        marks: ['muted', 'muted'],
        strong: false,
        title: { key: 'view.notes', count: 2 }
      }
    });
    expect(list.items).toEqual([
      expect.objectContaining({ label: '2026-11-19', tone: 'accent' }),
      expect.objectContaining({ label: 'Ideas', detail: 'Work' })
    ]);

    // Notes edited on a day they weren't created say so, newest edit first.
    const [, , edited] = (await render('2026-11-21')).view.children;
    expect(edited.items.slice(1)).toEqual([
      expect.objectContaining({
        label: 'Ideas',
        detail: { key: 'view.editedIn', params: { folder: 'Work' } }
      }),
      expect.objectContaining({
        label: '2026-11-20',
        detail: { key: 'view.edited' }
      })
    ]);
  });

  it('finds a marked daily note wherever it is, the oldest of two first', async () => {
    const plugin = await journal({
      settings: { folder: 'daily' },
      notes: [
        // Renamed and moved out of the daily notes folder.
        {
          id: 'moved',
          title: 'Trip',
          folderId: 'travel',
          folderPath: 'Travel',
          created: '2026-11-18T08:00:00Z'
        },
        { id: 'b', title: '2026-11-19', created: '2026-11-19T08:00:00Z' },
        { id: 'a', title: 'Copy', created: '2026-11-19T08:00:00Z' },
        { id: 'late', title: 'Late', created: '2026-11-19T09:00:00Z' },
        // Titled like a day in the folder, but not marked.
        {
          id: 'plain',
          title: '2026-11-17',
          folderId: 'daily',
          created: '2026-11-17T08:00:00Z'
        }
      ],
      noteIndex: [
        marked('moved', '2026-11-18'),
        marked('late', '2026-11-19'),
        marked('b', '2026-11-19'),
        marked('a', '2026-11-19')
      ]
    });
    type View = {
      view: {
        children: [
          { days: Record<string, { strong: boolean }> },
          unknown,
          { items: { label: unknown }[] }
        ];
      };
    };
    const render = (selected: string) =>
      plugin.call<View>('render', { state: { month: '2026-11', selected } });
    const [calendar, , list] = (await render('2026-11-19')).view.children;
    expect(calendar.days['2026-11-18'].strong).toBe(true);
    expect(calendar.days['2026-11-17'].strong).toBe(false);
    expect(list.items[0].label).toBe('Copy');
    const [, , moved] = (await render('2026-11-18')).view.children;
    expect(moved.items[0].label).toBe('Trip');
  });
});

// Mirrors `a_changed_page_is_read_by_the_model_and_its_text_stored` in
// src-tauri/src/plugins/jobs/tests.rs, without the network.
describe('Handwriting component', { timeout: 60_000 }, () => {
  const permissions = [
    'notes.watch',
    'ink.read',
    'ink.writeRecognizedText',
    'network.settingOrigin'
  ];
  const settings = {
    endpoint: 'http://localhost:11434/v1/',
    model: 'vision',
    'api-key': true
  };
  const page = (id: string, signature: string, extra = {}) => ({
    id,
    signature,
    ...extra
  });
  const load = (ink: HostOptions['ink'], options: HostOptions = {}) =>
    loadPlugin(component('handwriting'), {
      permissions,
      settings,
      ink,
      ...options
    });

  it('queues a job per page whose text is missing or outdated', async () => {
    const plugin = await load({
      noteId: 'n',
      activeRecognizer: true,
      pages: [
        page('a', '1:a'),
        page('b', '1:b', {
          recognized: { text: 'old', signature: '1:b', plugin: 'p' }
        }),
        page('c', '2:c', {
          recognized: { text: 'old', signature: '1:c', plugin: 'p' }
        }),
        page('d', '0:0', { hasStrokes: false })
      ]
    });
    await plugin.call('noteChanged', { noteId: 'n', kind: 'ink' });
    expect(plugin.effects.jobs.map((j) => [j.dedupeKey, j.page])).toEqual([
      ['n:a', 'a'],
      ['n:c', 'c']
    ]);
    expect(plugin.effects.jobs[0]).toMatchObject({
      payload: { noteId: 'n', pageId: 'a' },
      prepare: 'prepare',
      continuation: 'recognized',
      note: 'n'
    });
  });

  it('queues nothing until set up, when not active or for a read-only note', async () => {
    const pages = [page('a', '1:a')];
    for (const [ink, options] of [
      [{ noteId: 'n', activeRecognizer: true, pages }, { settings: {} }],
      [{ noteId: 'n', activeRecognizer: false, pages }, {}],
      [{ noteId: 'n', activeRecognizer: true, editable: false, pages }, {}]
    ] as const) {
      const plugin = await load(ink, options);
      await plugin.call('noteChanged', { noteId: 'n' });
      expect(plugin.effects.jobs).toEqual([]);
    }
  });

  it('builds a chat completions request with the page and stores the reply', async () => {
    const ink = {
      noteId: 'n',
      pageId: 'a',
      activeRecognizer: true,
      pages: [page('a', '1:a')],
      png: new Uint8Array([0x89, 0x50, 0x4e, 0x47])
    };
    const plugin = await load(ink);
    const payload = { noteId: 'n', pageId: 'a' };
    const prepared = await plugin.call<{
      request: Record<string, unknown> & { body: string };
      context: unknown;
    }>('prepare', { payload });
    expect(prepared.request).toMatchObject({
      method: 'POST',
      url: 'http://localhost:11434/v1/chat/completions',
      contentType: 'application/json',
      headers: [
        { header: 'authorization', fromSetting: 'api-key', prefix: 'Bearer ' }
      ]
    });
    const body = JSON.parse(prepared.request.body);
    expect(body.model).toBe('vision');
    expect(body.messages[1].content[1].image_url.url).toBe(
      'data:image/png;base64,iVBORw=='
    );
    expect(prepared.context).toEqual({ signature: '1:a' });

    const reply = { choices: [{ message: { content: '```\nBuy milk\n```' } }] };
    await plugin.call('recognized', {
      payload,
      context: prepared.context,
      response: { status: 200, headers: {}, body: JSON.stringify(reply) }
    });
    expect(plugin.effects.texts).toEqual([
      { note: 'n', page: 'a', signature: '1:a', text: 'Buy milk' }
    ]);
  });

  it('skips a page read meanwhile and reports server errors', async () => {
    const read = await load({
      noteId: 'n',
      pageId: 'a',
      activeRecognizer: true,
      pages: [
        page('a', '1:a', {
          recognized: { text: 'x', signature: '1:a', plugin: 'p' }
        })
      ]
    });
    expect(
      await read.call('prepare', { payload: { noteId: 'n', pageId: 'a' } })
    ).toBeNull();

    const failing = await load({
      noteId: 'n',
      pageId: 'a',
      activeRecognizer: true,
      pages: [page('a', '1:a')]
    });
    const payload = { noteId: 'n', pageId: 'a' };
    const context = { signature: '1:a' };
    await expect(
      failing.call('recognized', {
        payload,
        context,
        response: {
          status: 401,
          headers: {},
          body: '{"error":{"message":"bad key"}}'
        }
      })
    ).rejects.toThrow('the server answered 401: bad key');
    await expect(
      failing.call('recognized', {
        payload,
        context,
        error: { kind: 'timeout', message: 'no response within 180 s' }
      })
    ).rejects.toThrow('timeout: no response within 180 s');
    // Strokes changed since the image was drawn: nothing stored, no failure.
    expect(
      await failing.call('recognized', {
        payload,
        context: { signature: '1:old' },
        response: {
          status: 200,
          headers: {},
          body: '{"choices":[{"message":{"content":"x"}}]}'
        }
      })
    ).toBeNull();
    expect(failing.effects.texts).toEqual([]);
  });
});

it('both builtin packages pass SDK preflight with unchanged contribution IDs', async () => {
  for (const name of ['templates', 'typst']) {
    const dir = join(bundledRoot, name);
    expect(await checkPackage(dir)).toEqual([]);
    const manifest = JSON.parse(
      await readFile(join(dir, 'manifest.json'), 'utf8')
    );
    expect(manifest).toMatchObject({
      manifestVersion: 2,
      runtime: 'wasm',
      entry: 'plugin.wasm'
    });
    expect((await readFile(component(name))).length).toBeLessThan(256 * 1024);
    const plugin = await loadPlugin(component(name));
    expect(await plugin.exports()).toEqual(
      name === 'templates'
        ? ['newFromTemplate', 'renderTemplate']
        : ['renderDocument', 'exportDocument']
    );
    expect(await readdir(dir, { recursive: true })).not.toEqual(
      expect.arrayContaining([expect.stringMatching(/\.(ts|rs)$/)])
    );
    expect(
      await checkPackage(
        join(root, 'plugin-sdk/examples', `${name}-typescript`)
      )
    ).toEqual([]);
  }
}, 60_000);

it('every shipped plugin uses v2 and the declarative ones stay declarative', async () => {
  const shippedRoot = join(root, 'plugins');
  const directories = (await readdir(shippedRoot, { withFileTypes: true }))
    .filter((entry) => entry.isDirectory())
    .map((entry) => entry.name)
    .sort();
  expect(directories).toEqual([
    'callouts',
    'graph',
    'handwriting',
    'journal',
    'languagetool',
    'templates',
    'typst'
  ]);
  for (const name of directories) {
    const dir = join(shippedRoot, name);
    const manifest = JSON.parse(
      await readFile(join(dir, 'manifest.json'), 'utf8')
    );
    expect(manifest.manifestVersion).toBe(2);
    expect(manifest.runtime).toBe(
      name === 'languagetool' || name === 'callouts' ? 'manifest-only' : 'wasm'
    );
    if (name === 'languagetool') {
      expect(manifest.entry).toBeUndefined();
      expect(manifest.permissions).toEqual(['textCheckers.contribute']);
      expect(manifest.contributes.textCheckers[0].id).toBe('grammar');
    }
    expect(await readdir(dir, { recursive: true })).not.toEqual(
      expect.arrayContaining([expect.stringMatching(/\.(ts|rs)$/)])
    );
  }
}, 60_000);
