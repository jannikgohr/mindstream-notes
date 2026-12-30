/**
 * Restoring an old version of a drawing that another device has open. The
 * devices compare the version of each element, not Yjs updates.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';
import type { ExcalidrawImperativeAPI } from '@excalidraw/excalidraw/types';
import type { ExcalidrawElement } from '@excalidraw/excalidraw/element/types';
import {
  ADMIN,
  FakeRoomServer,
  READ_WRITE,
  settle,
  trackCrypto
} from '$lib/sync/fake-room-server';
import { ROOM_CLASS_UPDATE } from '$lib/sync/room-socket';

vi.mock('$lib/api/assets', () => ({
  uploadDrawingAsset: vi.fn(),
  fetchDrawingAsset: () => Promise.reject(new Error('not here'))
}));
vi.mock('$lib/api/events', () => ({
  TauriEventName: { SyncCompleted: 'sync-completed' },
  listen: () => Promise.resolve(() => {})
}));
vi.mock('@excalidraw/excalidraw', () => ({
  CaptureUpdateAction: { NEVER: 'NEVER' }
}));

const {
  bindExcalidrawToLocalYDoc,
  readSceneFromYDoc,
  replaceSceneInYDoc,
  writeShownElements
} = await import('./excalidraw-yjs');
const { ExcalidrawRoomClient } = await import('./excalidraw-room-client');

type Element = Partial<Omit<ExcalidrawElement, 'index'>> & { index?: string };
const element = (id: string, version: number, more: Element = {}) =>
  ({
    id,
    version,
    versionNonce: version,
    isDeleted: false,
    x: 0,
    ...more
  }) as ExcalidrawElement;

const picture = {
  file: { assetId: 'asset', mimeType: 'image/png', created: 1 }
};

let server: FakeRoomServer;
let cleanup: Array<() => void>;

beforeEach(() => {
  server = new FakeRoomServer();
  cleanup = [];
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
  vi.stubGlobal('WebSocket', server.WebSocket);
  trackCrypto();
  vi.spyOn(console, 'info').mockImplementation(() => {});
  vi.spyOn(console, 'warn').mockImplementation(() => {});
});

afterEach(() => {
  for (const undo of cleanup.reverse()) undo();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** Until the throttled writes and scenes of both devices are through. */
async function quiet() {
  for (let i = 0; i < 6; i++) {
    await settle();
    await vi.advanceTimersByTimeAsync(200);
  }
}

/** As Excalidraw does: a missing or misplaced index makes a new version. */
function indexed(elements: readonly ExcalidrawElement[]) {
  let last = '';
  for (const el of elements as Array<{ index?: string } & ExcalidrawElement>) {
    if (!el.index || el.index <= last) {
      Object.assign(el, {
        index: `${last || 'a'}V`,
        version: el.version + 1,
        versionNonce: Math.floor(Math.random() * 2 ** 31)
      });
    }
    last = el.index!;
  }
  return elements;
}

/** A device with the drawing open. Its canvas reports changes a moment later. */
function device(name: string, state: Uint8Array) {
  const yDoc = new Y.Doc();
  Y.applyUpdate(yDoc, state);
  let elements = indexed(readSceneFromYDoc(yDoc).elements);
  let appState = readSceneFromYDoc(yDoc).appState;
  const listeners = new Set<(...args: unknown[]) => void>();
  const changed = () => {
    for (const listener of listeners) listener(elements, appState, {});
  };
  const api = {
    onChange: (listener: () => void) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    onPointerUp: () => () => {},
    getAppState: () => appState,
    getFiles: () => ({}),
    addFiles: () => {},
    getSceneElements: () => elements.filter((el) => !el.isDeleted),
    getSceneElementsIncludingDeleted: () => elements,
    updateScene: (scene: {
      elements: readonly ExcalidrawElement[];
      appState?: typeof appState;
    }) => {
      elements = indexed(scene.elements);
      setTimeout(() => {
        appState = { ...appState, ...scene.appState };
        changed();
      });
    }
  } as unknown as ExcalidrawImperativeAPI;
  const bridge = bindExcalidrawToLocalYDoc({ yDoc, api, noteId: 'note' });
  cleanup.push(() => bridge.destroy());
  const holds = (list: readonly ExcalidrawElement[]) =>
    Object.fromEntries(
      list.map((el) => [el.id, el.isDeleted ? 'deleted' : el.x])
    );
  return {
    yDoc,
    connect() {
      const client = new ExcalidrawRoomClient({
        api,
        url: 'ws://server/api/v1/room/',
        keyBytes: new Uint8Array(32).fill(11),
        getTicket: async () =>
          server.ticket(name, name === 'ann' ? ADMIN : READ_WRITE)
      });
      cleanup.push(() => client.destroy());
    },
    draw(...changes: ExcalidrawElement[]) {
      const ids = new Set(changes.map((el) => el.id));
      elements = [...elements.filter((el) => !ids.has(el.id)), ...changes];
      changed();
    },
    /** Without a deleted element, as Excalidraw does with a cancelled line. */
    remove(id: string) {
      elements = elements.filter((el) => el.id !== id);
      changed();
    },
    paint(viewBackgroundColor: string) {
      appState = { ...appState, viewBackgroundColor };
      changed();
    },
    restore(version: Uint8Array) {
      const old = new Y.Doc();
      Y.applyUpdate(old, version);
      replaceSceneInYDoc(yDoc, readSceneFromYDoc(old), elements);
    },
    version() {
      writeShownElements(yDoc, api);
      return Y.encodeStateAsUpdate(yDoc);
    },
    elements: () => elements,
    live: () => elements.filter((el) => !el.isDeleted),
    shows: () => holds(elements),
    order: () => elements.map((el) => el.id),
    stores: () => holds(readSceneFromYDoc(yDoc).elements)
  };
}

const OLD = [
  element('kept', 1, { index: 'a0' }),
  element('box', 3, { index: 'a1' }),
  element('image', 2, { index: 'a2' })
];
const old = { kept: 0, box: 0, image: 0 };

/** Two devices that share a drawing, and the version from before `changes`. */
async function changedTogether(changes: ExcalidrawElement[], live = true) {
  const seed = new Y.Doc();
  replaceSceneInYDoc(seed, {
    elements: OLD,
    appState: {},
    storedFiles: picture
  });
  const start = Y.encodeStateAsUpdate(seed);
  const ann = device('ann', start);
  const bob = device('bob', start);
  bob.connect();
  if (live) ann.connect();
  await quiet();
  const version = ann.version();
  bob.draw(...changes);
  ann.draw(...(live ? [] : changes));
  await quiet();
  return { ann, bob, version };
}

/** With these, scenes merged in the order they arrive in keep swapping. */
function fixNonces() {
  let nonce = 0;
  vi.spyOn(Math, 'random').mockImplementation(
    () => (nonce = (nonce + 0.61) % 1)
  );
}

function scenesSent(): number {
  return server.received.filter(({ frame }) => frame[0] === ROOM_CLASS_UPDATE)
    .length;
}

describe('restoring a drawing that another device has open', () => {
  it.each<[string, ExcalidrawElement[], object]>([
    ['cleared', OLD.map((el) => ({ ...el, version: 9, isDeleted: true })), {}],
    ['moved', [element('box', 9, { index: 'a1', x: 50 })], {}],
    [
      'given another element',
      [element('new', 5, { index: 'a3' })],
      { new: 'deleted' }
    ]
  ])('holds on both after it was %s', async (_, changes, more) => {
    const { ann, bob, version } = await changedTogether(changes);
    const before = scenesSent();
    ann.restore(version);
    await quiet();
    for (const one of [ann, bob]) {
      expect(one.stores()).toEqual({ ...old, ...more });
      expect(one.shows()).toEqual({ ...old, ...more });
    }
    // The restored scene, and nothing back and forth after it.
    expect(scenesSent() - before).toBe(1);
  });

  it('holds when undone and restored again', async () => {
    const { ann, bob, version } = await changedTogether([
      element('box', 9, { index: 'a1', isDeleted: true })
    ]);
    const cleared = ann.version();
    for (const [body, box] of [
      [version, 0],
      [cleared, 'deleted'],
      [version, 0]
    ] as const) {
      ann.restore(body);
      await quiet();
      expect(ann.stores()).toEqual({ ...old, box });
      expect(bob.stores()).toEqual({ ...old, box });
    }
  });

  it('holds when a device with the later scene comes back', async () => {
    const { ann, bob, version } = await changedTogether(
      [element('box', 9, { index: 'a1', isDeleted: true })],
      false
    );
    ann.restore(version);
    await quiet();
    ann.connect();
    await quiet();
    expect(ann.stores()).toEqual(old);
    expect(bob.stores()).toEqual(old);
  });

  it('keeps the order when a device with a later one comes back', async () => {
    const { ann, bob, version } = await changedTogether(
      [element('box', 9, { index: 'a3' })],
      false
    );
    expect(ann.order()).toEqual(['kept', 'image', 'box']);
    ann.restore(version);
    await quiet();
    ann.connect();
    await quiet();
    expect(ann.order()).toEqual(['kept', 'box', 'image']);
    expect(bob.order()).toEqual(['kept', 'box', 'image']);
  });

  it.each(['a3', undefined])(
    'goes quiet after both devices drew at the same time (index %s)',
    async (index) => {
      fixNonces();
      const { ann, bob } = await changedTogether([]);
      ann.draw(element('ann', 5, { index }));
      bob.draw(element('bob', 5, { index }));
      await quiet();
      expect(ann.order().slice(0, 3)).toEqual(['kept', 'box', 'image']);
      expect(ann.order()).toHaveLength(5);
      expect(bob.order()).toEqual(ann.order());
      const before = scenesSent();
      await quiet();
      expect(scenesSent() - before).toBe(0);
    }
  );

  it('needs few scenes when three devices draw at the same time', async () => {
    fixNonces();
    const { ann, bob } = await changedTogether([]);
    const cat = device('cat', Y.encodeStateAsUpdate(ann.yDoc));
    cat.connect();
    await quiet();
    const before = scenesSent();
    ann.draw(element('ann', 5, { index: 'a3' }));
    bob.draw(element('bob', 5, { index: 'a3' }));
    cat.draw(element('cat', 5, { index: 'a3' }));
    await quiet();
    const sent = scenesSent() - before;
    expect(sent).toBeLessThan(20);
    expect(ann.order()).toHaveLength(6);
    expect(bob.order()).toEqual(ann.order());
    expect(cat.order()).toEqual(ann.order());
    await quiet();
    expect(scenesSent() - before).toBe(sent);
  });

  it('holds against a change that waits to be written', async () => {
    const { ann, version } = await changedTogether([]);
    ann.draw(element('box', 8, { index: 'a1', x: 10 }));
    ann.draw(element('box', 9, { index: 'a1', x: 20 }));
    ann.restore(version);
    await quiet();
    expect(ann.stores()).toEqual(old);
    expect(ann.shows()).toEqual(old);
  });

  it('can be undone to a change that waited to be written', async () => {
    const { ann, version } = await changedTogether([]);
    ann.draw(element('box', 8, { index: 'a1', x: 10 }));
    ann.draw(
      element('box', 9, { index: 'a1', x: 20 }),
      element('image', 9, { index: 'a2', isDeleted: true })
    );
    const before = ann.version();
    ann.restore(version);
    await quiet();
    ann.restore(before);
    await quiet();
    expect(ann.stores()).toEqual({ ...old, box: 20, image: 'deleted' });
  });

  // The history takes a version of what a restore made of the drawing before
  // React has rendered it.
  it('brings the background back', async () => {
    const { ann } = await changedTogether([]);
    ann.paint('#ffffff');
    await quiet();
    const version = ann.version();
    ann.paint('#ffc9c9');
    await quiet();
    ann.restore(version);
    ann.version();
    await quiet();
    expect(readSceneFromYDoc(ann.yDoc).appState.viewBackgroundColor).toBe(
      '#ffffff'
    );
  });

  it('leaves alone what is as it was, and keeps every picture', async () => {
    const { ann, version } = await changedTogether([
      element('box', 9, { index: 'a1', x: 50 })
    ]);
    const files = ann.yDoc.getMap('excalidraw:files');
    files.set('later', { ...picture.file, assetId: 'later' });
    const kept = () =>
      readSceneFromYDoc(ann.yDoc).elements.find((el) => el.id === 'kept');
    const before = kept();
    ann.restore(version);
    await quiet();
    expect(kept()).toEqual(before);
    expect([...files.keys()].sort()).toEqual(['file', 'later']);
  });

  // On opening, Excalidraw binds a free text to whatever still lists it.
  it.each([false, true])(
    'lets go of a text in a later rectangle (deleted: %s)',
    async (isDeleted) => {
      const { ann, version } = await changedTogether([
        element('later', 5, {
          index: 'a3',
          isDeleted,
          boundElements: [{ id: 'box', type: 'text' }]
        })
      ]);
      ann.restore(version);
      await quiet();
      const later = readSceneFromYDoc(ann.yDoc).elements.find(
        (el) => el.id === 'later'
      );
      expect(later).toMatchObject({ isDeleted: true, boundElements: null });
    }
  );

  it('leaves alone an element whose fields are stored in another order', async () => {
    const { ann, version } = await changedTogether([]);
    const stored = ann.yDoc.getMap<ExcalidrawElement>('excalidraw:elements');
    const reordered = Object.fromEntries(
      Object.entries(stored.get('box')!).reverse()
    ) as unknown as ExcalidrawElement;
    stored.set('box', reordered);
    await quiet();
    ann.restore(version);
    await quiet();
    expect(stored.get('box')!.version).toBe(reordered.version);
  });

  it('puts deleted elements where Excalidraw expects their index', async () => {
    const { ann, version } = await changedTogether([
      element('between', 5, { index: 'a1V' })
    ]);
    ann.restore(version);
    await quiet();
    expect(readSceneFromYDoc(ann.yDoc).elements.map((el) => el.index)).toEqual([
      'a0',
      'a1',
      'a1V',
      'a2'
    ]);
  });
});

describe('devices that edit a drawing and only sync', () => {
  /** Two or three of them, with everything that is random taken from `seed`. */
  async function edit(seed: number, moves: boolean) {
    let last = seed;
    const random = () => (last = (last * 48271) % 2147483647) / 2147483647;
    const below = (count: number) => Math.floor(random() * count);
    vi.spyOn(Math, 'random').mockImplementation(random);
    const start = new Y.Doc();
    start.clientID = 1;
    replaceSceneInYDoc(start, { elements: OLD, appState: {}, storedFiles: {} });
    const server = new Y.Doc();
    Y.applyUpdate(server, Y.encodeStateAsUpdate(start));
    const devices = Array.from({ length: 2 + (seed % 2) }, (_, i) => {
      const one = device(`device ${i}`, Y.encodeStateAsUpdate(start));
      one.yDoc.clientID = 2 + below(2 ** 30);
      return one;
    });
    type Device = (typeof devices)[number];
    const sync = ({ yDoc }: Device) => {
      Y.applyUpdate(server, Y.encodeStateAsUpdate(yDoc));
      Y.applyUpdate(yDoc, Y.encodeStateAsUpdate(server), 'pulled');
    };
    const drawn = new Set<string>();
    const removed = new Set<string>();
    await quiet();

    for (let step = 0; step < 25; step++) {
      const by = below(devices.length);
      const one = devices[by];
      const some = one.live()[below(one.live().length)];
      const next = (more: Element) =>
        one.draw(
          element(some.id, some.version + 1, {
            index: some.index!,
            versionNonce: below(2 ** 31),
            ...more
          })
        );
      const what = random();
      if (what < 0.35) {
        const above = one.elements().at(-1)?.index ?? 'a0';
        // Two devices that use the same index have Excalidraw make a newer
        // version of a shape, which can bring it back as a move does.
        const index = above + (moves ? 'V' : 'BCD'[by]);
        const id = `drawn ${step}`;
        drawn.add(id);
        one.draw(element(id, 1, { index, versionNonce: below(2 ** 31) }));
      } else if (what < 0.5) {
        if (some && moves) next({ x: step });
      } else if (what < 0.68) {
        if (some) {
          removed.add(some.id);
          if (what < 0.6) next({ isDeleted: true });
          else one.remove(some.id);
        }
      } else if (what < 0.9) {
        sync(one);
      }
      await vi.advanceTimersByTimeAsync([0, 5, 60, 250][below(4)]);
    }

    await quiet();
    for (let round = 0; round < 4; round++) {
      devices.forEach(sync);
      await quiet();
    }
    const settled = devices.map(({ yDoc }) => Y.encodeStateVector(yDoc));
    devices.forEach(sync);
    await quiet();
    expect(devices.map(({ yDoc }) => Y.encodeStateVector(yDoc))).toEqual(
      settled
    );
    return { devices, drawn, removed };
  }

  const seeds = Array.from({ length: 20 }, (_, i) => i + 1);

  it.each(seeds)('end up alike with every shape, seed %i', async (seed) => {
    const { devices, drawn, removed } = await edit(seed, true);
    const shown = devices[0].shows();
    for (const one of devices) {
      expect(one.shows()).toEqual(shown);
      expect(one.stores()).toEqual(shown);
    }
    const kept = [...drawn].filter((id) => !removed.has(id));
    expect(Object.keys(shown)).toEqual(expect.arrayContaining(kept));
    expect(kept.filter((id) => shown[id] === 'deleted')).toEqual([]);
  });

  it.each(seeds)('leave removed shapes away, seed %i', async (seed) => {
    const { devices, removed } = await edit(seed, false);
    for (const one of devices) {
      expect(one.live().filter(({ id }) => removed.has(id))).toEqual([]);
    }
  });
});
