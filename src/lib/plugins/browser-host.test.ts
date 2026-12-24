import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import cases from '../../../src-tauri/plugin-runtime/tests/host_cases.json';
import {
  browserHostImports,
  clockAdd,
  clockFormat,
  countNotesByDay,
  frontmatter,
  parseRfc3339,
  queryNotes,
  toRfc3339,
  type HostCall,
  type HostEffects
} from './browser-host';
import { MAX_STORAGE_FILE_BYTES, PluginFiles } from './browser-storage';

// Cases mirror `src-tauri/plugin-runtime/src/dates.rs`, `markdown.rs` and
// `host.rs`.

const fixed = () => new Date(2026, 6, 25, 14, 5, 9);
const stamp = (date: Date) => clockFormat(date, 'YYYY-MM-DD HH:mm:ss', 'en');

/** The `err` payload a host import throws, or `undefined` if it returns. */
function refusal(run: () => unknown): unknown {
  try {
    run();
  } catch (error) {
    return (error as { payload?: unknown }).payload;
  }
  return undefined;
}

describe('clockFormat', () => {
  it('covers the token set', () => {
    const dt = fixed();
    expect(clockFormat(dt, 'YYYY-MM-DD HH:mm:ss', 'en')).toBe(
      '2026-07-25 14:05:09'
    );
    expect(clockFormat(dt, 'dddd, MMMM D', 'en')).toBe('Saturday, July 25');
    expect(clockFormat(dt, 'hh:mm A', 'en')).toBe('02:05 PM');
    expect(clockFormat(dt, 'h:m:s a', 'en')).toBe('2:5:9 pm');
    expect(clockFormat(dt, 'YY M ddd MMM H', 'en')).toBe('26 7 Sat Jul 14');
    expect(clockFormat(dt, '[Week] YYYY', 'en')).toBe('Week 2026');
    expect(clockFormat(dt, '[open', 'en')).toBe('open');
  });

  it('localizes names for German and falls back to English', () => {
    const dt = fixed();
    expect(clockFormat(dt, 'dddd, D. MMMM', 'de')).toBe('Samstag, 25. Juli');
    expect(clockFormat(dt, 'ddd MMM', 'de-AT')).toBe('Sa Jul');
    expect(clockFormat(dt, 'MMMM', 'fr')).toBe('July');
  });

  it('reads midnight and noon as twelve', () => {
    expect(clockFormat(new Date(2026, 0, 1, 0), 'h A')).toBe('12 AM');
    expect(clockFormat(new Date(2026, 0, 1, 12), 'hh a')).toBe('12 pm');
  });
});

describe('clockAdd', () => {
  it('clamps months to the target month and shifts the other units exactly', () => {
    const jan31 = new Date(2026, 0, 31, 9);
    expect(stamp(clockAdd(jan31, 1, 'month'))).toBe('2026-02-28 09:00:00');
    expect(stamp(clockAdd(new Date(2028, 0, 31, 9), 1, 'month'))).toBe(
      '2028-02-29 09:00:00'
    );
    expect(stamp(clockAdd(jan31, -1, 'year'))).toBe('2025-01-31 09:00:00');
    expect(stamp(clockAdd(jan31, 2, 'week'))).toBe('2026-02-14 09:00:00');
    const dt = fixed();
    expect(stamp(clockAdd(dt, 1, 'hour'))).toBe('2026-07-25 15:05:09');
    expect(stamp(clockAdd(dt, 1, 'minute'))).toBe('2026-07-25 14:06:09');
    expect(stamp(clockAdd(dt, 1, 'second'))).toBe('2026-07-25 14:05:10');
    expect(stamp(clockAdd(dt, 1, 'day'))).toBe('2026-07-26 14:05:09');
  });

  it('refuses out-of-range shifts', () => {
    for (const unit of [
      'second',
      'minute',
      'hour',
      'day',
      'week',
      'month',
      'year'
    ] as const) {
      for (const amount of [2 ** 63, -(2 ** 63)])
        expect(refusal(() => clockAdd(fixed(), amount, unit))).toEqual({
          tag: 'invalid',
          val: 'date shift is out of range'
        });
    }
  });
});

describe('RFC 3339', () => {
  it('parses what chrono parses', () => {
    const at = Date.UTC(2026, 6, 25, 14, 5, 9);
    expect(parseRfc3339('2026-07-25T14:05:09Z').getTime()).toBe(at);
    expect(parseRfc3339('2026-07-25t16:05:09+02:00').getTime()).toBe(at);
    expect(parseRfc3339('2026-07-25 11:35:09-02:30').getTime()).toBe(at);
    expect(parseRfc3339('2026-07-25T14:05:09.123456789z').getTime()).toBe(
      at + 123
    );
  });

  it('refuses what Date would roll over or guess at', () => {
    for (const input of [
      'yesterday',
      '',
      '2026-02-29T00:00:00Z',
      '2026-13-01T00:00:00Z',
      '2026-07-25T24:00:00Z',
      '2026-07-25T14:05:09',
      '2026-07-25'
    ])
      expect(refusal(() => parseRfc3339(input))).toEqual({
        tag: 'invalid',
        val: 'date input must be an RFC3339 string or epoch seconds'
      });
  });

  it('writes local time with an offset and drops a zero fraction', () => {
    const date = new Date(2026, 6, 25, 14, 5, 9);
    expect(toRfc3339(date)).toMatch(/^2026-07-25T14:05:09[+-]\d{2}:\d{2}$/);
    expect(parseRfc3339(toRfc3339(date))).toEqual(date);
    date.setMilliseconds(7);
    expect(toRfc3339(date)).toMatch(/^2026-07-25T14:05:09\.007[+-]/);
  });
});

describe('frontmatter', () => {
  it('writes scalars and lists in key order', () => {
    expect(
      frontmatter(
        JSON.stringify({
          title: 'Hi "there"\nyou',
          tags: ['a', 1, true, null],
          draft: false,
          count: 3,
          none: null,
          nested: { b: 1, a: [2] }
        })
      )
    ).toBe(
      '---\ncount: 3\ndraft: false\nnested: {"a":[2],"b":1}\nnone: \n' +
        'tags:\n  - "a"\n  - 1\n  - true\n  - \ntitle: "Hi \\"there\\"\\nyou"\n---\n'
    );
  });

  it('refuses anything but an object', () => {
    expect(refusal(() => frontmatter('[1]'))).toEqual({
      tag: 'invalid',
      val: 'frontmatter expects an object'
    });
    expect(refusal(() => frontmatter('"x"'))).toMatchObject({
      tag: 'invalid'
    });
    expect(refusal(() => frontmatter('{'))).toMatchObject({ tag: 'invalid' });
  });
});

describe('queryNotes', () => {
  // Noon UTC is the same calendar day in every time zone the tests run in.
  const dated = (
    id: string,
    folderId: string | undefined,
    created: string,
    modified: string
  ) => ({
    id,
    title: id,
    tags: [],
    kind: 'markdown',
    folderId,
    folderPath: '',
    created: `${created}T12:00:00Z`,
    modified: `${modified}T12:00:00Z`
  });
  const notes = [
    dated('old', undefined, '2026-10-01', '2026-10-02'),
    dated('edited', undefined, '2026-10-01', '2026-11-20'),
    dated('daily', 'journal', '2026-11-19', '2026-11-19'),
    dated('bad', undefined, 'yesterday', '2026-11-19')
  ];
  const ids = (query: Parameters<typeof queryNotes>[1]) =>
    queryNotes(notes, query).map((d) => d.note.id);

  it('filters by folder, local day and title as the Rust host does', () => {
    // Either day inside the range counts, the newest edit first.
    expect(ids({ days: { first: '2026-11-01', last: '2026-11-30' } })).toEqual([
      'edited',
      'daily',
      'bad'
    ]);
    const all = queryNotes(notes, {});
    expect(all[0]).toMatchObject({
      createdDay: '2026-10-01',
      modifiedDay: '2026-11-20'
    });
    expect(all[2].createdDay).toBe('');
    expect(all[3].note.id).toBe('old');
    expect(ids({ limit: 2 })).toEqual(['edited', 'daily']);
    expect(ids({ folder: { tag: 'folder', val: 'journal' } })).toEqual([
      'daily'
    ]);
    expect(
      ids({
        folder: { tag: 'root' },
        days: { first: '2026-10-02', last: '2026-10-02' }
      })
    ).toEqual(['old']);
    expect(ids({ titles: ['daily', 'missing'] })).toEqual(['daily']);
    expect(
      refusal(() =>
        queryNotes(notes, { days: { first: '2026-11-01', last: 'soon' } })
      )
    ).toMatchObject({ tag: 'invalid' });
  });

  it('counts a note once on each day it was created or edited', () => {
    expect(
      countNotesByDay(notes, { first: '2026-11-01', last: '2026-11-30' })
    ).toEqual([
      { day: '2026-11-19', notes: 2 },
      { day: '2026-11-20', notes: 1 }
    ]);
    expect(
      countNotesByDay(notes, { first: '2026-10-01', last: '2026-10-02' })
    ).toEqual([
      { day: '2026-10-01', notes: 2 },
      { day: '2026-10-02', notes: 1 }
    ]);
  });
});

describe('browserHostImports', () => {
  const note = {
    id: 'n1',
    title: 'Daily',
    tags: [],
    kind: 'markdown',
    folderId: undefined,
    folderPath: '',
    created: 'c',
    modified: 'm'
  };
  const imports = (call: Partial<HostCall> = {}, files?: PluginFiles) =>
    browserHostImports(
      {
        pluginId: 'p',
        granted: [],
        notes: [],
        nativeTools: [],
        ...call
      },
      undefined,
      files
    ) as unknown as Record<
      string,
      Record<string, (...args: never[]) => unknown>
    >;

  it('needs notes.read for the snapshot', () => {
    const denied = imports({ notes: [note] })['mindstream:plugin/notes'];
    expect(refusal(() => denied.all())).toEqual({
      tag: 'denied',
      val: 'notes.read'
    });
    const notes = imports({ granted: ['notes.read'], notes: [note] })[
      'mindstream:plugin/notes'
    ];
    expect(notes.all()).toEqual([note]);
    expect((notes.get as (id: string) => unknown)('n1')).toEqual(note);
    expect((notes.get as (id: string) => unknown)('n2')).toBeUndefined();
    expect(refusal(() => denied.query({} as never))).toEqual({
      tag: 'denied',
      val: 'notes.read'
    });
    expect(refusal(() => denied.countByDay({} as never))).toEqual({
      tag: 'denied',
      val: 'notes.read'
    });
  });

  // Mirrors `storage_without_a_data_dir_fails_loudly` and the storage cases
  // of `missing_permissions_are_denied_per_capability` in host.rs.
  it('needs a grant and a data directory for storage', () => {
    expect(
      refusal(() => imports()['mindstream:plugin/storage'].read())
    ).toEqual({ tag: 'denied', val: 'pluginStorage.read' });
    const reader = imports(
      { granted: ['pluginStorage.read'] },
      new PluginFiles()
    )['mindstream:plugin/storage'] as Record<
      string,
      (...args: string[]) => unknown
    >;
    expect(refusal(() => reader.write('a', 'b'))).toEqual({
      tag: 'denied',
      val: 'pluginStorage.write'
    });
    expect(refusal(() => reader.delete('a'))).toEqual({
      tag: 'denied',
      val: 'pluginStorage.write'
    });
    const writer = imports(
      { granted: ['pluginStorage.write'] },
      new PluginFiles()
    )['mindstream:plugin/storage'] as Record<
      string,
      (...args: string[]) => unknown
    >;
    expect(refusal(() => writer.read('a'))).toEqual({
      tag: 'denied',
      val: 'pluginStorage.read'
    });
    expect(refusal(() => writer.list(''))).toEqual({
      tag: 'denied',
      val: 'pluginStorage.read'
    });
    for (const call of ['read', 'list', 'write', 'delete'])
      expect(
        refusal(() =>
          (
            imports({ granted: ['pluginStorage.read', 'pluginStorage.write'] })[
              'mindstream:plugin/storage'
            ] as Record<string, (...args: string[]) => unknown>
          )[call]('x', 'y')
        )
      ).toEqual({
        tag: 'unavailable',
        val: 'this plugin has no data directory'
      });
  });

  // Mirrors `tool_available` and `tool_run` in host.rs: an undeclared tool is
  // invalid, a declared one the browser does not stand in for unavailable.
  it('runs only the declared tools the browser stands in for', () => {
    const run = vi.fn(() => ({
      statusCode: 0,
      stdout: 'ok',
      stderr: '',
      timedOut: false
    }));
    const tools = browserHostImports(
      {
        pluginId: 'p',
        granted: ['nativeTools.runDeclared'],
        notes: [],
        nativeTools: ['typst', 'tinymist']
      },
      undefined,
      undefined,
      new Map([['typst', run]])
    )['mindstream:plugin/native-tools'] as Record<
      string,
      (id: string, options?: unknown) => unknown
    >;
    expect(tools.available('typst')).toBe(true);
    expect(tools.available('tinymist')).toBe(false);
    expect(tools.available('pandoc')).toBe(false);
    const options = { args: ['--version'], outputBase64: false };
    expect(tools.run('typst', options)).toMatchObject({ stdout: 'ok' });
    expect(run).toHaveBeenCalledWith(options);
    expect(refusal(() => tools.run('tinymist', options))).toEqual({
      tag: 'unavailable',
      val: "tool 'tinymist' is not available"
    });
    expect(refusal(() => tools.run('pandoc', options))).toEqual({
      tag: 'invalid',
      val: "tool 'pandoc' is not declared in the manifest"
    });
    const denied = imports({ nativeTools: ['typst'] })[
      'mindstream:plugin/native-tools'
    ] as Record<string, (id: string) => unknown>;
    expect(refusal(() => denied.available('typst'))).toEqual({
      tag: 'denied',
      val: 'nativeTools.runDeclared'
    });
    expect(refusal(() => denied.run('typst'))).toEqual({
      tag: 'denied',
      val: 'nativeTools.runDeclared'
    });
  });

  it('caps random bytes per call', () => {
    const runtime = imports()['mindstream:plugin/runtime'] as Record<
      string,
      (len: number) => Uint8Array
    >;
    expect(runtime.randomBytes(65536)).toHaveLength(65536);
    expect(() => runtime.randomBytes(65537)).toThrow(
      'random-bytes: at most 65536 bytes per call'
    );
  });
});

// Mirrors `ink_calls_reach_only_the_subject_and_its_page`,
// `recognized_text_is_checked_against_the_snapshot_and_kept_for_later` and
// `queued_jobs_are_checked_and_collected` in host.rs.
describe('jobs and ink imports', () => {
  const inkCall = (
    granted: string[],
    activeRecognizer: boolean,
    editable: boolean
  ): HostCall => ({
    pluginId: 'com.test.plugin',
    granted,
    notes: [],
    nativeTools: [],
    activeRecognizer,
    ink: {
      noteId: 'n',
      pageId: 'a',
      note: {
        editable,
        pages: [
          { id: 'a', signature: '1:a', hasStrokes: true },
          { id: 'b', signature: '0:0', hasStrokes: false }
        ],
        rendered: { png: new Uint8Array([1, 2]), signature: '1:a' }
      }
    }
  });
  const ink = (call: HostCall, effects?: HostEffects) =>
    browserHostImports(call, effects)['mindstream:plugin/ink'] as Record<
      string,
      (...args: unknown[]) => unknown
    >;

  it('reach only the subject and render only its page', () => {
    const host = ink(inkCall(['ink.read'], false, true));
    expect((host.pages('n') as { pages: unknown[] }).pages).toHaveLength(2);
    expect(refusal(() => host.pages('other'))).toMatchObject({
      tag: 'invalid'
    });
    expect(host.renderPage('n', 'a')).toMatchObject({ signature: '1:a' });
    expect(refusal(() => host.renderPage('n', 'b'))).toMatchObject({
      tag: 'invalid'
    });
    expect(refusal(() => ink(inkCall([], false, true)).pages('n'))).toEqual({
      tag: 'denied',
      val: 'ink.read'
    });
  });

  it('check recognized text against the snapshot and keep it for later', () => {
    const both = ['ink.read', 'ink.writeRecognizedText'];
    const write = (call: HostCall, page: string, signature: string) =>
      refusal(() => ink(call).setRecognizedText('n', page, signature, 'hi'));
    expect(write(inkCall(['ink.read'], true, true), 'a', '1:a')).toEqual({
      tag: 'denied',
      val: 'ink.writeRecognizedText'
    });
    expect(write(inkCall(both, false, true), 'a', '1:a')).toEqual({
      tag: 'not-active-recognizer'
    });
    expect(write(inkCall(both, true, false), 'a', '1:a')).toEqual({
      tag: 'read-only'
    });
    for (const [page, signature] of [
      ['a', '1:old'],
      ['b', '0:0'],
      ['gone', '1:a']
    ])
      expect(write(inkCall(both, true, true), page, signature)).toEqual({
        tag: 'stale'
      });
    const effects: HostEffects = { jobs: [], texts: [] };
    const host = ink(inkCall(both, true, true), effects);
    host.setRecognizedText('n', 'a', '1:a', 'hi');
    host.setRecognizedText('n', 'a', '1:a', 'hi');
    expect(effects.texts).toEqual([
      { noteId: 'n', pageId: 'a', signature: '1:a', text: 'hi' }
    ]);
  });

  it('check and collect queued jobs', () => {
    const effects: HostEffects = { jobs: [], texts: [] };
    const jobs = browserHostImports(
      { pluginId: 'p', granted: [], notes: [], nativeTools: [] },
      effects
    )['mindstream:plugin/jobs'] as { queue(job: unknown): void };
    const job = (payload: string, extra = {}) => ({
      dedupeKey: 'k',
      payload,
      prepare: 'prepare',
      continuation: 'done',
      note: 'n',
      ...extra
    });
    jobs.queue(job('{}'));
    expect(refusal(() => jobs.queue(job('not json')))).toMatchObject({
      tag: 'invalid'
    });
    expect(
      refusal(() => jobs.queue(job(`"${'x'.repeat(16 * 1024)}"`)))
    ).toMatchObject({ tag: 'invalid' });
    expect(
      refusal(() => jobs.queue(job('{}', { note: undefined, page: 'a' })))
    ).toMatchObject({ tag: 'invalid' });
    expect(effects.jobs).toEqual([
      {
        dedupeKey: 'k',
        payload: '{}',
        prepare: 'prepare',
        continuation: 'done',
        noteId: 'n',
        pageId: undefined
      }
    ]);
  });
});

describe('note data imports', () => {
  const both = ['noteData.read', 'noteData.write'];
  const dataCall = (
    granted: string[],
    note: { editable: boolean; entries?: Record<string, string> } | null = {
      editable: true
    }
  ): HostCall => ({
    pluginId: 'com.test.plugin',
    granted,
    notes: [],
    nativeTools: [],
    noteData: {
      noteId: 'n',
      note: note ? { entries: { kept: '1' }, ...note } : undefined
    }
  });
  const data = (call: HostCall, effects?: HostEffects) =>
    browserHostImports(call, effects)['mindstream:plugin/note-data'] as Record<
      string,
      (...args: unknown[]) => unknown
    >;

  it('read their own writes and collect them', () => {
    const effects: HostEffects = { jobs: [], texts: [] };
    const host = data(dataCall(both), effects);
    expect(host.get('n', 'kept')).toBe('1');
    host.set('n', 'a', '{"x":1}');
    host.delete('n', 'kept');
    host.delete('n', 'missing');
    expect(host.keys('n')).toEqual(['a']);
    expect(host.get('n', 'kept')).toBeUndefined();
    host.set('n', '__proto__', '2');
    expect(host.get('n', '__proto__')).toBe('2');
    expect(host.keys('n')).toEqual(['__proto__', 'a']);
    expect(effects.noteData).toEqual([
      { noteId: 'n', key: 'a', value: '{"x":1}' },
      { noteId: 'n', key: 'kept', value: null },
      { noteId: 'n', key: '__proto__', value: '2' }
    ]);
  });

  it('reach only the subject and need their grants', () => {
    const host = data(dataCall(both));
    expect(refusal(() => host.keys('other'))).toMatchObject({
      tag: 'invalid'
    });
    expect(
      refusal(() => data(dataCall(['noteData.read'])).set('n', 'a', '1'))
    ).toEqual({ tag: 'denied', val: 'noteData.write' });
    expect(refusal(() => data(dataCall(['noteData.write'])).keys('n'))).toEqual(
      { tag: 'denied', val: 'noteData.read' }
    );
    expect(refusal(() => data(dataCall(both, null)).keys('n'))).toMatchObject({
      tag: 'unavailable'
    });
  });

  it('need the permission to find', () => {
    expect(refusal(() => data(dataCall([])).find('k', '1', '2'))).toEqual({
      tag: 'denied',
      val: 'noteData.read'
    });
  });

  it('refuse what could not be stored and keep the old value', () => {
    const effects: HostEffects = { jobs: [], texts: [] };
    const host = data(dataCall(both), effects);
    for (const key of ['', 'k'.repeat(513)])
      expect(refusal(() => host.set('n', key, '1'))).toMatchObject({
        tag: 'invalid'
      });
    expect(refusal(() => host.set('n', 'a', '{nope'))).toMatchObject({
      tag: 'invalid'
    });
    const fits = `"${'x'.repeat(64 * 1024 - 8)}"`;
    host.set('n', 'a', fits);
    const tooBig = refusal(() => host.set('n', 'b', '1'));
    expect(tooBig).toMatchObject({ tag: 'invalid' });
    expect(String((tooBig as { val: string }).val)).toContain('65536');
    expect(host.get('n', 'a')).toBe(fits);
    expect(effects.noteData).toHaveLength(1);
    const blocked: HostEffects = { jobs: [], texts: [] };
    expect(
      refusal(() =>
        data(dataCall(both, { editable: false }), blocked).set('n', 'a', '1')
      )
    ).toMatchObject({ tag: 'unavailable' });
    expect(blocked.noteData ?? []).toEqual([]);
  });

  it('let data a merge took past the cap shrink', () => {
    const half = `"${'x'.repeat(32 * 1024)}"`;
    const host = data(
      dataCall(both, { editable: true, entries: { a: half, b: half, c: '1' } })
    );
    expect(refusal(() => host.set('n', 'd', '1'))).toMatchObject({
      tag: 'invalid'
    });
    host.delete('n', 'c');
    host.set('n', 'a', '1');
    expect(host.keys('n')).toEqual(['a', 'b']);
  });
});

// Mirrors `storage_round_trips_lists_and_deletes` and
// `storage_refuses_escapes_and_oversized_files` in host.rs, and the path
// tests in paths.rs. OPFS has no symlinks, so the symlink cases have none.
describe('storage imports', () => {
  type Storage = {
    read(path: string): string | undefined;
    list(path: string): { name: string; isDir: boolean; sizeBytes: bigint }[];
    write(path: string, contents: string): void;
    delete(path: string): void;
  };
  const storage = (files = new PluginFiles()) => ({
    files,
    host: browserHostImports(
      {
        pluginId: 'p',
        granted: ['pluginStorage.read', 'pluginStorage.write'],
        notes: [],
        nativeTools: []
      },
      undefined,
      files
    )['mindstream:plugin/storage'] as unknown as Storage
  });

  it('round-trips, lists and deletes', () => {
    const { host, files } = storage();
    expect(host.read('state.json')).toBeUndefined();
    host.write('b.txt', 'second');
    host.write('a.txt', 'first');
    host.write('dir/nested.txt', 'deep');
    expect(host.read('a.txt')).toBe('first');
    expect(host.read('dir')).toBeUndefined();
    expect(host.list('').map((e) => [e.name, e.isDir])).toEqual([
      ['a.txt', false],
      ['b.txt', false],
      ['dir', true]
    ]);
    expect(host.list('dir')[0].sizeBytes).toBe(4n);
    expect(host.list('missing')).toEqual([]);
    expect(host.list('a.txt')).toEqual([]);

    host.delete('a.txt');
    host.delete('dir');
    host.delete('never-was');
    expect(host.read('a.txt')).toBeUndefined();
    expect(host.list('').map((e) => e.name)).toEqual(['b.txt']);
    expect(files.changes).toEqual([
      { kind: 'write', path: ['b.txt'], text: 'second' },
      { kind: 'write', path: ['a.txt'], text: 'first' },
      { kind: 'write', path: ['dir', 'nested.txt'], text: 'deep' },
      { kind: 'delete', path: ['a.txt'] },
      { kind: 'delete', path: ['dir'] }
    ]);
  });

  it('keeps a directory when its last file goes, and counts bytes', () => {
    const { host } = storage();
    host.write('dir/ü.txt'.replace('ü', 'u'), 'ü');
    expect(host.list('dir')[0].sizeBytes).toBe(2n);
    host.delete('dir/u.txt');
    expect(host.list('')).toEqual([
      { name: 'dir', isDir: true, sizeBytes: 0n }
    ]);
  });

  it('refuses escapes and oversized files', () => {
    const { host, files } = storage();
    for (const path of ['../escape.txt', '/etc/passwd', 'a/../../b.txt'])
      expect(refusal(() => host.write(path, 'x'))).toEqual({
        tag: 'invalid',
        val: `unsafe plugin storage path '${path}'`
      });
    expect(
      refusal(() =>
        host.write('big.txt', 'x'.repeat(MAX_STORAGE_FILE_BYTES + 1))
      )
    ).toEqual({
      tag: 'invalid',
      val: `storage.write: 'big.txt' exceeds ${MAX_STORAGE_FILE_BYTES} bytes`
    });
    expect(files.changes).toEqual([]);
  });

  it('refuses to read a file larger than a write allows', () => {
    const files = new PluginFiles(
      new Map([['big.txt', { text: '', bytes: MAX_STORAGE_FILE_BYTES + 1 }]])
    );
    expect(refusal(() => storage(files).host.read('big.txt'))).toEqual({
      tag: 'invalid',
      val: `storage.read: 'big.txt' is larger than ${MAX_STORAGE_FILE_BYTES} bytes`
    });
  });

  it('splits paths as Rust reads them', () => {
    const { host } = storage();
    host.write('a//b/', 'x');
    host.write('c/./d', 'y');
    expect(host.read('a/b')).toBe('x');
    expect(host.read('c/d')).toBe('y');
    expect(host.list('a/').map((e) => e.name)).toEqual(['b']);
    expect(refusal(() => host.write('', 'x'))).toEqual({
      tag: 'invalid',
      val: 'plugin storage path is empty'
    });
    for (const bad of ['./a', 'a\\b', '.', 'cache/../escape'])
      expect(refusal(() => host.read(bad))).toEqual({
        tag: 'invalid',
        val: `unsafe plugin storage path '${bad}'`
      });
    for (const [path, segment] of [
      ['a b', 'a b'],
      ['dir/ü', 'ü']
    ])
      expect(refusal(() => host.write(path, 'x'))).toEqual({
        tag: 'invalid',
        val: `unsafe plugin storage path segment '${segment}'`
      });
  });

  it('fails where the app would get an I/O error', () => {
    const { host } = storage();
    host.write('file', 'x');
    host.write('dir/inner', 'y');
    expect(refusal(() => host.write('file/inner', 'z'))).toMatchObject({
      tag: 'failed'
    });
    expect(refusal(() => host.write('dir', 'z'))).toMatchObject({
      tag: 'failed'
    });
    expect(host.read('file/inner')).toBeUndefined();
    host.delete('file/inner');
  });
});

// `src-tauri/plugin-runtime/tests/host_cases.rs` and the SDK's
// `mock-host.test.ts` run the same file.
describe('host_cases.json', () => {
  const ownZone = process.env.TZ;
  beforeAll(() => {
    process.env.TZ = cases.timeZone;
  });
  afterAll(() => {
    if (ownZone === undefined) delete process.env.TZ;
    else process.env.TZ = ownZone;
  });

  const call: HostCall = {
    pluginId: 'com.example.plugin',
    granted: ['notes.read', 'noteData.read', 'noteData.write'],
    notes: [],
    nativeTools: [],
    noteIndex: cases.find.index.map(({ note, value }) => ({
      noteId: note,
      key: 'k',
      json: value
    })),
    noteData: { noteId: 'n', note: { editable: true, entries: {} } }
  };
  const imports = browserHostImports(call);
  /** What `run` returns, or null for a refusal of what the plugin passed. */
  function answer<T>(run: () => T): T | null {
    try {
      return run();
    } catch (error) {
      expect(error).toMatchObject({ payload: { tag: 'invalid' } });
      return null;
    }
  }

  it.each(cases.clockAdd)('adds $amount $unit to $at', (c) => {
    const clock = imports['mindstream:plugin/clock'] as {
      add(at: string, amount: bigint, unit: string): string;
    };
    expect(answer(() => clock.add(c.at, BigInt(c.amount), c.unit))).toBe(
      c.expect
    );
  });

  it.each(cases.days)('takes $day as a day: $valid', ({ day, valid }) => {
    const found = answer(() =>
      queryNotes([], { days: { first: day, last: day } })
    );
    expect(found !== null).toBe(valid);
  });

  it('sorts the newest edit first', () => {
    const notes = cases.newestFirst.map(({ id, modified }) => ({
      id,
      title: id,
      tags: [],
      kind: 'markdown',
      folderId: undefined,
      folderPath: '',
      created: modified,
      modified
    }));
    expect(
      queryNotes(notes.toReversed(), {}).map(({ note }) => note.id)
    ).toEqual(cases.newestFirst.map(({ id }) => id));
  });

  const noteData = imports['mindstream:plugin/note-data'] as {
    find(key: string, first: string, last: string): { note: string }[];
    set(note: string, key: string, value: string): void;
  };
  it.each(cases.find.cases)('finds $first to $last', (c) => {
    const found = answer(() => noteData.find('k', c.first, c.last));
    expect(found && found.map(({ note }) => note)).toEqual(c.expect);
  });

  const jobs = imports['mindstream:plugin/jobs'] as {
    queue(job: Record<string, string>): void;
  };
  it.each(cases.json)('takes $text as JSON: $valid', ({ text, valid }) => {
    const takes = (run: () => unknown) =>
      answer(() => {
        run();
        return true;
      }) !== null;
    expect(takes(() => noteData.set('n', 'k', text))).toBe(valid);
    const job = { dedupeKey: 'k', prepare: 'prepare', continuation: 'finish' };
    expect(takes(() => jobs.queue({ ...job, payload: text }))).toBe(valid);
    // Frontmatter wants an object, which not every case is.
    if (text.startsWith('{'))
      expect(takes(() => frontmatter(text))).toBe(valid);
  });
});
