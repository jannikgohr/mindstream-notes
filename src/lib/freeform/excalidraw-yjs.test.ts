import { afterEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';
import type {
  AppState,
  BinaryFiles,
  ExcalidrawImperativeAPI
} from '@excalidraw/excalidraw/types';
import type { ExcalidrawElement } from '@excalidraw/excalidraw/element/types';

const uploadDrawingAsset = vi.fn();
vi.mock('$lib/api/assets', () => ({
  uploadDrawingAsset: (...args: unknown[]) => uploadDrawingAsset(...args),
  fetchDrawingAsset: vi.fn()
}));
vi.mock('@excalidraw/excalidraw', () => ({
  CaptureUpdateAction: { NEVER: 'NEVER' }
}));

const { bindExcalidrawToLocalYDoc, readSceneFromYDoc } =
  await import('./excalidraw-yjs');
const { bytesToDataUrl } = await import('./excalidraw-files');

afterEach(() => {
  vi.useRealTimers();
  uploadDrawingAsset.mockReset();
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
      getAppState: () => ({}) as AppState,
      getFiles: () => files,
      updateScene: () => {},
      addFiles: () => {}
    } as unknown as ExcalidrawImperativeAPI;
    const yDoc = new Y.Doc();
    const bridge = bindExcalidrawToLocalYDoc({ yDoc, api, noteId: 'note' });

    changed([image], {} as AppState, files);
    expect(uploadDrawingAsset).toHaveBeenCalledOnce();
    landed({ id: 'asset', mime_type: 'image/png' });
    // The upload's continuation runs in microtasks; no timer may fire.
    for (let i = 0; i < 5; i++) await Promise.resolve();
    expect(readSceneFromYDoc(yDoc).storedFiles.file).toMatchObject({
      assetId: 'asset'
    });
    bridge.destroy();
  });
});
