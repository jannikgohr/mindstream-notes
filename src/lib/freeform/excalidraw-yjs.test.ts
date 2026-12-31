import { afterEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';
import type {
  AppState,
  BinaryFiles,
  ExcalidrawImperativeAPI
} from '@excalidraw/excalidraw/types';
import type { ExcalidrawElement } from '@excalidraw/excalidraw/element/types';

const {
  uploadDrawingAsset,
  fetchDrawingAsset,
  loadNote,
  saveNote,
  reportClosedUnsaved,
  ImageNotStored,
  readPicture,
  synced
} = vi.hoisted(() => ({
  uploadDrawingAsset: vi.fn(),
  fetchDrawingAsset: vi.fn(),
  loadNote: vi.fn(),
  saveNote: vi.fn(),
  reportClosedUnsaved: vi.fn(),
  ImageNotStored: class extends Error {
    constructor(cause: unknown) {
      super(String(cause), { cause });
    }
  },
  readPicture: vi.fn(),
  synced: { with: (_: { assets_pulled_ids: string[] }) => {} }
}));
vi.mock('$lib/api/assets', () => ({ uploadDrawingAsset, fetchDrawingAsset }));
vi.mock('$lib/api/notes', () => ({ loadNote, saveNote }));
vi.mock('$lib/notes/save-failures.svelte', () => ({
  reportClosedUnsaved,
  ImageNotStored
}));
vi.mock('./pasted-picture', async (original) => ({
  ...(await original<typeof import('./pasted-picture')>()),
  readPicture
}));
vi.mock('$lib/stores/tree.svelte', () => ({ markNoteSaved: vi.fn() }));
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
const { lateWritesSettled } = await import('$lib/notes/pending-saves');
const { forgetReplacedNote, rememberReplacedNote } =
  await import('$lib/notes/replaced-ids');

afterEach(() => {
  vi.useRealTimers();
  uploadDrawingAsset.mockReset();
  fetchDrawingAsset.mockReset();
  loadNote.mockReset();
  saveNote.mockReset();
  reportClosedUnsaved.mockReset();
  readPicture.mockReset();
  forgetReplacedNote('note');
  vi.restoreAllMocks();
});

describe('the Excalidraw bridge', () => {
  describe('with an image that is being stored', () => {
    const image = {
      id: 'el',
      type: 'image',
      fileId: 'file',
      version: 1,
      versionNonce: 1,
      isDeleted: false
    } as unknown as ExcalidrawElement;
    const gone = { ...image, id: 'gone', isDeleted: true };

    /** A drawing right after a paste. */
    function paste(onUpload?: (landed: Promise<void>) => void) {
      let landed!: (asset: { id: string; mime_type: string }) => void;
      let failed!: (error: Error) => void;
      uploadDrawingAsset.mockReturnValue(
        new Promise((resolve, reject) => {
          landed = resolve;
          failed = reject;
        })
      );
      const files = {
        file: {
          id: 'file',
          dataURL: bytesToDataUrl(
            new Uint8Array([137, 80, 78, 71]),
            'image/png'
          ),
          mimeType: 'image/png',
          created: 1
        }
      } as unknown as BinaryFiles;
      let changed!: (
        elements: readonly ExcalidrawElement[],
        appState: AppState,
        files: BinaryFiles
      ) => void;
      const onImageFailed = vi.fn();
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
      const bridge = bindExcalidrawToLocalYDoc({
        yDoc,
        api,
        noteId: 'note',
        onUpload,
        onImageFailed
      });
      changed([image, gone], {} as AppState, files);
      expect(uploadDrawingAsset).toHaveBeenCalledOnce();
      return {
        yDoc,
        bridge,
        onImageFailed,
        change: (elements: ExcalidrawElement[]) =>
          changed(elements, {} as AppState, files),
        land: () => landed({ id: 'asset', mime_type: 'image/png' }),
        fail: (error: Error) => failed(error)
      };
    }

    // Until the scene names the uploaded image, no journal entry and no
    // storage request covers it, so a reload in that window would drop it.
    it('writes its reference as soon as its upload lands', async () => {
      vi.useFakeTimers();
      let landed!: Promise<void>;
      const { yDoc, bridge, land } = paste((upload) => (landed = upload));
      land();
      // No timer may fire.
      await landed;
      expect(readSceneFromYDoc(yDoc).storedFiles.file).toMatchObject({
        assetId: 'asset'
      });
      // Another device can still hold what was deleted here, and send it back.
      expect(readSceneFromYDoc(yDoc).elements).toEqual([image, gone]);
      bridge.destroy();
      await lateWritesSettled('note');
      expect(saveNote).not.toHaveBeenCalled();
    });

    it('names it in the stored drawing if this one closed meanwhile', async () => {
      const { yDoc, bridge, land } = paste();
      bridge.destroy();
      loadNote.mockResolvedValue({
        id: 'note',
        revision: 7,
        yrs_state: Array.from(Y.encodeStateAsUpdate(yDoc))
      });
      yDoc.destroy();
      land();
      await lateWritesSettled('note');
      expect(saveNote).toHaveBeenCalledOnce();
      const [saved] = saveNote.mock.calls[0];
      expect(saved).toMatchObject({ id: 'note', base_revision: 7 });
      const stored = new Y.Doc();
      Y.applyUpdate(stored, saved.yrs_state);
      const scene = readSceneFromYDoc(stored);
      expect(scene.elements).toEqual([image, gone]);
      expect(scene.storedFiles.file).toMatchObject({ assetId: 'asset' });
    });

    it('names it in the copy a sync made of the note meanwhile', async () => {
      rememberReplacedNote('note', 'copy');
      const { bridge, land } = paste();
      expect(uploadDrawingAsset.mock.calls[0][0].owning_note_id).toBe('copy');
      bridge.destroy();
      loadNote.mockResolvedValue({ id: 'copy', revision: 2, yrs_state: [] });
      land();
      await lateWritesSettled('copy');
      expect(loadNote).toHaveBeenCalledWith('copy');
      expect(saveNote.mock.calls[0]?.[0]).toMatchObject({
        id: 'copy',
        base_revision: 2
      });
    });

    it('leaves the stored drawing alone if it has the image already', async () => {
      const { bridge, land } = paste();
      bridge.destroy();
      const stored = new Y.Doc();
      stored.getMap('excalidraw:files').set('file', { dataURL: 'data:,' });
      loadNote.mockResolvedValue({
        id: 'note',
        revision: 7,
        yrs_state: Array.from(Y.encodeStateAsUpdate(stored))
      });
      land();
      await lateWritesSettled('note');
      expect(loadNote).toHaveBeenCalled();
      expect(saveNote).not.toHaveBeenCalled();
    });

    it('says so when it cannot be stored after the drawing closed', async () => {
      vi.spyOn(console, 'warn').mockImplementation(() => {});
      let landed!: Promise<void>;
      const { bridge, fail } = paste((upload) => (landed = upload));
      bridge.destroy();
      const full = new Error('disk full');
      fail(full);
      // Whatever waits to close the app must not go on.
      await expect(landed).rejects.toBe(full);
      expect(reportClosedUnsaved).toHaveBeenCalledWith(
        'note',
        expect.objectContaining({ cause: full }),
        expect.any(Function)
      );
    });

    describe('that cannot be stored', () => {
      const full = new Error('disk full');

      /** The drawing after its image failed to be stored. */
      async function failedPaste() {
        vi.spyOn(console, 'warn').mockImplementation(() => {});
        let landed!: Promise<void>;
        const drawing = paste((upload) => (landed ??= upload));
        drawing.fail(full);
        await landed;
        uploadDrawingAsset.mockClear();
        uploadDrawingAsset.mockRejectedValue(full);
        return drawing;
      }

      it('asks once for a save, which fails until the image is stored', async () => {
        const { yDoc, bridge, onImageFailed } = await failedPaste();
        expect(onImageFailed).toHaveBeenCalledOnce();
        await expect(bridge.storeFailedImages()).rejects.toMatchObject({
          cause: full
        });
        expect(onImageFailed).toHaveBeenCalledOnce();

        uploadDrawingAsset.mockResolvedValue({
          id: 'asset',
          mime_type: 'image/png'
        });
        await bridge.storeFailedImages();
        expect(readSceneFromYDoc(yDoc).storedFiles.file).toMatchObject({
          assetId: 'asset'
        });
      });

      it('leaves the drawing saved once the image is deleted', async () => {
        const { bridge, change } = await failedPaste();
        const deleted = { ...image, version: 2, isDeleted: true };
        change([deleted as ExcalidrawElement, gone]);
        bridge.flush();
        await bridge.storeFailedImages();
        expect(uploadDrawingAsset).not.toHaveBeenCalled();
      });

      it('is tried again when the drawing closes, and says so', async () => {
        const { bridge } = await failedPaste();
        bridge.destroy();
        await lateWritesSettled('note');
        expect(uploadDrawingAsset).toHaveBeenCalledOnce();
        expect(reportClosedUnsaved).toHaveBeenCalledOnce();
        // Trying again from the notice names the picture too.
        const [, error, tryAgain] = reportClosedUnsaved.mock.calls[0];
        expect(error).toBeInstanceOf(ImageNotStored);
        await expect(tryAgain()).rejects.toBeInstanceOf(ImageNotStored);
      });
    });
  });

  describe('with a picture Excalidraw is still reading', () => {
    const file = new File(['x'], 'picture.png', { type: 'image/png' });

    function paste({
      pendingImageElementId = null as string | null,
      others = [] as object[]
    } = {}) {
      const placeholder = {
        id: 'el',
        updated: 5,
        type: 'image',
        fileId: null as string | null,
        x: 100,
        y: 100,
        width: 100,
        height: 100,
        version: 1,
        versionNonce: 1,
        isDeleted: false
      };
      const elements = [
        placeholder,
        ...others
      ] as unknown as ExcalidrawElement[];
      const appState = {
        pendingImageElementId,
        height: 600,
        zoom: { value: 1 }
      } as unknown as AppState;
      let changed!: (
        elements: readonly ExcalidrawElement[],
        appState: AppState,
        files: BinaryFiles
      ) => void;
      const yDoc = new Y.Doc();
      const onUpload = vi.fn<(landed: Promise<void>) => void>();
      const bridge = bindExcalidrawToLocalYDoc({
        yDoc,
        noteId: 'note',
        onUpload,
        api: {
          onChange: (listener: typeof changed) => {
            changed = listener;
            return () => {};
          },
          onPointerUp: () => () => {},
          getSceneElementsIncludingDeleted: () => elements,
          getAppState: () => appState,
          getFiles: () => ({}),
          updateScene: () => {},
          addFiles: () => {}
        } as unknown as ExcalidrawImperativeAPI
      });
      uploadDrawingAsset.mockResolvedValue({
        id: 'asset',
        mime_type: 'image/png'
      });
      readPicture.mockResolvedValue({
        dataURL: 'data:image/png;base64,AAAA',
        mimeType: 'image/png',
        width: 800,
        height: 400
      });
      return {
        placeholder,
        bridge,
        onUpload,
        change: (files: BinaryFiles, shown = elements) =>
          changed(shown, appState, files),
        holds(...stored: object[]) {
          const doc = new Y.Doc();
          for (const el of stored as ExcalidrawElement[])
            doc.getMap('excalidraw:elements').set(el.id, el);
          loadNote.mockResolvedValue({
            id: 'note',
            revision: 7,
            yrs_state: Array.from(Y.encodeStateAsUpdate(doc))
          });
        }
      };
    }

    function storedScene() {
      const stored = new Y.Doc();
      Y.applyUpdate(stored, saveNote.mock.calls[0][0].yrs_state);
      return readSceneFromYDoc(stored);
    }

    it.each([true, false])(
      'stores it when the drawing closes first, with its placeholder stored: %s',
      async (known) => {
        const { placeholder, bridge, onUpload, holds } = paste();
        holds(...(known ? [placeholder] : []));
        bridge.pictureComing(file);
        bridge.destroy();
        // What closes the app waits for this.
        await onUpload.mock.calls[0][0];
        const { elements, storedFiles } = storedScene();
        const [[fileId, ref]] = Object.entries(storedFiles);
        expect(ref).toMatchObject({ assetId: 'asset' });
        expect(elements).toEqual([
          expect.objectContaining({
            id: 'el',
            fileId,
            x: -150,
            y: 0,
            width: 600,
            height: 300,
            version: 2
          })
        ]);
      }
    );

    it('stores one that Excalidraw gets to only after the drawing closed', async () => {
      const { bridge, onUpload, holds } = paste();
      holds();
      bridge.destroy();
      bridge.pictureComing(file);
      await onUpload.mock.calls[0][0];
      expect(storedScene().elements).toHaveLength(1);
    });

    it('leaves it out if it was deleted meanwhile', async () => {
      const { placeholder, bridge, holds } = paste();
      holds({ ...placeholder, isDeleted: true });
      bridge.pictureComing(file);
      bridge.destroy();
      await lateWritesSettled('note');
      expect(loadNote).toHaveBeenCalled();
      expect(saveNote).not.toHaveBeenCalled();
    });

    it('leaves it to Excalidraw while the drawing is open', async () => {
      const { placeholder, bridge, onUpload, change, holds } = paste();
      holds(placeholder);
      bridge.pictureComing(file);
      // Nothing that closes the app waits for Excalidraw.
      expect(onUpload).not.toHaveBeenCalled();
      placeholder.fileId = 'file';
      change({
        file: { id: 'file', dataURL: 'data:image/png;base64,AAAA' }
      } as unknown as BinaryFiles);
      bridge.destroy();
      await onUpload.mock.calls[0][0];
      expect(readPicture).not.toHaveBeenCalled();
    });

    describe('has what closes the app wait', () => {
      const over = async (stored: Promise<void>) => {
        let done = false;
        void stored.then(() => (done = true));
        await new Promise((resolve) => setTimeout(resolve));
        return done;
      };

      it('until Excalidraw has read it and it is stored', async () => {
        const { placeholder, bridge, change } = paste();
        const landing = Promise.withResolvers<object>();
        uploadDrawingAsset.mockReturnValue(landing.promise);
        bridge.pictureComing(file);
        const stored = bridge.picturesStored();
        expect(await over(stored)).toBe(false);
        placeholder.fileId = 'file';
        change({
          file: { id: 'file', dataURL: 'data:image/png;base64,AAAA' }
        } as unknown as BinaryFiles);
        expect(await over(stored)).toBe(false);
        landing.resolve({ id: 'asset', mime_type: 'image/png' });
        await stored;
      });

      it('until it is stored, also when reading it took too long', async () => {
        const { placeholder, bridge, change } = paste();
        const landing = Promise.withResolvers<object>();
        uploadDrawingAsset.mockReturnValue(landing.promise);
        const enough = Promise.withResolvers<void>();
        bridge.pictureComing(file);
        // The write of this one makes the next wait for its turn.
        change({});
        const stored = bridge.picturesStored(enough.promise);
        placeholder.fileId = 'file';
        change({
          file: { id: 'file', dataURL: 'data:image/png;base64,AAAA' }
        } as unknown as BinaryFiles);
        enough.resolve();
        expect(await over(stored)).toBe(false);
        landing.resolve({ id: 'asset', mime_type: 'image/png' });
        await stored;
      });

      it('not for one that Excalidraw refused', async () => {
        const { placeholder, bridge, change } = paste();
        bridge.pictureComing(file);
        const stored = bridge.picturesStored();
        const refused = { ...placeholder, isDeleted: true, version: 2 };
        change({}, [refused] as unknown as ExcalidrawElement[]);
        await stored;
      });

      it('for the copy made here when the drawing closes meanwhile', async () => {
        const { bridge, holds } = paste();
        holds();
        bridge.pictureComing(file);
        const stored = bridge.picturesStored();
        bridge.destroy();
        await stored;
        expect(storedScene().elements).toHaveLength(1);
      });
    });

    it('forgets one that Undo removed, as a new object', () => {
      const { placeholder, bridge, change } = paste();
      bridge.pictureComing(file);
      const removed = { ...placeholder, isDeleted: true, version: 2 };
      change({}, [removed] as unknown as ExcalidrawElement[]);
      bridge.destroy();
      expect(readPicture).not.toHaveBeenCalled();
    });

    it('leaves out one that Excalidraw refused', async () => {
      const { placeholder, bridge, onUpload, holds } = paste();
      holds(placeholder);
      bridge.pictureComing(file);
      placeholder.isDeleted = true;
      bridge.destroy();
      await onUpload.mock.calls[0]?.[0];
      expect(uploadDrawingAsset).not.toHaveBeenCalled();
    });

    it('takes the newest placeholder, wherever it is in the order', async () => {
      const older = { type: 'image', fileId: null, version: 1 };
      const { placeholder, bridge, onUpload, holds } = paste({
        // Excalidraw puts a picture in a frame before that frame.
        others: [
          { ...older, id: 'refused', updated: 9, isDeleted: true },
          { ...older, id: 'of a peer', updated: 1, isDeleted: false }
        ]
      });
      holds(placeholder);
      bridge.pictureComing(file);
      bridge.destroy();
      await onUpload.mock.calls[0][0];
      expect(storedScene().elements).toEqual([
        expect.objectContaining({ id: 'el', width: 600 })
      ]);
    });

    it('does not take one that has no place yet', () => {
      const { bridge } = paste({ pendingImageElementId: 'el' });
      bridge.pictureComing(file);
      bridge.destroy();
      expect(readPicture).not.toHaveBeenCalled();
    });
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

describe('a change that waits to be written', () => {
  const shape = (id: string, version: number, more: object = {}) =>
    ({
      id,
      version,
      versionNonce: version,
      index: `a${id}`,
      isDeleted: false,
      x: 0,
      ...more
    }) as unknown as ExcalidrawElement;
  const stored = (yDoc: Y.Doc) =>
    readSceneFromYDoc(yDoc).elements.map((el) => `${el.id}@${el.version}`);

  /** A drawing with a shape, just written, so that the next change waits. */
  function open() {
    vi.useFakeTimers();
    const yDoc = new Y.Doc();
    let elements: ExcalidrawElement[] = [];
    let appState = {} as AppState;
    let changed!: (...args: unknown[]) => void;
    const api = {
      onChange: (listener: typeof changed) => {
        changed = listener;
        return () => {};
      },
      onPointerUp: () => () => {},
      getSceneElementsIncludingDeleted: () => elements,
      getAppState: () => appState,
      getFiles: () => ({}),
      updateScene: (scene: {
        elements: ExcalidrawElement[];
        appState: Partial<AppState>;
      }) => {
        elements = scene.elements;
        appState = { ...appState, ...scene.appState };
        // As Excalidraw does with an index that is out of order.
        let last = '';
        for (const el of elements) {
          const index: string = el.index! > last ? el.index! : `${last}V`;
          if (index !== el.index) {
            const versionNonce = 2 ** 30;
            Object.assign(el, { index, version: el.version + 1, versionNonce });
          }
          last = index;
        }
      },
      addFiles: () => {}
    } as unknown as ExcalidrawImperativeAPI;
    let wrote = 0;
    yDoc.on('update', (_, origin) => {
      if (origin === 'excalidraw-local') wrote += 1;
    });
    bindExcalidrawToLocalYDoc({ yDoc, api, noteId: 'note' });
    const change = (
      next: ExcalidrawElement[],
      state: Partial<AppState> = {}
    ) => {
      elements = next;
      appState = { ...appState, ...state };
      changed(elements, appState, {});
    };
    change([shape('1', 1)], { viewBackgroundColor: 'white' });
    return {
      yDoc,
      change,
      report: () => changed(elements, appState, {}),
      wrote: () => wrote,
      /** On the canvas, which has yet to report it. */
      arrive(next: ExcalidrawElement[], state: Partial<AppState> = {}) {
        elements = next;
        appState = { ...appState, ...state };
      },
      shown: () => elements,
      background: () => appState.viewBackgroundColor,
      /** What a sync brings: the drawing as last written, changed elsewhere. */
      pull(edit: (pulled: Y.Doc) => void) {
        const pulled = new Y.Doc();
        // The later of two states of a shape is the one Yjs keeps.
        pulled.clientID = 2 ** 32 - 1;
        Y.applyUpdate(pulled, Y.encodeStateAsUpdate(yDoc));
        edit(pulled);
        Y.applyUpdate(yDoc, Y.encodeStateAsUpdate(pulled), 'pulled');
      }
    };
  }
  const put = (el: ExcalidrawElement) => (pulled: Y.Doc) =>
    void pulled.getMap('excalidraw:elements').set(el.id, el);

  it('stays, next to what a sync brings meanwhile', () => {
    const drawing = open();
    const drawn = shape('2', 1);
    drawing.change([...drawing.shown(), drawn]);
    drawing.pull(put(shape('3', 1)));
    vi.runAllTimers();
    expect(stored(drawing.yDoc)).toEqual(['1@1', '2@1', '3@1']);
    expect(drawing.shown().map((el) => el.id)).toEqual(['1', '2', '3']);
    // Excalidraw goes on changing this object until the stroke is done.
    expect(drawing.shown()[1]).toBe(drawn);
  });

  it('leaves a stroke in progress on the canvas that is written already', () => {
    const drawing = open();
    const [drawn] = drawing.shown();
    drawing.pull(put(shape('3', 1)));
    expect(drawing.shown()[0]).toBe(drawn);
  });

  it.each([
    ['here', 5, 4],
    ['elsewhere', 4, 5]
  ])('gives way to the newer state of the same shape, %s', (_, here, there) => {
    const drawing = open();
    drawing.change([shape('1', here)]);
    drawing.pull(put(shape('1', there)));
    vi.runAllTimers();
    expect(stored(drawing.yDoc)).toEqual(['1@5']);
    expect(drawing.shown().map((el) => el.version)).toEqual([5]);
  });

  // On opening a drawing, Excalidraw drops deleted elements without a size.
  const drop = (id: string) => (pulled: Y.Doc) =>
    void pulled.getMap('excalidraw:elements').delete(id);

  it.each([
    ['nothing waits', []],
    ['another shape waits', [shape('2', 1)]]
  ])('does not bring back a shape removed elsewhere when %s', (_, drawn) => {
    const drawing = open();
    if (drawn.length) drawing.change([...drawing.shown(), ...drawn]);
    drawing.pull(drop('1'));
    vi.runAllTimers();
    const left = drawn.map((el) => el.id);
    expect(drawing.shown().map((el) => el.id)).toEqual(left);
    expect(stored(drawing.yDoc)).toEqual(left.map((id) => `${id}@1`));
  });

  // Excalidraw does this with a line cancelled by Escape.
  it.each([
    ['stays away', shape('3', 1), ['3@1']],
    ['comes back if it changed elsewhere', shape('1', 2), ['1@2']]
  ])('a shape removed here without a mark %s', (_, pulled, left) => {
    const drawing = open();
    drawing.change([]);
    drawing.pull(put(pulled));
    vi.runAllTimers();
    expect(drawing.shown().map((el) => `${el.id}@${el.version}`)).toEqual(left);
    expect(stored(drawing.yDoc)).toEqual(left);
  });

  it('a shape removed here is written though the canvas has yet to report it', () => {
    const drawing = open();
    drawing.arrive([]);
    drawing.pull(put(shape('3', 1)));
    expect(stored(drawing.yDoc)).toEqual(['3@1']);
  });

  // Two devices that each add a shape on top give both the same index.
  describe('when Excalidraw repairs the index of a shape', () => {
    const twins = ['0', '3'].map((id) => shape(id, 1, { index: 'a1' }));

    it.each(twins)('writes nothing for a sync alone, %#', (twin) => {
      const drawing = open();
      vi.runAllTimers();
      const before = drawing.wrote();
      drawing.pull((pulled) => {
        put(twin)(pulled);
        const order = ['1', twin.id].sort();
        pulled.getMap('excalidraw:scene').set('elementOrder', order);
      });
      drawing.report();
      drawing.pull(put(shape('4', 1)));
      drawing.report();
      vi.runAllTimers();
      expect(
        drawing
          .shown()
          .map((el) => el.version)
          .sort()
      ).toEqual([1, 1, 2]);
      expect(drawing.wrote()).toBe(before);
    });

    it('takes the next change from elsewhere to that shape', () => {
      const drawing = open();
      drawing.pull(put(twins[1]));
      drawing.pull(put(shape('3', 2, { x: 9 })));
      drawing.report();
      vi.runAllTimers();
      expect(drawing.shown()[1].x).toBe(9);
      expect(readSceneFromYDoc(drawing.yDoc).elements[1].x).toBe(9);
    });

    it('leaves a stroke in progress on the canvas', () => {
      const drawing = open();
      const [drawn] = drawing.shown();
      drawing.pull(put(twins[0]));
      drawing.pull(put(shape('4', 1)));
      expect(drawing.shown()[1]).toBe(drawn);
    });
  });

  it('keeps the drawing when a sync ends before Excalidraw has loaded', () => {
    const drawing = open();
    drawing.arrive([], { isLoading: true });
    drawing.pull(put(shape('3', 1)));
    vi.runAllTimers();
    expect(stored(drawing.yDoc)).toEqual(['1@1', '3@1']);
    expect(drawing.shown().map((el) => el.id)).toEqual(['1', '3']);
  });

  it('keeps a shape removed elsewhere that has changed here since', () => {
    const drawing = open();
    drawing.change([shape('1', 2)]);
    drawing.pull(drop('1'));
    vi.runAllTimers();
    expect(stored(drawing.yDoc)).toEqual(['1@2']);
  });

  it('keeps a live shape that the canvas has not reported yet', () => {
    const drawing = open();
    drawing.arrive([...drawing.shown(), shape('2', 1)]);
    drawing.pull(drop('1'));
    vi.runAllTimers();
    expect(drawing.shown().map((el) => el.id)).toEqual(['2']);
    expect(stored(drawing.yDoc)).toEqual(['2@1']);
  });

  it.each([
    ['an unchanged shape', 1, 2, true],
    ['an older change that waits', 2, 3, true],
    ['not a newer change that waits', 4, 3, false]
  ])('lets a deletion from elsewhere win over %s', (_, here, there, gone) => {
    const drawing = open();
    if (here > 1) drawing.change([shape('1', here)]);
    drawing.pull(put(shape('1', there, { isDeleted: true })));
    vi.runAllTimers();
    expect(drawing.shown().map((el) => el.isDeleted)).toEqual([gone]);
    expect(stored(drawing.yDoc)).toEqual([`1@${Math.max(here, there)}`]);
  });

  it.each([
    ['a new background from elsewhere', {}, 'black'],
    ['its own background', { viewBackgroundColor: 'red' }, 'red']
  ])('keeps %s', (_, state, background) => {
    const drawing = open();
    drawing.change([...drawing.shown(), shape('2', 1)], state);
    drawing.pull((pulled) =>
      pulled
        .getMap('excalidraw:scene')
        .set('appState', { viewBackgroundColor: 'black' })
    );
    vi.runAllTimers();
    expect(readSceneFromYDoc(drawing.yDoc).appState.viewBackgroundColor).toBe(
      background
    );
    expect(drawing.background()).toBe(background);
  });

  // The Rust side stores the fields in any order.
  it.each([
    ['in another order', { gridSize: 20, viewBackgroundColor: 'white' }],
    ['with some missing', { viewBackgroundColor: 'white' }]
  ])('takes a background from elsewhere next to settings %s', (_, known) => {
    const drawing = open();
    const settings = (appState: object) => (pulled: Y.Doc) =>
      void pulled.getMap('excalidraw:scene').set('appState', appState);
    drawing.pull(settings(known));
    drawing.change([...drawing.shown(), shape('2', 1)], { gridSize: 20 });
    drawing.pull(settings({ ...known, viewBackgroundColor: 'black' }));
    vi.runAllTimers();
    expect(readSceneFromYDoc(drawing.yDoc).appState).toEqual({
      viewBackgroundColor: 'black',
      gridSize: 20
    });
  });

  it('is not written to a drawing that became read-only', () => {
    const drawing = open();
    drawing.change([...drawing.shown(), shape('2', 1)]);
    drawing.change(drawing.shown() as ExcalidrawElement[], {
      viewModeEnabled: true
    });
    drawing.pull(put(shape('3', 1)));
    vi.runAllTimers();
    expect(stored(drawing.yDoc)).toEqual(['1@1', '3@1']);
  });
});

describe('a drawing whose order two devices changed apart', () => {
  type Shape = [id: string, index?: string];
  /** Writes the shapes in the order given, like the last write of a device. */
  function write(yDoc: Y.Doc, shapes: Shape[]) {
    yDoc.getMap('excalidraw:scene').set(
      'elementOrder',
      shapes.map(([id]) => id)
    );
    const elements = yDoc.getMap<object>('excalidraw:elements');
    for (const [id, index] of shapes) {
      const known = elements.get(id) as { index?: string } | undefined;
      if (!known || known.index !== index) elements.set(id, { id, index });
    }
  }
  const orderIn = (yDoc: Y.Doc) =>
    readSceneFromYDoc(yDoc).elements.map((el) => el.id);

  /** The order each of two devices reads after they synced their changes. */
  function merged(start: Shape[], here: Shape[], there: Shape[]) {
    const devices = [here, there].map((shapes, i) => {
      const yDoc = new Y.Doc();
      const origin = new Y.Doc();
      origin.clientID = 1;
      write(origin, start);
      Y.applyUpdate(yDoc, Y.encodeStateAsUpdate(origin));
      yDoc.clientID = 2 + i;
      write(yDoc, shapes);
      return yDoc;
    });
    const updates = devices.map((yDoc) => Y.encodeStateAsUpdate(yDoc));
    Y.applyUpdate(devices[0], updates[1]);
    Y.applyUpdate(devices[1], updates[0]);
    return devices.map(orderIn);
  }

  // Yjs keeps one of the two stored orders, so each side has to win once.
  it('shows the shape brought to the front there, on both devices', () => {
    const start: Shape[] = [
      ['a', 'a1'],
      ['b', 'a2'],
      ['c', 'a3']
    ];
    const front: Shape[] = [start[1], start[2], ['a', 'a4']];
    const back: Shape[] = [['c', 'a0'], start[0], start[1]];
    const both = ['c', 'b', 'a'];
    expect(merged(start, front, back)).toEqual([both, both]);
    expect(merged(start, back, front)).toEqual([both, both]);
  });

  it('orders two shapes with the same index by id, on both devices', () => {
    const start: Shape[] = [['m', 'a1']];
    const here: Shape[] = [...start, ['z', 'a2']];
    const there: Shape[] = [...start, ['b', 'a2']];
    const both = ['m', 'b', 'z'];
    expect(merged(start, here, there)).toEqual([both, both]);
    expect(merged(start, there, here)).toEqual([both, both]);
  });

  it('keeps the stored order when a shape has no index', () => {
    const yDoc = new Y.Doc();
    write(yDoc, [['b', 'a2'], ['c'], ['a', 'a1']]);
    expect(orderIn(yDoc)).toEqual(['b', 'c', 'a']);
  });
});
