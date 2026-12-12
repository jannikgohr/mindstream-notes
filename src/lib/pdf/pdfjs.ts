import modernWorkerUrl from 'pdfjs-dist/build/pdf.worker.mjs?url';
import legacyWorkerUrl from 'pdfjs-dist/legacy/build/pdf.worker.mjs?url';
import { tUi } from '$lib/settings/i18n.svelte';
import type { PdfJs, PdfViewer } from './viewer-helpers';

/**
 * pdf.js's modern build calls these without a fallback, in the page and in its
 * worker. Engines without them (Android System WebView before about Chrome
 * 145, older WebKit) get the legacy build, which carries core-js polyfills.
 */
export function needsLegacyPdfjs(scope: typeof globalThis = globalThis) {
  const iterator = Reflect.get(scope, 'Iterator')?.prototype;
  const required: [object | undefined, string][] = [
    [scope.Promise, 'try'],
    [scope.Promise, 'withResolvers'],
    [scope.Uint8Array?.prototype, 'toHex'],
    [scope.Uint8Array?.prototype, 'toBase64'],
    [scope.Uint8Array, 'fromBase64'],
    [scope.Map?.prototype, 'getOrInsertComputed'],
    [scope.WeakMap?.prototype, 'getOrInsertComputed'],
    [scope.Set?.prototype, 'intersection'],
    [scope.ArrayBuffer?.prototype, 'transferToFixedLength'],
    [iterator, 'some'],
    [iterator, 'find'],
    [scope.Math, 'sumPrecise'],
    [scope.URL, 'parse'],
    [scope.RegExp, 'escape']
  ];
  return required.some(
    ([owner, name]) => typeof (owner && Reflect.get(owner, name)) !== 'function'
  );
}

// Decided once: the legacy core's polyfills make a later check pass, and the
// viewer must come from the same build as the core (it reads
// `globalThis.pdfjsLib` when imported).
let legacy: boolean | undefined;
let pdfjsPromise: Promise<PdfJs> | undefined;

/** pdf.js with its worker set up. Load it here, never from `pdfjs-dist` directly. */
export function loadPdfjs(): Promise<PdfJs> {
  pdfjsPromise ??= load().catch((error: unknown) => {
    pdfjsPromise = undefined;
    throw error;
  });
  return pdfjsPromise;
}

async function load(): Promise<PdfJs> {
  legacy ??= needsLegacyPdfjs();
  if (!legacy) {
    const pdfjs = await import('pdfjs-dist');
    pdfjs.GlobalWorkerOptions.workerSrc = modernWorkerUrl;
    return pdfjs;
  }
  const pdfjs = await tooOldOnFailure(
    import('pdfjs-dist/legacy/build/pdf.mjs')
  );
  pdfjs.GlobalWorkerOptions.workerSrc = legacyWorkerUrl;
  // Same API from a second declaration file; private fields make the classes
  // nominally different to TypeScript.
  return pdfjs as unknown as PdfJs;
}

/** The viewer components for the build `loadPdfjs` picked. */
export async function loadPdfViewer(): Promise<PdfViewer> {
  await loadPdfjs();
  if (!legacy) return import('pdfjs-dist/web/pdf_viewer.mjs');
  return (await tooOldOnFailure(
    import('pdfjs-dist/legacy/web/pdf_viewer.mjs')
  )) as unknown as PdfViewer;
}

async function tooOldOnFailure<T>(module: Promise<T>): Promise<T> {
  try {
    return await module;
  } catch (cause) {
    throw new Error(tUi('pdf.engineTooOld'), { cause });
  }
}
