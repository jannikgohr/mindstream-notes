import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  browserProvidesTool,
  runTypst,
  typstArgs,
  type TypstEngine
} from './browser-tools';

afterEach(() => vi.unstubAllEnvs());

describe('typstArgs', () => {
  it('reads what the Typst plugin sends', () => {
    expect(typstArgs(['compile', '--format', 'pdf', '-', '-'])).toEqual({
      format: 'pdf',
      page: undefined
    });
    expect(
      typstArgs(['compile', '--format', 'png', '--pages', '3', '-', '-'])
    ).toEqual({ format: 'png', page: 3 });
  });

  it('refuses what the compiler in the browser cannot do', () => {
    expect(typstArgs(['watch', '-', '-'])).toBe("unsupported command 'watch'");
    expect(typstArgs(['compile', 'main.typ', 'out.pdf'])).toBe(
      'only standard input and output are supported'
    );
    expect(typstArgs(['compile', '--root', '.', '-', '-'])).toBe(
      "unsupported argument '--root'"
    );
    expect(typstArgs(['compile', '--format', 'html', '-', '-'])).toBe(
      "unsupported format 'html'"
    );
    expect(
      typstArgs(['compile', '--format', 'svg', '--pages', '1-3', '-', '-'])
    ).toBe("unsupported page selection '1-3'");
    expect(typstArgs(['compile', '--pages', '2', '-', '-'])).toBe(
      'a page can be selected for png and svg only'
    );
  });
});

describe('runTypst', () => {
  const engine = (status: number, output: number[], stderr = '') => {
    const free = vi.fn();
    const compile = vi.fn(() => ({
      status,
      output: new Uint8Array(output),
      stderr,
      free
    }));
    return { engine: { compile } as TypstEngine, compile, free };
  };

  it('answers as the process runner does, base64 for binary output', () => {
    const { engine: typst, compile, free } = engine(0, [37, 80, 68, 70]);
    expect(
      runTypst(typst, {
        args: ['compile', '--format', 'pdf', '-', '-'],
        stdin: '= Hi',
        outputBase64: true
      })
    ).toEqual({
      statusCode: 0,
      stdout: '',
      stdoutBase64: 'JVBERg==',
      stderr: '',
      timedOut: false
    });
    expect(compile).toHaveBeenCalledWith('= Hi', 'pdf', undefined, undefined);
    expect(free).toHaveBeenCalled();
    expect(
      runTypst(typst, {
        args: ['compile', '--format', 'svg', '--pages', '2', '-', '-'],
        outputBase64: false
      })
    ).toMatchObject({ statusCode: 0, stdout: '%PDF' });
    expect(compile).toHaveBeenLastCalledWith('', 'svg', 2, undefined);
  });

  it('passes a failed compile on and refuses unknown arguments', () => {
    const { engine: typst } = engine(1, [], 'error: unknown variable: x\n');
    expect(
      runTypst(typst, { args: ['compile', '-', '-'], outputBase64: true })
    ).toMatchObject({
      statusCode: 1,
      stdoutBase64: '',
      stderr: 'error: unknown variable: x\n'
    });
    expect(
      runTypst(typst, { args: ['query', '-'], outputBase64: false })
    ).toEqual({
      statusCode: 2,
      stdout: '',
      stderr: "error: unsupported command 'query'\n",
      timedOut: false
    });
  });
});

describe('runTypst with a time limit', () => {
  const NOW = 1_000_000;
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(NOW);
  });
  afterEach(() => vi.useRealTimers());

  /** An engine whose compile traps once `ms` of fake time have passed. */
  const trapping = (ms: number) => ({
    compile: vi.fn(() => {
      vi.setSystemTime(NOW + ms);
      throw new WebAssembly.RuntimeError('unreachable');
    })
  });
  const options = (timeoutMs?: number) => ({
    args: ['compile', '--format', 'png', '-', '-'],
    timeoutMs,
    outputBase64: true
  });

  it('gives the compiler its deadline and reports a compile that ran past it as timed out', () => {
    const typst = trapping(250);
    const broken = vi.fn();
    expect(runTypst(typst, options(250), broken)).toEqual({
      statusCode: undefined,
      stdout: '',
      stdoutBase64: '',
      stderr: '',
      timedOut: true
    });
    expect(typst.compile).toHaveBeenCalledWith('', 'png', undefined, NOW + 250);
    expect(broken).toHaveBeenCalled();
  });

  it('reports a compile that returned past its deadline as timed out', () => {
    const free = vi.fn();
    const slow = {
      compile: vi.fn(() => {
        vi.setSystemTime(NOW + 300);
        return { status: 0, output: new Uint8Array([1]), stderr: '', free };
      })
    };
    const broken = vi.fn();
    expect(runTypst(slow, options(250), broken)).toMatchObject({
      statusCode: undefined,
      stdoutBase64: '',
      timedOut: true
    });
    expect(free).toHaveBeenCalled();
    expect(broken).not.toHaveBeenCalled();
  });

  it('treats a trap while reading the result as a crash', () => {
    const broken = vi.fn();
    const typst = {
      compile: () => ({
        status: 0,
        get output(): Uint8Array {
          throw new WebAssembly.RuntimeError('unreachable');
        },
        stderr: '',
        free() {}
      })
    };
    expect(runTypst(typst, options(250), broken)).toMatchObject({
      stderr: 'error: the Typst compiler failed: unreachable\n',
      timedOut: false
    });
    expect(broken).toHaveBeenCalled();
  });

  it('reports a compiler that fails before its deadline as failed', () => {
    const typst = trapping(10);
    const broken = vi.fn();
    expect(runTypst(typst, options(250), broken)).toMatchObject({
      statusCode: undefined,
      stderr: 'error: the Typst compiler failed: unreachable\n',
      timedOut: false
    });
    expect(broken).toHaveBeenCalled();
    expect(runTypst(trapping(10), options(), vi.fn())).toMatchObject({
      timedOut: false
    });
  });
});

it('stands in for typst only in a build that has its compiler', () => {
  expect(browserProvidesTool('typst')).toBe(false);
  vi.stubEnv('VITE_TYPST_COMPILER', '/typst/abc/');
  expect(browserProvidesTool('typst')).toBe(true);
  expect(browserProvidesTool('pandoc')).toBe(false);
});
