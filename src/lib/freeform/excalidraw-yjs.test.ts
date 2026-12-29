import { afterEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';
import type {
  AppState,
  BinaryFiles,
  ExcalidrawImperativeAPI
} from '@excalidraw/excalidraw/types';
import type { ExcalidrawElement } from '@excalidraw/excalidraw/element/types';

const { uploadDrawingAsset, fetchDrawingAsset, synced } = vi.hoisted(() => ({
  uploadDrawingAsset: vi.fn(),
  fetchDrawingAsset: vi.fn(),
  synced: { with: (_: { assets_pulled_ids: string[] }) => {} }
}));
vi.mock('$lib/api/assets', () => ({ uploadDrawingAsset, fetchDrawingAsset }));
vi.mock('$lib/api/events', () => ({
  TauriEventName: { SyncCompleted: 'sync-completed' },
  listen: (_: string, on: typeof synced.with) => {
    synced.with = on;
    return Promise.resolve(() => {});
  }
}));
vi.mock('@excalidraw/excalidraw', () => ({
  CaptureUpdateAction: { NEVER: 'NEVER' }
}));

const { bindExcalidrawToLocalYDoc, readSceneFromYDoc, replaceSceneInYDoc } =
  await import('./excalidraw-yjs');
const { bytesToDataUrl } = await import('./excalidraw-files');

afterEach(() => {
  vi.useRealTimers();
  uploadDrawingAsset.mockReset();
  fetchDrawingAsset.mockReset();
});

describe('the Excalidraw bridge', () => {
  // Until the scene names the uploaded image, no journal entry and no storage
  // request covers it, so a reload in that window would drop the image.
  it('writes an image reference as soon as its upload lands', async () => {
    vi.useFakeTimers();
    let landed!: (asset: { id: string; mime_type: string }) => void;
    uploadDrawingAsset.mockReturnValue(
      new Promise((resolve) => (landed = resolve))
    );
    const image = {
      id: 'el',
      type: 'image',
      fileId: 'file',
      version: 1,
      versionNonce: 1,
      isDeleted: false
    } as unknown as ExcalidrawElement;
    const gone = { ...image, id: 'gone', isDeleted: true };
    const files = {
      file: {
        id: 'file',
        dataURL: bytesToDataUrl(new Uint8Array([137, 80, 78, 71]), 'image/png'),
        mimeType: 'image/png',
        created: 1
      }
    } as unknown as BinaryFiles;
    let changed!: (
      elements: readonly ExcalidrawElement[],
      appState: AppState,
      files: BinaryFiles
    ) => void;
    const api = {
      onChange: (listener: typeof changed) => {
        changed = listener;
        return () => {};
      },
      onPointerUp: () => () => {},
      getSceneElements: () => [image],
      getSceneElementsIncludingDeleted: () => [image, gone],
      getAppState: () => ({}) as AppState,
      getFiles: () => files,
      updateScene: () => {},
      addFiles: () => {}
    } as unknown as ExcalidrawImperativeAPI;
    const yDoc = new Y.Doc();
    const bridge = bindExcalidrawToLocalYDoc({ yDoc, api, noteId: 'note' });

    changed([image, gone], {} as AppState, files);
    expect(uploadDrawingAsset).toHaveBeenCalledOnce();
    landed({ id: 'asset', mime_type: 'image/png' });
    // The upload's continuation runs in microtasks; no timer may fire.
    for (let i = 0; i < 5; i++) await Promise.resolve();
    expect(readSceneFromYDoc(yDoc).storedFiles.file).toMatchObject({
      assetId: 'asset'
    });
    // Another device can still hold what was deleted here, and send it back.
    expect(readSceneFromYDoc(yDoc).elements).toEqual([image, gone]);
    bridge.destroy();
  });

  describe('with an image whose bytes are not here yet', () => {
    const image = {
      id: 'el',
      type: 'image',
      fileId: 'file',
      version: 1,
      versionNonce: 1,
      isDeleted: false
    } as unknown as ExcalidrawElement;
    const line = { ...image, id: 'line', type: 'line' } as ExcalidrawElement;
    const scene = {
      elements: [image],
      appState: {},
      storedFiles: {
        file: { assetId: 'asset', mimeType: 'image/png', created: 1 }
      }
    };

    /** The drawing open in an editor, which adds what it is given. */
    async function open() {
      fetchDrawingAsset.mockRejectedValue(new Error('not here'));
      const yDoc = new Y.Doc();
      replaceSceneInYDoc(yDoc, scene);
      const files: BinaryFiles = {};
      let changed!: (...args: unknown[]) => void;
      const api = {
        onChange: (listener: typeof changed) => {
          changed = listener;
          return () => {};
        },
        onPointerUp: () => () => {},
        getFiles: () => files,
        updateScene: () => {},
        addFiles: (added: BinaryFiles[string][]) => {
          for (const file of added) files[file.id] = file;
        }
      } as unknown as ExcalidrawImperativeAPI;
      const bridge = bindExcalidrawToLocalYDoc({ yDoc, api, noteId: 'note' });
      await settled();
      return {
        yDoc,
        files,
        draw: (elements: ExcalidrawElement[]) => {
          changed(elements, {}, files);
          bridge.destroy();
          return readSceneFromYDoc(yDoc);
        }
      };
    }
    const settled = async () => {
      for (let i = 0; i < 10; i++) await Promise.resolve();
    };

    it.each([
      ['a line is drawn', [image, line]],
      // Undo can bring its element back.
      ['the image is deleted', [{ ...image, version: 2, isDeleted: true }]],
      ['the canvas is cleared', []]
    ])('keeps its reference when %s', async (_, elements) => {
      const drawing = await open();
      const { storedFiles } = drawing.draw(elements as ExcalidrawElement[]);
      expect(storedFiles).toEqual(scene.storedFiles);
    });

    it('keeps its reference after an old version is restored', async () => {
      const drawing = await open();
      replaceSceneInYDoc(drawing.yDoc, scene);
      const { storedFiles } = drawing.draw([image, line]);
      expect(storedFiles).toEqual(scene.storedFiles);
    });

    it('shows it once a sync has brought them', async () => {
      const drawing = await open();
      fetchDrawingAsset.mockResolvedValue({
        id: 'asset',
        mime_type: 'image/png',
        bytes: new Uint8Array([1])
      });
      synced.with({ assets_pulled_ids: [] });
      await settled();
      expect(drawing.files).toEqual({});
      synced.with({ assets_pulled_ids: ['asset'] });
      await settled();
      expect(drawing.files).toHaveProperty('file');
    });
  });
});
