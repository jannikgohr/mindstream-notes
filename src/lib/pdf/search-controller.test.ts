import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { PDFDocumentProxy, PDFPageProxy } from 'pdfjs-dist';
import { createPdfSearchController } from './search-controller';

function page(text: string) {
  return {
    getTextContent: vi.fn(async () => ({
      items: [
        { str: text, transform: [1, 0, 0, 1, 0, 10], width: 100, height: 10 }
      ]
    }))
  } as unknown as PDFPageProxy;
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe('PDF search controller', () => {
  it('debounces queries and caches page text until the document changes', async () => {
    const getPage = vi.fn(async () => page('alpha beta'));
    let doc = { numPages: 1, getPage } as unknown as PDFDocumentProxy;
    const onResults = vi.fn();
    const controller = createPdfSearchController({
      getDocument: () => doc,
      onResults,
      onBusy: vi.fn(),
      delayMs: 100
    });
    controller.search('missing');
    controller.search('alpha');
    await vi.advanceTimersByTimeAsync(100);
    expect(onResults.mock.lastCall?.[0]).toHaveLength(1);
    controller.search('beta');
    await vi.advanceTimersByTimeAsync(100);
    expect(getPage).toHaveBeenCalledTimes(1);
    doc = {
      numPages: 1,
      getPage: vi.fn(async () => page('different'))
    } as unknown as PDFDocumentProxy;
    controller.search('alpha');
    await vi.advanceTimersByTimeAsync(100);
    expect(onResults).toHaveBeenLastCalledWith([], true);
    expect(doc.getPage).toHaveBeenCalledTimes(1);
    controller.destroy();
  });

  it('discards a late page lookup after a newer query and after teardown', async () => {
    let resolve!: (value: PDFPageProxy) => void;
    const getPage = vi
      .fn()
      .mockReturnValueOnce(
        new Promise<PDFPageProxy>((r) => {
          resolve = r;
        })
      )
      .mockResolvedValue(page('new query'));
    const doc = { numPages: 1, getPage } as unknown as PDFDocumentProxy;
    const onResults = vi.fn();
    const onBusy = vi.fn();
    const controller = createPdfSearchController({
      getDocument: () => doc,
      onResults,
      onBusy,
      delayMs: 100
    });
    controller.search('old');
    await vi.advanceTimersByTimeAsync(100);
    controller.search('new');
    await vi.advanceTimersByTimeAsync(100);
    expect(onResults.mock.lastCall?.[0]).toHaveLength(1);
    controller.destroy();
    const calls = onResults.mock.calls.length;
    resolve(page('old'));
    await vi.advanceTimersByTimeAsync(0);
    expect(onResults).toHaveBeenCalledTimes(calls);
    expect(onBusy).toHaveBeenLastCalledWith(false);
  });

  it('reports hits while later pages are still being read, and only appends', async () => {
    const reads: ((value: PDFPageProxy) => void)[] = [];
    const doc = {
      numPages: 60,
      getPage: () => new Promise<PDFPageProxy>((r) => reads.push(r))
    } as unknown as PDFDocumentProxy;
    const reports: { ids: string[]; first: boolean }[] = [];
    const onBusy = vi.fn();
    const controller = createPdfSearchController({
      getDocument: () => doc,
      onResults: (matches, first) =>
        reports.push({ ids: matches.map((match) => match.id), first }),
      onBusy,
      delayMs: 100
    });
    const read = async (pages: number) => {
      for (let i = 0; i < pages; i += 1) {
        reads.at(-1)!(page('word'));
        await vi.advanceTimersByTimeAsync(0);
      }
    };
    controller.search('word');
    await vi.advanceTimersByTimeAsync(100);
    await read(1);
    expect(reports).toEqual([{ ids: ['0:0'], first: true }]);
    expect(onBusy).toHaveBeenLastCalledWith(true);

    await read(59);
    expect(reports.map(({ ids }) => ids.length)).toEqual([1, 24, 49, 60]);
    for (const [i, { ids, first }] of reports.entries()) {
      expect(first).toBe(i === 0);
      expect(reports.at(-1)!.ids.slice(0, ids.length)).toEqual(ids);
    }
    expect(onBusy).toHaveBeenLastCalledWith(false);

    // The text is known now, so a new word reports once, when it is done.
    reports.length = 0;
    controller.search('ord');
    await vi.advanceTimersByTimeAsync(100);
    expect(reports).toHaveLength(1);
    controller.destroy();
  });
});
