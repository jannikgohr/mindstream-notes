/**
 * Yjs scene adapter for Excalidraw-backed freeform notes — local
 * persistence only.
 *
 * Live collaboration for freeform notes exchanges whole scenes (see
 * excalidraw-room-client.ts), not Yjs updates. This module's job is narrower
 * now: keep the local Y.Doc in step with what Excalidraw is drawing so
 * the FreeformNoteEditor can serialise it as `yrs_state` into etebase
 * (and load it back unchanged on a different device).
 *
 * The observer therefore only acts on two things: a fresher yrs_state
 * that sync pulled, and a version restored from the history. No peer
 * pushes Y.Doc ops over a socket.
 *
 * Performance note: Excalidraw calls `onChange` frequently while
 * drawing. Don't write a full scene snapshot on each callback. That
 * makes Yjs retain a stream of large replaced arrays and quickly turns
 * a simple stroke into a huge persisted payload. We store elements/
 * files by id, store order separately, and throttle local writes.
 *
 * Image bytes are deliberately NOT in here. The files map holds a
 * `PersistedFileRef` pointing at the `assets` table (see
 * excalidraw-files.ts) — putting megabytes of base64 in the Y.Doc would
 * mean every sync ships the whole image again. Documents written before
 * that change stored files inline, so the read path still tolerates the
 * old shape and migrates it on sight.
 */

import './asset-path';
import { listen, TauriEventName } from '$lib/api/events';
import { loadNote, saveNote } from '$lib/api/notes';
import { trackLateWrite } from '$lib/notes/pending-saves';
import { currentNoteId } from '$lib/notes/replaced-ids';
import { markNoteSaved } from '$lib/stores/tree.svelte';
import * as Y from 'yjs';
import type {
  AppState,
  BinaryFileData,
  BinaryFiles,
  ExcalidrawImperativeAPI
} from '@excalidraw/excalidraw/types';
import {
  ExcalidrawFileStore,
  isPersistedFileRef,
  type PersistedFileRef
} from './excalidraw-files';
import { withoutGeneratedHtml } from './embed-policy';
import { pictureBounds, readPicture } from './pasted-picture';
import { inIndexOrder, reconcileElements } from './excalidraw-room-client';
import type {
  ExcalidrawElement,
  ExcalidrawImageElement
} from '@excalidraw/excalidraw/element/types';
import { CaptureUpdateAction } from '@excalidraw/excalidraw';

const YJS_META_KEY = 'excalidraw:scene';
const YJS_ELEMENTS_KEY = 'excalidraw:elements';
const YJS_FILES_KEY = 'excalidraw:files';
const LOCAL_ORIGIN = 'excalidraw-local';
const MIGRATION_ORIGIN = 'excalidraw-migration';
const HISTORY_RESTORE_ORIGIN = 'excalidraw-history-restore';
const WRITE_THROTTLE_MS = 180;

// Scene-level Excalidraw settings that all collaborators should see.
// Viewport state (scrollX, scrollY, zoom) is intentionally NOT here:
// it's per-device, and broadcasting it makes every pan/zoom on one
// device snap the other devices' canvases — instantly unusable. The
// official Excalidraw collab and the y-excalidraw binding both make
// the same call (viewport stays local, syncs only when one user
// explicitly follows another).
type PersistedAppState = Pick<
  AppState,
  'viewBackgroundColor' | 'gridModeEnabled' | 'gridSize' | 'gridStep' | 'name'
>;

export interface ExcalidrawSceneSnapshot {
  elements: readonly ExcalidrawElement[];
  appState: Partial<PersistedAppState>;
  /** Asset references, not bytes. Resolve via `ExcalidrawFileStore`. */
  storedFiles: Record<string, StoredFile>;
}

export interface BindOptions {
  yDoc: Y.Doc;
  api: ExcalidrawImperativeAPI;
  /** Owning note for any image the user drops in — image bytes are stored
   *  as assets against it rather than inside the scene. */
  noteId: string;
  /** Gets the storing of every image as it starts. When it is over the
   *  document has the reference, or the stored drawing if this one closed. */
  onUpload?: (landed: Promise<void>) => void;
  /** Called when an image could not be stored, which leaves the drawing
   *  unsaved. */
  onImageFailed?: () => void;
}

export interface BindHandle {
  /** Writes the change that waits for the throttle, if there is one. */
  flush(): void;
  /** Tries the images again that could not be stored. Throws if one of them
   *  still cannot be. */
  storeFailedImages(): Promise<void>;
  /** Takes the file of a picture that Excalidraw starts to insert. It reads
   *  the file for a while, and the drawing can close before it is done. */
  pictureComing(file: File): void;
  /** Resolves once the pictures Excalidraw is reading are stored, or can no
   *  longer be. Excalidraw can hang: once `enough` resolves, only those it
   *  has read are waited for. */
  picturesStored(enough?: Promise<void>): Promise<void>;
  destroy(): void;
}

/** A picture Excalidraw is reading. It fills in `element`, a placeholder. */
interface ComingPicture {
  file: File;
  element: ExcalidrawImageElement;
  view: { height: number; zoom: number };
  /** Settles with `settle`, once Excalidraw or this module has the file. */
  read: Promise<void>;
  settle: (stored?: Promise<void>) => void;
}

function metaMap(yDoc: Y.Doc): Y.Map<unknown> {
  return yDoc.getMap(YJS_META_KEY);
}

function elementsMap(yDoc: Y.Doc): Y.Map<ExcalidrawElement> {
  return yDoc.getMap(YJS_ELEMENTS_KEY);
}

type StoredFile = PersistedFileRef | BinaryFileData;

function filesMap(yDoc: Y.Doc): Y.Map<StoredFile> {
  return yDoc.getMap(YJS_FILES_KEY);
}

function cloneJson<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function sanitizeAppState(
  appState: Partial<PersistedAppState>
): Partial<PersistedAppState> {
  return {
    viewBackgroundColor: appState.viewBackgroundColor,
    gridModeEnabled: appState.gridModeEnabled,
    gridSize: appState.gridSize,
    gridStep: appState.gridStep,
    name: appState.name
  };
}

type ElementState = Pick<
  ExcalidrawElement,
  'version' | 'versionNonce' | 'isDeleted'
>;

function elementChanged(
  prev: ElementState | undefined,
  next: ElementState
): boolean {
  return (
    !prev ||
    prev.version !== next.version ||
    prev.versionNonce !== next.versionNonce ||
    Boolean(prev.isDeleted) !== Boolean(next.isDeleted)
  );
}

function shallowJsonEqual(a: unknown, b: unknown): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

function migrateLegacySnapshot(yDoc: Y.Doc): void {
  const meta = metaMap(yDoc);
  const legacyElements = meta.get('elements') as
    | readonly ExcalidrawElement[]
    | undefined;
  const legacyFiles = meta.get('files') as BinaryFiles | undefined;

  // Legacy and current scenes keep appState under the same key, so it never
  // marks a scene as legacy. Treating it as one rewrote every scene on read.
  if (!legacyElements && !legacyFiles) return;

  const eMap = elementsMap(yDoc);
  const fMap = filesMap(yDoc);
  yDoc.transact(() => {
    if (legacyElements) {
      for (const element of legacyElements) {
        eMap.set(element.id, cloneJson(element));
      }
      meta.set(
        'elementOrder',
        legacyElements.map((element) => element.id)
      );
    }
    if (legacyFiles) {
      for (const [id, file] of Object.entries(legacyFiles)) {
        fMap.set(id, cloneJson(file));
      }
    }
    meta.set('version', 2);
    meta.delete('elements');
    meta.delete('files');
  }, MIGRATION_ORIGIN);
}

export function readSceneFromYDoc(yDoc: Y.Doc): ExcalidrawSceneSnapshot {
  migrateLegacySnapshot(yDoc);

  const meta = metaMap(yDoc);
  const eMap = elementsMap(yDoc);
  const fMap = filesMap(yDoc);
  const order = (meta.get('elementOrder') as string[] | undefined) ?? [];
  const seen = new Set<string>();
  const elements: ExcalidrawElement[] = [];

  for (const id of order) {
    const element = eMap.get(id);
    if (!element) continue;
    seen.add(id);
    elements.push(cloneJson(element));
  }
  for (const [id, element] of eMap.entries()) {
    if (seen.has(id)) continue;
    elements.push(cloneJson(element));
  }

  const storedFiles: Record<string, StoredFile> = {};
  for (const [id, file] of fMap.entries()) {
    storedFiles[id] = cloneJson(file);
  }

  return {
    // Two devices that restack apart leave one of their two orders here, but
    // the index of every element they moved.
    elements: inIndexOrder(elements),
    appState: cloneJson(
      (meta.get('appState') as Partial<PersistedAppState> | undefined) ?? {}
    ),
    storedFiles
  };
}

function writeSceneToYDoc(
  yDoc: Y.Doc,
  elements: readonly ExcalidrawElement[],
  appState: Partial<PersistedAppState>,
  fileRefs: Record<string, StoredFile>,
  origin = LOCAL_ORIGIN
): void {
  const meta = metaMap(yDoc);
  const eMap = elementsMap(yDoc);
  const fMap = filesMap(yDoc);
  const nextIds = new Set(elements.map((element) => element.id));
  const nextOrder = elements.map((element) => element.id);
  const nextAppState = sanitizeAppState(appState);

  // Compute exactly what's about to change BEFORE opening the transact.
  // Y.Map.set generates a CRDT op even when the value is structurally
  // identical, so unconditional writes (e.g. `meta.set('version', 2)`)
  // produce a sync frame on every flush — including ones triggered by
  // pan/zoom that don't touch any persisted field. Skip the transact
  // entirely when there's nothing to write.
  const versionNeedsWrite = meta.get('version') !== 2;
  const orderNeedsWrite = !shallowJsonEqual(
    meta.get('elementOrder'),
    nextOrder
  );
  const appStateNeedsWrite = !shallowJsonEqual(
    meta.get('appState'),
    nextAppState
  );

  const elementsToWrite: ExcalidrawElement[] = [];
  for (const element of elements) {
    if (elementChanged(eMap.get(element.id), element)) {
      elementsToWrite.push(element);
    }
  }
  const elementsToDelete: string[] = [];
  for (const id of Array.from(eMap.keys())) {
    if (!nextIds.has(id)) elementsToDelete.push(id);
  }

  const filesToWrite: Array<[string, StoredFile]> = [];
  for (const [id, ref] of Object.entries(fileRefs)) {
    const current = fMap.get(id);
    // Rewrite when absent, when the version moved, or when the stored value
    // is still a legacy inline file — that last case is the migration.
    if (
      !current ||
      !isPersistedFileRef(current) ||
      !isPersistedFileRef(ref) ||
      current.assetId !== ref.assetId ||
      current.version !== ref.version
    ) {
      filesToWrite.push([id, ref]);
    }
  }
  // No reference is ever deleted here. Excalidraw does not know an image whose
  // bytes have yet to arrive, and an undo can bring back any element.

  if (
    !versionNeedsWrite &&
    !orderNeedsWrite &&
    !appStateNeedsWrite &&
    elementsToWrite.length === 0 &&
    elementsToDelete.length === 0 &&
    filesToWrite.length === 0
  ) {
    return;
  }

  yDoc.transact(() => {
    if (versionNeedsWrite) meta.set('version', 2);
    if (orderNeedsWrite) meta.set('elementOrder', cloneJson(nextOrder));
    if (appStateNeedsWrite) meta.set('appState', cloneJson(nextAppState));

    for (const element of elementsToWrite) {
      eMap.set(element.id, cloneJson(element));
    }
    for (const id of elementsToDelete) {
      eMap.delete(id);
    }

    for (const [id, ref] of filesToWrite) {
      fMap.set(id, cloneJson(ref));
    }
  }, origin);
}

/**
 * Writes the elements on the canvas now, without waiting for the throttle.
 * Not the background or the grid: right after a restore Excalidraw still
 * reports the old ones.
 */
export function writeShownElements(
  yDoc: Y.Doc,
  api: ExcalidrawImperativeAPI
): void {
  // The canvas is empty until Excalidraw has taken in the drawing.
  if (api.getAppState().isLoading) return;
  writeSceneToYDoc(
    yDoc,
    api.getSceneElementsIncludingDeleted(),
    readSceneFromYDoc(yDoc).appState,
    {}
  );
}

// Another device's copy, or one the Rust side merged, can list the same
// fields in another order.
function sortedFields(_key: string, value: unknown): unknown {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return value;
  return Object.fromEntries(
    Object.entries(value).sort(([a], [b]) => (a < b ? -1 : 1))
  );
}

/** Whether two states of an element differ in nothing but their version. */
function sameContent(a: ExcalidrawElement, b: ExcalidrawElement): boolean {
  if (a.isDeleted && b.isDeleted) return true;
  const content = (element: ExcalidrawElement) =>
    JSON.stringify(
      { ...element, version: 0, versionNonce: 0, updated: 0 },
      sortedFields
    );
  return content(a) === content(b);
}

function newerThan(
  element: ExcalidrawElement,
  known: ExcalidrawElement = element
): ExcalidrawElement {
  return {
    ...element,
    version: Math.max(element.version, known.version) + 1,
    versionNonce: Math.floor(Math.random() * 2 ** 31),
    updated: Date.now()
  };
}

/**
 * Puts an old version in place of the scene. Other devices with the drawing
 * open keep the higher version of each element and send it back, so whatever
 * this changes has to go above all versions known here. `shown` is what the
 * canvas holds, deleted elements too: it can be ahead of the document.
 */
export function replaceSceneInYDoc(
  yDoc: Y.Doc,
  snapshot: ExcalidrawSceneSnapshot,
  shown: readonly ExcalidrawElement[] = []
): void {
  migrateLegacySnapshot(yDoc);
  const newest = new Map(elementsMap(yDoc).entries());
  for (const element of shown) {
    const stored = newest.get(element.id);
    if (!stored || element.version > stored.version)
      newest.set(element.id, element);
  }

  const elements = snapshot.elements.map((element) => {
    const known = newest.get(element.id);
    newest.delete(element.id);
    return known && sameContent(element, known)
      ? known
      : newerThan(element, known);
  });
  // The rest stays as deleted elements, or the other devices bring it back.
  // Without its bound elements: on opening, Excalidraw would bind a text that
  // stands alone in the old version to its later, deleted container.
  for (const element of newest.values()) {
    const { index } = element;
    // Excalidraw raises the version of an element whose index is out of order.
    const next = elements.findIndex(
      (other) => index && other.index && other.index > index
    );
    elements.splice(
      next < 0 ? elements.length : next,
      0,
      element.isDeleted && !element.boundElements?.length
        ? element
        : { ...newerThan(element), isDeleted: true, boundElements: null }
    );
  }

  const files = filesMap(yDoc);
  writeSceneToYDoc(
    yDoc,
    elements,
    snapshot.appState,
    Object.fromEntries(
      Object.entries(snapshot.storedFiles).filter(([id]) => !files.has(id))
    ),
    HISTORY_RESTORE_ORIGIN
  );
}

/** Names an image in the stored drawing. Its editor is gone. `shownBy` is the
 *  element to show it, if the editor had yet to fill that in. */
async function addStoredFile(
  noteId: string,
  fileId: string,
  ref: PersistedFileRef,
  shownBy?: ExcalidrawImageElement
): Promise<void> {
  const id = currentNoteId(noteId);
  const note = await loadNote(id);
  const yDoc = new Y.Doc();
  try {
    if (note.yrs_state.length > 0)
      Y.applyUpdate(yDoc, new Uint8Array(note.yrs_state));
    // An image that an old version stored inline is still there.
    if (filesMap(yDoc).has(fileId)) return;
    filesMap(yDoc).set(fileId, cloneJson(ref));
    if (shownBy) {
      const stored = elementsMap(yDoc).get(shownBy.id);
      if (stored?.isDeleted) return;
      // One that the drawing never held comes last, whatever index it had.
      const index = stored?.index ?? null;
      const element = newerThan({ ...shownBy, index }, stored);
      elementsMap(yDoc).set(shownBy.id, cloneJson(element));
    }
    await saveNote({
      id,
      yrs_state: Y.encodeStateAsUpdate(yDoc),
      base_revision: note.revision
    });
  } finally {
    yDoc.destroy();
  }
  markNoteSaved(id);
}

export function bindExcalidrawToLocalYDoc({
  yDoc,
  api,
  noteId,
  onUpload,
  onImageFailed
}: BindOptions): BindHandle {
  let applyingRemote = false;
  let destroyed = false;
  const comingPictures = new Set<ComingPicture>();
  /** By fileId the elements that this window's canvas never got to fill in. */
  const lateElements = new Map<string, ExcalidrawImageElement>();
  // An upload finishing is a reason to write again: the scene didn't change,
  // but we can now record where the bytes went. That write skips the
  // throttle: until it lands, nothing a reload could recover holds it.
  const fileStore = new ExcalidrawFileStore({
    noteId,
    onUpload,
    onFailed: onImageFailed,
    isShown: (fileId) =>
      [...elementsMap(yDoc).values()].some(
        (el) => el.type === 'image' && el.fileId === fileId && !el.isDeleted
      ),
    storeLate: (fileId, ref) =>
      addStoredFile(noteId, fileId, ref, lateElements.get(fileId)),
    onRefsChanged: () => {
      if (destroyed) return;
      pending = {
        elements: api.getSceneElementsIncludingDeleted(),
        appState: api.getAppState(),
        files: api.getFiles()
      };
      flush();
    }
  });
  let flushTimer: ReturnType<typeof setTimeout> | null = null;
  let lastFlush = 0;
  let pending: {
    elements: readonly ExcalidrawElement[];
    appState: AppState;
    files: BinaryFiles;
  } | null = null;

  // Last scene state we wrote-or-applied, used to short-circuit onChange
  // before it schedules a flush. Same pattern as y-excalidraw: keep the
  // "should I write?" decision orthogonal to what's in the Y.Doc, so a
  // spurious onChange after `api.updateScene` (which Excalidraw can fire
  // asynchronously, defeating the `applyingRemote` guard) doesn't trip
  // a meaningless write. Initialised from the current Y.Doc snapshot so
  // the very first onChange after mount doesn't re-write what we just
  // loaded as initialData.
  // Excalidraw makes a new version of an element whose index it repairs while
  // it shows a scene. `stored` is the one that the document still holds.
  const lastKnownEls = new Map<
    string,
    ElementState & { stored?: ElementState }
  >();
  // `BinaryFileData.version` is optional in Excalidraw's types; treat it
  // as `number | undefined` so missing-version files round-trip cleanly
  // through the unchanged-check.
  const lastKnownFiles = new Map<string, number | undefined>();
  let lastKnownApp: Partial<PersistedAppState> = {};

  function stateOf(el: ExcalidrawElement): ElementState {
    return {
      version: el.version,
      versionNonce: el.versionNonce,
      isDeleted: Boolean(el.isDeleted)
    };
  }

  function captureEls(els: readonly ExcalidrawElement[]): void {
    lastKnownEls.clear();
    for (const el of els) lastKnownEls.set(el.id, stateOf(el));
  }

  function captureFiles(files: BinaryFiles): void {
    lastKnownFiles.clear();
    for (const [id, file] of Object.entries(files)) {
      lastKnownFiles.set(id, file.version);
    }
  }

  function elUnchanged(el: ExcalidrawElement): boolean {
    return !elementChanged(lastKnownEls.get(el.id), el);
  }

  function elsUnchanged(els: readonly ExcalidrawElement[]): boolean {
    return els.length === lastKnownEls.size && els.every(elUnchanged);
  }

  function filesUnchanged(files: BinaryFiles): boolean {
    const entries = Object.entries(files);
    if (entries.length !== lastKnownFiles.size) return false;
    for (const [id, f] of entries) {
      if (lastKnownFiles.get(id) !== f.version) return false;
    }
    return true;
  }

  // Resolve stored references into real bytes and hand them to Excalidraw.
  // Async, so images pop in a beat after the scene — same as any other
  // asset-backed image in the app.
  function loadFiles(storedFiles: Record<string, StoredFile>): void {
    const refs: Record<string, PersistedFileRef> = {};
    for (const [fileId, value] of Object.entries(storedFiles)) {
      if (isPersistedFileRef(value)) refs[fileId] = value;
    }
    fileStore.adopt(refs);
    void fileStore.resolve(storedFiles).then((files) => {
      if (destroyed) return;
      const values = Object.values(files);
      if (values.length === 0) return;
      applyingRemote = true;
      try {
        api.addFiles(values);
      } finally {
        applyingRemote = false;
      }
    });
  }

  {
    const seed = readSceneFromYDoc(yDoc);
    captureEls(seed.elements);
    lastKnownApp = sanitizeAppState(seed.appState);
    loadFiles(seed.storedFiles);
  }

  // A drawing can be open before its images are here.
  const unlistenSync = listen(
    TauriEventName.SyncCompleted,
    ({ assets_pulled_ids }) => {
      if (destroyed || assets_pulled_ids.length === 0) return;
      const shown = api.getFiles();
      loadFiles(
        Object.fromEntries(
          Object.entries(readSceneFromYDoc(yDoc).storedFiles).filter(
            ([id]) => !(id in shown)
          )
        )
      );
    }
  );

  function clearFlushTimer(): void {
    if (!flushTimer) return;
    clearTimeout(flushTimer);
    flushTimer = null;
  }

  function flush(): void {
    clearFlushTimer();
    if (destroyed || !pending) return;
    const { elements, appState, files } = pending;
    pending = null;
    lastFlush = Date.now();
    // Upload anything new first; refsFor skips files still in flight, and
    // onRefsChanged flushes again the moment they land.
    fileStore.ensureUploaded(files);
    writeSceneToYDoc(
      yDoc,
      elements,
      appState,
      fileStore.refsFor(Object.keys(files))
    );
    captureEls(elements);
    // Only treat files as captured once they're all persisted, so a
    // half-uploaded scene still triggers a follow-up flush.
    if (fileStore.hasAllRefs(files)) captureFiles(files);
    lastKnownApp = sanitizeAppState(appState);
    for (const picture of comingPictures) {
      // Undo and deleting put a new object in the place of an element.
      const shown = elements.find(({ id }) => id === picture.element.id);
      if (shown?.type !== 'image') continue;
      if (shown.isDeleted || (shown.fileId && fileStore.has(shown.fileId))) {
        comingPictures.delete(picture);
        picture.settle();
      }
    }
  }

  function pictureComing(file: File): void {
    const { pendingImageElementId, height, zoom } = api.getAppState();
    const known = new Set([...comingPictures].map((it) => it.element.id));
    // The one just added. In a frame it is not the last one in the order.
    let element: ExcalidrawImageElement | undefined;
    for (const el of api.getSceneElementsIncludingDeleted()) {
      if (el.type !== 'image' || el.fileId || el.isDeleted) continue;
      if (known.has(el.id) || el.updated < (element?.updated ?? 0)) continue;
      element = el;
    }
    // The image tool has the file read before the picture has a place.
    if (!element || element.id === pendingImageElementId) return;
    let settle!: ComingPicture['settle'];
    const read = new Promise<void>((resolve) => (settle = resolve));
    const view = { height, zoom: zoom.value };
    const picture = { file, element, view, read, settle };
    if (destroyed) storeAfterClose(picture);
    else comingPictures.add(picture);
  }

  function storeAfterClose(picture: ComingPicture): void {
    const { file, element, view } = picture;
    const stored = readPicture(file).then(
      ({ dataURL, mimeType, ...size }) => {
        if (element.isDeleted) return;
        const fileId = crypto.randomUUID() as BinaryFileData['id'];
        lateElements.set(fileId, {
          ...element,
          ...pictureBounds(element, size, view),
          fileId
        });
        return fileStore.start(fileId, {
          id: fileId,
          dataURL,
          mimeType: mimeType as BinaryFileData['mimeType'],
          created: Date.now()
        });
      },
      (error: unknown) =>
        console.warn('[freeform] cannot read a pasted picture:', error)
    );
    picture.settle(stored);
    trackLateWrite(noteId, stored);
    onUpload?.(stored);
  }

  function scheduleFlush(): void {
    const elapsed = Date.now() - lastFlush;
    if (elapsed >= WRITE_THROTTLE_MS) {
      flush();
      return;
    }
    if (!flushTimer) {
      flushTimer = setTimeout(flush, WRITE_THROTTLE_MS - elapsed);
    }
  }

  const unlistenEditor = api.onChange((elements, appState, files) => {
    if (destroyed || applyingRemote || appState.viewModeEnabled) return;
    const sanitized = sanitizeAppState(appState);
    if (
      elsUnchanged(elements) &&
      filesUnchanged(files) &&
      shallowJsonEqual(lastKnownApp, sanitized)
    ) {
      return;
    }
    pending = { elements, appState, files };
    scheduleFlush();
  });

  const unlistenPointerUp = api.onPointerUp(() => {
    flush();
  });

  // The canvas can be ahead of the document, by a change that waits or by a
  // live one that Excalidraw has yet to report, so the newer state of each
  // element stays. Its own objects have to stay too: Excalidraw goes on
  // changing the one of a stroke in progress.
  const takeIn = (restored: boolean) => {
    const waiting = restored ? null : pending;
    pending = null;
    clearFlushTimer();
    const stored = readSceneFromYDoc(yDoc);
    loadFiles(stored.storedFiles);
    let { elements, appState } = stored;
    let wrote = false;
    const unwritten = new Set<string>();
    if (!restored) {
      const current = api.getAppState();
      const shown = api.getSceneElementsIncludingDeleted();
      const inDocument = new Map(elements.map((el) => [el.id, el]));
      const onCanvas = new Set(shown.map((el) => el.id));
      const repairedFrom = (el: ExcalidrawElement) =>
        elUnchanged(el) ? lastKnownEls.get(el.id)?.stored : undefined;
      // Both sides held an element in its last known state, so the one that
      // lacks it now has removed it without leaving a deleted element.
      const kept = elements.filter(
        (el) =>
          onCanvas.has(el.id) ||
          current.isLoading ||
          elementChanged(
            lastKnownEls.get(el.id)?.stored ?? lastKnownEls.get(el.id),
            el
          )
      );
      const removedHere = kept.length < elements.length;
      elements = reconcileElements(
        shown.filter((el) => {
          const other = inDocument.get(el.id);
          if (!other) return !elUnchanged(el);
          const repaired = repairedFrom(el);
          return !repaired || !elementChanged(repaired, other);
        }),
        kept
      );
      if (waiting) {
        const own = sanitizeAppState(waiting.appState);
        const known: Record<string, unknown> = lastKnownApp;
        const changed = Object.entries(own).filter(
          ([key, value]) => known[key] !== undefined && known[key] !== value
        );
        appState = { ...own, ...appState, ...Object.fromEntries(changed) };
      }
      for (const el of elements) {
        if (elementChanged(inDocument.get(el.id), el) && !repairedFrom(el))
          unwritten.add(el.id);
      }
      if (
        (waiting || removedHere || unwritten.size > 0) &&
        !current.viewModeEnabled
      ) {
        pending = {
          elements,
          appState: { ...current, ...appState } as AppState,
          files: api.getFiles()
        };
        flush();
        wrote = true;
        unwritten.clear();
      }
    }
    if (!wrote) {
      captureEls(stored.elements);
      lastKnownApp = sanitizeAppState(stored.appState);
    }
    applyingRemote = true;
    try {
      api.updateScene({
        elements: withoutGeneratedHtml(elements),
        appState: appState as Pick<AppState, keyof PersistedAppState>,
        captureUpdate: CaptureUpdateAction.NEVER
      });
    } finally {
      applyingRemote = false;
    }
    for (const el of api.getSceneElementsIncludingDeleted()) {
      const known = lastKnownEls.get(el.id);
      if (known && !unwritten.has(el.id) && elementChanged(known, el))
        lastKnownEls.set(el.id, { ...stateOf(el), stored: known });
    }
  };

  // Fires when something other than our own write touches the Y.Doc: a
  // newer copy that sync pulled, or a restored version. Live collab does
  // not flow through here.
  const observer = (events: Y.YEvent<Y.AbstractType<unknown>>[]) => {
    if (
      events.every(
        (event) =>
          event.transaction.origin === LOCAL_ORIGIN ||
          event.transaction.origin === MIGRATION_ORIGIN
      )
    ) {
      return;
    }
    // A restore has taken the canvas into account. Keeping what waits here
    // from before it would undo it.
    takeIn(
      events.some(
        (event) => event.transaction.origin === HISTORY_RESTORE_ORIGIN
      )
    );
  };

  metaMap(yDoc).observeDeep(observer);
  elementsMap(yDoc).observeDeep(observer);
  filesMap(yDoc).observeDeep(observer);

  return {
    flush,
    storeFailedImages: () => fileStore.storeFailed(),
    pictureComing,
    async picturesStored(enough) {
      const read = Promise.all([...comingPictures].map(({ read }) => read));
      await (enough ? Promise.race([read, enough]) : read);
      // One that was read may still wait for its turn to be written.
      flush();
      await fileStore.uploadsOver();
    },
    destroy() {
      if (destroyed) return;
      flush();
      destroyed = true;
      clearFlushTimer();
      unlistenPointerUp();
      unlistenEditor();
      void unlistenSync.then((off) => off());
      fileStore.destroy();
      comingPictures.forEach(storeAfterClose);
      metaMap(yDoc).unobserveDeep(observer);
      elementsMap(yDoc).unobserveDeep(observer);
      filesMap(yDoc).unobserveDeep(observer);
    }
  };
}
