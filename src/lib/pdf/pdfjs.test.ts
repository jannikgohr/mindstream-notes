import { version } from 'pdfjs-dist/package.json';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { tUi } from '$lib/settings/i18n.svelte';

const fn = () => {};
const modernScope = () =>
  ({
    Promise: { try: fn, withResolvers: fn },
    Uint8Array: Object.assign(fn, {
      prototype: { toHex: fn, toBase64: fn },
      fromBase64: fn
    }),
    Map: { prototype: { getOrInsertComputed: fn } },
    WeakMap: { prototype: { getOrInsertComputed: fn } },
    Set: { prototype: { intersection: fn } },
    ArrayBuffer: { prototype: { transferToFixedLength: fn } },
    Iterator: { prototype: { some: fn, find: fn } },
    Math: { sumPrecise: fn },
    URL: { parse: fn },
    RegExp: { escape: fn }
  }) as unknown as typeof globalThis;

describe('needsLegacyPdfjs', () => {
  it('keeps the modern build only when every function it calls exists', async () => {
    const { needsLegacyPdfjs } = await import('./pdfjs');
    expect(needsLegacyPdfjs(modernScope())).toBe(false);

    const oldWebView = modernScope();
    Object.assign(oldWebView.Map.prototype, { getOrInsertComputed: undefined });
    expect(needsLegacyPdfjs(oldWebView)).toBe(true);
  });
});

describe('loadPdfjs on an engine that lacks only Promise.try', () => {
  const stubs: [object, string, PropertyDescriptor | undefined][] = [];
  const stub = (owner: object, name: string, value: unknown) => {
    stubs.push([owner, name, Object.getOwnPropertyDescriptor(owner, name)]);
    Object.defineProperty(owner, name, {
      value,
      configurable: true,
      writable: true
    });
  };

  beforeEach(() => {
    vi.resetModules();
    const iterator = Reflect.get(globalThis, 'Iterator').prototype;
    for (const [owner, name] of [
      [Promise, 'withResolvers'],
      [Uint8Array.prototype, 'toHex'],
      [Uint8Array.prototype, 'toBase64'],
      [Uint8Array, 'fromBase64'],
      [Map.prototype, 'getOrInsertComputed'],
      [WeakMap.prototype, 'getOrInsertComputed'],
      [Set.prototype, 'intersection'],
      [ArrayBuffer.prototype, 'transferToFixedLength'],
      [iterator, 'some'],
      [iterator, 'find'],
      [Math, 'sumPrecise'],
      [URL, 'parse'],
      [RegExp, 'escape']
    ] as const)
      if (typeof Reflect.get(owner, name) !== 'function') stub(owner, name, fn);
    stub(Promise, 'try', undefined);
  });

  afterEach(() => {
    vi.doUnmock('pdfjs-dist/legacy/build/pdf.mjs');
    vi.doUnmock('pdfjs-dist/legacy/web/pdf_viewer.mjs');
    for (const [owner, name, descriptor] of stubs.splice(0).reverse())
      if (descriptor) Object.defineProperty(owner, name, descriptor);
      else Reflect.deleteProperty(owner, name);
  });

  it('pairs the viewer with the legacy core after its polyfills load', async () => {
    vi.doMock('pdfjs-dist/legacy/build/pdf.mjs', () => {
      // The legacy core polyfills what was missing.
      stub(Promise, 'try', fn);
      return { GlobalWorkerOptions: { workerSrc: '' } };
    });
    vi.doMock('pdfjs-dist/legacy/web/pdf_viewer.mjs', () => ({
      build: 'legacy'
    }));
    const { loadPdfjs, loadPdfViewer } = await import('./pdfjs');

    const pdfjs = await loadPdfjs();
    expect(pdfjs.GlobalWorkerOptions.workerSrc).toContain('legacy');
    expect(await loadPdfViewer()).toMatchObject({ build: 'legacy' });
  });

  it('says the engine is too old when the legacy build fails to load', async () => {
    vi.doMock('pdfjs-dist/legacy/build/pdf.mjs', () => {
      throw new SyntaxError("Unexpected token '#'");
    });
    const { loadPdfjs } = await import('./pdfjs');

    await expect(loadPdfjs()).rejects.toThrow(tUi('pdf.engineTooOld'));
  });
});

/**
 * Before you raise this, look for newer functions that the modern `pdf.mjs`,
 * `pdf.worker.mjs` and `pdf_viewer.mjs` call without a fallback, and add them
 * to `needsLegacyPdfjs`. The `core-js/modules` named in the legacy files, set
 * against those of the old version, show most of them.
 */
it('was checked against the installed pdf.js', () => {
  expect(version).toBe('6.0.227');
});
