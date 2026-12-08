import { describe, expect, it } from 'vitest';
import {
  MAX_INPUT_BYTES,
  type BatchCommand,
  type BatchFailure,
  type BatchOperation,
  type BatchReply
} from './browser-batch';
import { browserHostImports, clockFormat, parseRfc3339 } from './browser-host';
import { PluginFiles } from './browser-storage';

// Mirrors the tests in `src-tauri/plugin-runtime/src/wasm/batch.rs`. The
// deadline and cancellation case has no counterpart: an overrun terminates
// the plugin's Worker.

const lit = (val: string) => ({ tag: 'literal' as const, val });
const previous = (val: number) => ({ tag: 'previous' as const, val });
const cmd = (operation: BatchOperation, keep: boolean): BatchCommand => ({
  operation,
  keep
});
const write = (path: string, contents = 'saved') =>
  cmd(
    { tag: 'storage-write', val: { path: lit(path), contents: lit(contents) } },
    false
  );

function host(granted: string[], files?: PluginFiles) {
  const imports = browserHostImports(
    { pluginId: 'p', granted, notes: [], nativeTools: ['missing'] },
    undefined,
    files
  );
  return (commands: BatchCommand[]) =>
    (
      imports['mindstream:plugin/batch'].execute as (
        c: BatchCommand[]
      ) => BatchReply[]
    )(commands);
}

function failure(run: () => unknown): BatchFailure {
  try {
    run();
  } catch (error) {
    return (error as { payload: BatchFailure }).payload;
  }
  throw new Error('the batch did not fail');
}

describe('batch.execute', () => {
  it('runs mixed capabilities and feeds an unkept result forward', () => {
    const files = new PluginFiles();
    const execute = host(
      [
        'notes.read',
        'pluginStorage.read',
        'pluginStorage.write',
        'nativeTools.runDeclared'
      ],
      files
    );
    expect(execute([])).toEqual([]);
    const out = execute([
      cmd({ tag: 'frontmatter', val: lit('{"z":1}') }, false),
      cmd(
        {
          tag: 'storage-write',
          val: { path: lit('value.txt'), contents: previous(0) }
        },
        false
      ),
      cmd({ tag: 'storage-read', val: lit('value.txt') }, true),
      cmd({ tag: 'has-permission', val: lit('notes.read') }, true),
      cmd({ tag: 'notes-all' }, true),
      cmd({ tag: 'notes-get', val: lit('none') }, true),
      cmd({ tag: 'tool-available', val: lit('missing') }, true),
      cmd({ tag: 'storage-list', val: lit('') }, true),
      cmd({ tag: 'storage-delete', val: lit('value.txt') }, true),
      cmd({ tag: 'uuid' }, true),
      cmd({ tag: 'random-bytes', val: 8 }, true),
      cmd({ tag: 'now-millis' }, true),
      cmd({ tag: 'now' }, true),
      cmd(
        { tag: 'log', val: { level: 'info', message: lit('batch test') } },
        false
      )
    ]);
    expect(out).toHaveLength(11);
    expect(out[0].index).toBe(2);
    expect(out[0].value).toEqual({
      tag: 'optional-text',
      val: '---\nz: 1\n---\n'
    });
    expect(out[1].value).toEqual({ tag: 'boolean', val: true });
    expect(out[2].value).toEqual({ tag: 'notes', val: [] });
    expect(out[3].value).toEqual({ tag: 'note', val: undefined });
    expect(out[4].value).toEqual({ tag: 'boolean', val: false });
    expect(out[5].value).toEqual({
      tag: 'entries',
      val: [{ name: 'value.txt', isDir: false, sizeBytes: 13n }]
    });
    expect(out[6].value).toEqual({ tag: 'none' });
    expect(out[7].value).toMatchObject({ tag: 'text' });
    expect((out[8].value as { val: Uint8Array }).val).toHaveLength(8);
    expect(out[9].value).toMatchObject({ tag: 'number' });
    expect(out[10].value).toMatchObject({ tag: 'text' });
    expect(files.read('value.txt')).toBeUndefined();
  });

  it('chains clock results as the scalar calls do', () => {
    const now = '2026-01-31T12:00:00Z';
    const add = browserHostImports({
      pluginId: 'p',
      granted: [],
      notes: [],
      nativeTools: []
    })['mindstream:plugin/clock'].add as (
      t: string,
      n: bigint,
      u: string
    ) => string;
    const expected = clockFormat(
      parseRfc3339(add(now, 1n, 'month')),
      'YYYY-MM-DD',
      'de'
    );
    const out = host([])([
      cmd(
        {
          tag: 'clock-add',
          val: { timestamp: lit(now), amount: 1n, unit: 'month' }
        },
        false
      ),
      cmd(
        {
          tag: 'clock-format',
          val: {
            timestamp: previous(0),
            pattern: lit('YYYY-MM-DD'),
            locale: lit('de')
          }
        },
        true
      )
    ]);
    expect(out).toEqual([{ index: 1, value: { tag: 'text', val: expected } }]);
  });

  it('validates the whole plan before any side effect', () => {
    const files = new PluginFiles();
    const execute = host(['pluginStorage.write'], files);
    for (const reference of [0, 1, 2, 2 ** 32 - 1]) {
      const err = failure(() =>
        execute([
          write('first.txt'),
          cmd({ tag: 'frontmatter', val: previous(reference) }, true)
        ])
      );
      expect(err).toEqual({
        index: 1,
        phase: 'validation',
        completed: 0,
        replies: [],
        cause: {
          tag: 'invalid',
          val: 'batch: reference must point to an earlier text-producing operation'
        }
      });
    }
    const err = failure(() =>
      execute([
        write('first.txt'),
        cmd({ tag: 'frontmatter', val: lit('a'.repeat(MAX_INPUT_BYTES)) }, true)
      ])
    );
    expect(err.cause).toEqual({
      tag: 'invalid',
      val: 'batch: literal input exceeds 1 MiB'
    });
    expect(files.changes).toEqual([]);
  });

  it('stops at a refused command and keeps what ran before it', () => {
    const files = new PluginFiles();
    const err = failure(() =>
      host(
        ['pluginStorage.write'],
        files
      )([
        write('first.txt'),
        cmd({ tag: 'frontmatter', val: lit('{"title":"Saved"}') }, true),
        cmd({ tag: 'notes-all' }, true),
        write('later.txt')
      ])
    );
    expect(err).toEqual({
      index: 2,
      phase: 'execution',
      completed: 2,
      replies: [
        { index: 1, value: { tag: 'text', val: '---\ntitle: "Saved"\n---\n' } }
      ],
      cause: { tag: 'denied', val: 'notes.read' }
    });
    expect(files.changes.map((change) => change.path)).toEqual([['first.txt']]);
  });

  it('keeps path checks for referenced paths and refuses missing text', () => {
    const files = new PluginFiles();
    files.write('path.txt', '../escape.txt');
    const execute = host(['pluginStorage.read', 'pluginStorage.write'], files);
    let err = failure(() =>
      execute([
        cmd({ tag: 'storage-read', val: lit('path.txt') }, false),
        cmd(
          {
            tag: 'storage-write',
            val: { path: previous(0), contents: lit('bad') }
          },
          true
        )
      ])
    );
    expect(err).toMatchObject({
      index: 1,
      cause: {
        tag: 'invalid',
        val: "unsafe plugin storage path '../escape.txt'"
      }
    });
    err = failure(() =>
      execute([
        cmd({ tag: 'storage-read', val: lit('missing') }, false),
        cmd({ tag: 'frontmatter', val: previous(0) }, true)
      ])
    );
    expect(err).toMatchObject({
      index: 1,
      cause: { tag: 'invalid', val: 'batch: reference has no text value' }
    });
  });

  it('keeps the permission and declared-tool policy for tool runs', () => {
    const run = cmd(
      {
        tag: 'tool-run',
        val: { toolId: lit('missing'), args: [], outputBase64: false }
      },
      true
    );
    expect(failure(() => host([])([run])).cause).toEqual({
      tag: 'denied',
      val: 'nativeTools.runDeclared'
    });
    expect(
      failure(() => host(['nativeTools.runDeclared'])([run])).cause.tag
    ).toBe('unavailable');
  });

  it('limits inputs and counts unkept results against the output cap', () => {
    const execute = host([]);
    const tooManyArgs = cmd(
      {
        tag: 'tool-run',
        val: {
          toolId: lit('missing'),
          args: Array.from({ length: 1025 }, () => lit('')),
          outputBase64: false
        }
      },
      true
    );
    expect(failure(() => execute([tooManyArgs])).cause).toEqual({
      tag: 'invalid',
      val: 'batch: at most 1024 text inputs'
    });
    expect(
      failure(() =>
        execute(
          Array.from({ length: 129 }, () => cmd({ tag: 'now-millis' }, false))
        )
      )
    ).toEqual({
      index: 0,
      phase: 'validation',
      completed: 0,
      replies: [],
      cause: { tag: 'invalid', val: 'batch: at most 128 commands' }
    });
    const err = failure(() =>
      execute(
        Array.from({ length: 128 }, (_, i) =>
          cmd({ tag: 'random-bytes', val: 65536 }, i === 0 || i === 127)
        )
      )
    );
    expect(err).toMatchObject({
      index: 127,
      phase: 'result-limit',
      completed: 128,
      cause: { tag: 'invalid', val: 'batch: result data exceeds 8 MiB' }
    });
    expect(err.replies).toHaveLength(1);
    expect(err.replies[0].index).toBe(0);
    expect((err.replies[0].value as { val: Uint8Array }).val).toHaveLength(
      65536
    );
    expect(
      failure(() => execute([cmd({ tag: 'random-bytes', val: 65537 }, true)]))
    ).toEqual({
      index: 0,
      phase: 'execution',
      completed: 0,
      replies: [],
      cause: {
        tag: 'invalid',
        val: 'random-bytes: at most 65536 bytes per call'
      }
    });
  });

  it('lets a trap through rather than turn it into a failure record', () => {
    const imports = browserHostImports({
      pluginId: 'p',
      granted: [],
      notes: [],
      nativeTools: []
    });
    imports['mindstream:plugin/runtime'].uuid = () => {
      throw new Error('trap');
    };
    expect(() =>
      (
        imports['mindstream:plugin/batch'].execute as (
          c: BatchCommand[]
        ) => unknown
      )([cmd({ tag: 'uuid' }, true)])
    ).toThrow('trap');
  });
});
