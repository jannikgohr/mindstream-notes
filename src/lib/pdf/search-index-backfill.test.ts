import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  onTestFinished,
  vi
} from 'vitest';

const pdfNotesMissingTextMock = vi.fn();
const loadNoteMock = vi.fn();
const fetchDrawingAssetMock = vi.fn();
const setPdfTextMock = vi.fn();
const extractPdfTextMock = vi.fn();
const listenMock = vi.fn();
const indexInkNoteMock = vi.hoisted(() => vi.fn());
vi.mock('$lib/ink/pdf-backgrounds', () => ({ indexInkNote: indexInkNoteMock }));

vi.mock('$lib/api', () => ({
  pdfNotesMissingText: (...a: unknown[]) => pdfNotesMissingTextMock(...a),
  loadNote: (...a: unknown[]) => loadNoteMock(...a),
  fetchAssetBytes: async (_noteId: string, id: string, mime: string) => {
    const asset = await fetchDrawingAssetMock(id);
    if (asset.mime_type !== mime) throw new Error('Unexpected file type');
    return new Uint8Array(asset.bytes);
  },
  setPdfText: (...a: unknown[]) => setPdfTextMock(...a)
}));

vi.mock('$lib/api/events', () => ({
  listen: (...a: unknown[]) => listenMock(...a),
  TauriEventName: {
    SyncCompleted: 'sync-completed',
    IndexStale: 'index-stale'
  }
}));

vi.mock('./extract-text', () => ({
  extractPdfText: (...a: unknown[]) => extractPdfTextMock(...a)
}));

const pdfNote = (id: string, assetId: string) => ({
  id,
  body: JSON.stringify({ pdfAssetId: assetId }),
  note_kind: 'pdf'
});

async function importBackfill() {
  return import('./search-index-backfill');
}

beforeEach(() => {
  indexInkNoteMock.mockReset().mockResolvedValue(undefined);
  vi.resetModules();
  pdfNotesMissingTextMock.mockReset().mockResolvedValue([]);
  loadNoteMock.mockReset();
  fetchDrawingAssetMock.mockReset();
  setPdfTextMock.mockReset().mockResolvedValue(undefined);
  extractPdfTextMock.mockReset().mockResolvedValue('hello pdf');
  listenMock.mockReset().mockResolvedValue(() => {});
  // Run idle callbacks synchronously-ish so the sweep completes fast.
  vi.stubGlobal('requestIdleCallback', (cb: () => void) => {
    setTimeout(cb, 0);
    return 0;
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('startPdfSearchIndexing', () => {
  it('indexes ink notes through their saved backgrounds instead of opening a PDF body', async () => {
    const { startPdfSearchIndexing } = await importBackfill();
    pdfNotesMissingTextMock.mockResolvedValueOnce(['ink']);
    loadNoteMock.mockResolvedValue({ id: 'ink', note_kind: 'ink', body: '' });
    startPdfSearchIndexing();
    await vi.waitFor(() =>
      expect(indexInkNoteMock).toHaveBeenCalledWith('ink')
    );
    expect(fetchDrawingAssetMock).not.toHaveBeenCalled();
    expect(extractPdfTextMock).not.toHaveBeenCalled();
    expect(setPdfTextMock).not.toHaveBeenCalled();
  });
  it('extracts and persists text for each un-indexed PDF', async () => {
    const { startPdfSearchIndexing } = await importBackfill();
    pdfNotesMissingTextMock.mockResolvedValueOnce(['n1', 'n2']);
    loadNoteMock.mockImplementation(async (id: string) =>
      pdfNote(id, `asset_${id}`)
    );
    fetchDrawingAssetMock.mockResolvedValue({
      mime_type: 'application/pdf',
      bytes: [1, 2, 3]
    });

    startPdfSearchIndexing();

    await vi.waitFor(() => {
      expect(setPdfTextMock).toHaveBeenCalledWith('n1', 'hello pdf');
      expect(setPdfTextMock).toHaveBeenCalledWith('n2', 'hello pdf');
    });
    // Arms the sync-completed listener so pulled PDFs get re-swept.
    expect(listenMock).toHaveBeenCalledWith(
      'sync-completed',
      expect.any(Function)
    );
  });

  it('skips assets that are not PDFs and survives per-note errors', async () => {
    const { startPdfSearchIndexing } = await importBackfill();
    pdfNotesMissingTextMock.mockResolvedValueOnce(['bad', 'good']);
    loadNoteMock.mockImplementation(async (id: string) =>
      pdfNote(id, `asset_${id}`)
    );
    fetchDrawingAssetMock.mockImplementation(async (assetId: string) =>
      assetId === 'asset_bad'
        ? { mime_type: 'image/png', bytes: [0] }
        : { mime_type: 'application/pdf', bytes: [1] }
    );

    startPdfSearchIndexing();

    await vi.waitFor(() => {
      expect(setPdfTextMock).toHaveBeenCalledWith('good', 'hello pdf');
    });
    expect(setPdfTextMock).not.toHaveBeenCalledWith('bad', expect.anything());
  });

  it('sweeps, at the start and after a sync, only while the window is seen', async () => {
    let visibility: DocumentVisibilityState = 'hidden';
    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      get: () => visibility
    });
    onTestFinished(() => {
      delete (document as { visibilityState?: unknown }).visibilityState;
    });
    const { startPdfSearchIndexing } = await importBackfill();
    startPdfSearchIndexing();
    expect(pdfNotesMissingTextMock).not.toHaveBeenCalled();

    visibility = 'visible';
    document.dispatchEvent(new Event('visibilitychange'));
    await vi.waitFor(() =>
      expect(pdfNotesMissingTextMock).toHaveBeenCalledTimes(1)
    );
    const onSync = listenMock.mock.calls[0][1] as () => void;

    visibility = 'hidden';
    document.dispatchEvent(new Event('visibilitychange'));
    onSync();
    onSync();
    await Promise.resolve();
    expect(pdfNotesMissingTextMock).toHaveBeenCalledTimes(1);

    visibility = 'visible';
    document.dispatchEvent(new Event('visibilitychange'));
    await vi.waitFor(() =>
      expect(pdfNotesMissingTextMock).toHaveBeenCalledTimes(2)
    );
  });

  it('logs listener registration failures and retries on the next start', async () => {
    const { startPdfSearchIndexing } = await importBackfill();
    const error = new Error('event bus unavailable');
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    listenMock.mockRejectedValueOnce(error);

    startPdfSearchIndexing();

    await vi.waitFor(() => {
      expect(warn).toHaveBeenCalledWith(
        '[pdf-index] sync listener registration failed',
        error
      );
    });

    startPdfSearchIndexing();

    // Sync and index-stale listeners, armed again on the second start.
    expect(listenMock.mock.calls.map(([event]) => event)).toEqual([
      'sync-completed',
      'index-stale',
      'sync-completed',
      'index-stale'
    ]);
  });
  it('coalesces a sweep requested while one is already running', async () => {
    // A sync landing mid-sweep must not start a second overlapping pass; it
    // queues one follow-up instead.
    const { startPdfSearchIndexing } = await importBackfill();
    let syncHandler: (() => void) | undefined;
    listenMock.mockImplementation(async (_event: string, cb: () => void) => {
      syncHandler = cb;
      return () => {};
    });
    let released: (() => void) | undefined;
    pdfNotesMissingTextMock.mockImplementationOnce(
      () => new Promise<string[]>((resolve) => (released = () => resolve([])))
    );

    startPdfSearchIndexing();
    await vi.waitFor(() => expect(syncHandler).toBeDefined());

    syncHandler!();
    syncHandler!();
    expect(pdfNotesMissingTextMock).toHaveBeenCalledTimes(1);

    released!();
    // The queued request runs exactly once after the in-flight pass ends.
    await vi.waitFor(() =>
      expect(pdfNotesMissingTextMock).toHaveBeenCalledTimes(2)
    );
  });

  it('gives up the pass when the missing-list query fails', async () => {
    const { startPdfSearchIndexing } = await importBackfill();
    const debug = vi
      .spyOn(console, 'debug')
      .mockImplementation(() => undefined);
    pdfNotesMissingTextMock.mockRejectedValue(new Error('db locked'));

    startPdfSearchIndexing();

    await vi.waitFor(() => {
      expect(debug).toHaveBeenCalledWith(
        '[pdf-index] missing-list query failed',
        expect.any(Error)
      );
    });
    expect(extractPdfTextMock).not.toHaveBeenCalled();
  });

  it('falls back to a timer when the browser has no idle callback', async () => {
    vi.stubGlobal('requestIdleCallback', undefined);
    const { startPdfSearchIndexing } = await importBackfill();
    pdfNotesMissingTextMock.mockResolvedValueOnce(['a']);
    loadNoteMock.mockImplementation(async (id: string) =>
      pdfNote(id, `asset_${id}`)
    );
    fetchDrawingAssetMock.mockResolvedValue({
      mime_type: 'application/pdf',
      bytes: [1]
    });

    startPdfSearchIndexing();

    await vi.waitFor(() =>
      expect(setPdfTextMock).toHaveBeenCalledWith('a', 'hello pdf')
    );
  });
});
