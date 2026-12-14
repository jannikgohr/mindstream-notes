import { readFileSync } from 'node:fs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';
import initFolio from 'folio-codemirror/wasm';
import {
  createFolioSession,
  type FolioSession
} from '$lib/editor/folio/session';
import { Awareness, applyAwarenessUpdate } from 'y-protocols/awareness';
import {
  CollabProvider,
  decodeSyncReply,
  encodeSyncReply
} from './collab-provider';
import {
  ADMIN,
  FakeRoomServer,
  READ_ONLY,
  READ_WRITE,
  settle,
  trackCrypto
} from './fake-room-server';
import { ROOM_CLASS_PRESENCE, ROOM_CLASS_UPDATE } from './room-socket';

const KEY = new Uint8Array(32).fill(3);

let server: FakeRoomServer;
let cleanup: Array<() => void>;

beforeEach(() => {
  server = new FakeRoomServer();
  cleanup = [];
  vi.stubGlobal('WebSocket', server.WebSocket);
  trackCrypto();
  // Presence goes out on the next animation frame. Run it at once.
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
    queueMicrotask(() => callback(0));
    return 1;
  });
  vi.stubGlobal('cancelAnimationFrame', () => {});
  vi.spyOn(console, 'info').mockImplementation(() => {});
});

afterEach(() => {
  for (const undo of cleanup.reverse()) undo();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** A device with the note open, and optionally some text already in it. */
function device(username: string, accessLevel: number, initial = '') {
  const doc = new Y.Doc();
  if (initial) doc.getText('body').insert(0, initial);
  const awareness = new Awareness(doc);
  cleanup.push(() => {
    awareness.destroy();
    doc.destroy();
  });
  const text = () => doc.getText('body').toString();
  let provider: CollabProvider | null = null;
  return {
    doc,
    awareness,
    text,
    open() {
      provider = new CollabProvider({
        doc,
        awareness,
        url: 'ws://server/api/v1/room/',
        keyBytes: KEY,
        getTicket: async () => server.ticket(username, accessLevel)
      });
      cleanup.push(() => provider?.destroy());
      return provider;
    },
    close() {
      provider?.destroy();
      provider = null;
    }
  };
}

/** How many frames of a class the server was sent. */
function sent(cls: number): number {
  return server.received.filter(({ frame }) => frame[0] === cls).length;
}

describe('live Yjs co-editing', () => {
  it('brings a joining device up to date and carries edits both ways', async () => {
    const ann = device('ann', ADMIN, 'hello');
    const bob = device('bob', READ_WRITE);
    ann.open();
    await settle();
    bob.open();
    await settle();
    expect(bob.text()).toBe('hello');

    bob.doc.getText('body').insert(5, ' world');
    await settle();
    expect(ann.text()).toBe('hello world');

    ann.doc.getText('body').insert(0, '> ');
    await settle();
    expect(bob.text()).toBe('> hello world');
  });

  it('delivers what a device wrote while it was away', async () => {
    const ann = device('ann', ADMIN);
    const bob = device('bob', READ_WRITE);
    // Both edit before either is connected, as after working offline.
    ann.doc.getText('body').insert(0, 'from ann. ');
    bob.doc.getText('body').insert(0, 'from bob. ');
    ann.open();
    await settle();
    bob.open();
    await settle();

    // The joiner asked; the answer told it what the other side lacks.
    expect(ann.text()).toBe(bob.text());
    expect(ann.text()).toContain('from ann.');
    expect(ann.text()).toContain('from bob.');
    // The whole exchange was addressed, not broadcast to the room.
    expect(sent(ROOM_CLASS_UPDATE)).toBe(0);
  });

  it('lets a member who may only read watch, and keeps its edits to itself', async () => {
    const ann = device('ann', ADMIN, 'the text');
    const reader = device('reader', READ_ONLY);
    ann.open();
    reader.open();
    await settle();
    expect(reader.text()).toBe('the text');

    ann.doc.getText('body').insert(8, ', edited');
    await settle();
    expect(reader.text()).toBe('the text, edited');

    // The reader's own change goes nowhere. It is not even sent.
    reader.doc.getText('body').insert(0, 'vandalism ');
    await settle();
    expect(ann.text()).toBe('the text, edited');
    expect(
      server.received.some(
        ({ sender, frame }) => sender === 2 && frame[0] === ROOM_CLASS_UPDATE
      )
    ).toBe(false);
  });

  it('catches a reader up when a writer arrives after it', async () => {
    const reader = device('reader', READ_ONLY);
    const ann = device('ann', ADMIN, 'written elsewhere');
    reader.open();
    await settle();
    // The reader cannot answer the writer's request for state, so the
    // writer never learns what the reader lacks. The reader asks.
    ann.open();
    await settle();
    expect(reader.text()).toBe('written elsewhere');
  });

  it('starts sending once a member is given write access', async () => {
    const ann = device('ann', ADMIN);
    const bob = device('bob', READ_ONLY);
    ann.open();
    bob.open();
    await settle();

    server.setAccess('bob', READ_WRITE);
    await settle();
    bob.doc.getText('body').insert(0, 'now allowed');
    await settle();
    expect(ann.text()).toBe('now allowed');
  });

  it('shows cursors, and removes one when its device drops off', async () => {
    const ann = device('ann', ADMIN);
    const bob = device('bob', READ_ONLY);
    ann.open();
    bob.open();
    await settle();

    // A member who may only read still shows where it is looking.
    bob.awareness.setLocalStateField('user', { name: 'bob' });
    await settle();
    expect(ann.awareness.getStates().get(bob.doc.clientID)).toEqual({
      user: { name: 'bob' }
    });

    // No goodbye: the connection just ends. The server says who left.
    server.drop('bob', 1006);
    await settle();
    expect(ann.awareness.getStates().has(bob.doc.clientID)).toBe(false);
  });

  it('takes the cursor away while the window is hidden', async () => {
    let visibility: DocumentVisibilityState = 'visible';
    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      get: () => visibility
    });
    cleanup.push(
      () => delete (document as { visibilityState?: unknown }).visibilityState
    );
    const setVisibility = (next: DocumentVisibilityState) => {
      visibility = next;
      document.dispatchEvent(new Event('visibilitychange'));
    };
    const ann = device('ann', ADMIN);
    const bob = device('bob', READ_WRITE);
    ann.open();
    bob.open();
    bob.awareness.setLocalStateField('user', { name: 'bob' });
    await settle();
    expect(ann.awareness.getStates().has(bob.doc.clientID)).toBe(true);

    setVisibility('hidden');
    await settle();
    expect(ann.awareness.getStates().has(bob.doc.clientID)).toBe(false);
    const presenceSent = sent(ROOM_CLASS_PRESENCE);
    bob.awareness.setLocalStateField('user', { name: 'bob, away' });
    await settle();
    expect(sent(ROOM_CLASS_PRESENCE)).toBe(presenceSent);

    setVisibility('visible');
    await settle();
    expect(ann.awareness.getStates().get(bob.doc.clientID)).toEqual({
      user: { name: 'bob, away' }
    });
  });

  it('does not let presence change the document', async () => {
    const ann = device('ann', ADMIN, 'intact');
    const reader = device('reader', READ_ONLY);
    ann.open();
    const provider = reader.open();
    await settle();

    // A reader dressing a document change up as presence. The peers treat
    // presence as presence, whatever is inside.
    const forged = new Y.Doc();
    forged.getText('body').insert(0, 'forged ');
    const socket = (
      provider as unknown as {
        socket: { send(cls: number, payload: Uint8Array): Promise<void> };
      }
    ).socket;
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    await socket.send(ROOM_CLASS_PRESENCE, Y.encodeStateAsUpdate(forged));
    await settle();
    expect(ann.text()).toBe('intact');
    // It was not presence either. The frame is dropped and the room
    // carries on.
    expect(warn).toHaveBeenCalled();
    ann.doc.getText('body').insert(6, ' still');
    await settle();
    expect(reader.text()).toBe('intact still');
    forged.destroy();
  });
});

/** A device with a Folio note open, from the note's stored state. */
async function folioDevice(
  username: string,
  accessLevel: number,
  state: Uint8Array
) {
  const parent = document.createElement('div');
  document.body.append(parent);
  const awareness = new Awareness(new Y.Doc());
  awareness.setLocalStateField('user', { name: username, color: '#c0392b' });
  const session: FolioSession = await createFolioSession({
    parent,
    state,
    markdown: 'Hello there.\n',
    awareness
  });
  cleanup.push(() => {
    session.destroy();
    awareness.destroy();
    parent.remove();
  });
  return {
    session,
    parent,
    /** The note is closed; the device stays in the room. */
    close: () => session.destroy(),
    open() {
      const provider = new CollabProvider({
        doc: session,
        awareness,
        url: 'ws://server/api/v1/room/',
        keyBytes: KEY,
        getTicket: async () => server.ticket(username, accessLevel)
      });
      cleanup.push(() => provider.destroy());
    }
  };
}

describe('live co-editing of a Folio note', () => {
  beforeEach(async () => {
    // The test environment can't fetch the core from its own URL. Once it
    // is in, `createFolio` takes it as it is.
    await initFolio({
      module_or_path: readFileSync(
        'node_modules/folio-codemirror/wasm/folio_web_bg.wasm'
      )
    });
  });

  it('carries typing and deletions both ways', async () => {
    const ann = await folioDevice('ann', ADMIN, new Uint8Array());
    const bob = await folioDevice('bob', READ_WRITE, new Uint8Array());
    ann.open();
    bob.open();
    await settle();

    bob.session.replaceMarkdown('Hello there, Ann.\n');
    await settle();
    expect(ann.session.markdown()).toBe('Hello there, Ann.\n');

    // A change that only deletes sends an update too.
    ann.session.replaceMarkdown('Hello.\n');
    await settle();
    expect(bob.session.markdown()).toBe('Hello.\n');
  });

  it("shows a writer's caret to the others, until it leaves the note", async () => {
    const ann = await folioDevice('ann', ADMIN, new Uint8Array());
    const bob = await folioDevice('bob', READ_ONLY, new Uint8Array());
    ann.open();
    bob.open();
    await settle();

    // happy-dom fires no focus event, so the caret is placed again once
    // the editor has the focus, as a click would.
    ann.session.focus('end');
    ann.session.focus('start');
    await settle();
    const caret = () =>
      bob.parent.querySelector<HTMLElement>('.cm-folio-peer-name')?.textContent;
    expect(caret()).toBe('ann');

    ann.close();
    await settle();
    expect(caret()).toBeUndefined();
  });

  it('merges what both wrote while apart, without doubling the note', async () => {
    // Both seeded the same body on their own, as two devices do.
    const ann = await folioDevice('ann', ADMIN, new Uint8Array());
    const bob = await folioDevice('bob', READ_WRITE, new Uint8Array());
    ann.session.replaceMarkdown('Hello there.\n\nFrom Ann.\n');
    bob.session.replaceMarkdown('From Bob.\n\nHello there.\n');
    ann.open();
    await settle();
    bob.open();
    await settle();

    const merged = ann.session.markdown();
    expect(bob.session.markdown()).toBe(merged);
    expect(merged.match(/Hello there\./g)).toHaveLength(1);
    expect(merged).toContain('From Ann.');
    expect(merged).toContain('From Bob.');
  });
});

describe('collaboration awareness batching', () => {
  it('sends the latest cursor once per animation frame and cancels on destroy', async () => {
    let nextFrame!: FrameRequestCallback;
    const request = vi.fn((callback: FrameRequestCallback) => {
      nextFrame = callback;
      return 1;
    });
    const cancel = vi.fn();
    vi.stubGlobal('requestAnimationFrame', request);
    vi.stubGlobal('cancelAnimationFrame', cancel);
    const ann = device('ann', ADMIN);
    const peerDoc = new Y.Doc();
    const peer = new Awareness(peerDoc);
    const provider = ann.open();
    const send = vi
      .spyOn(
        (
          provider as unknown as {
            socket: { send(cls: number, payload: Uint8Array): Promise<void> };
          }
        ).socket,
        'send'
      )
      .mockResolvedValue(undefined);
    for (let cursor = 0; cursor < 100; cursor += 1)
      ann.awareness.setLocalState({ cursor });
    expect(request).toHaveBeenCalledTimes(1);
    expect(send).not.toHaveBeenCalled();
    nextFrame(0);
    expect(send).toHaveBeenCalledTimes(1);
    const [cls, payload] = send.mock.calls[0];
    expect(cls).toBe(ROOM_CLASS_PRESENCE);
    applyAwarenessUpdate(peer, payload, 'test');
    expect(peer.getStates().get(ann.doc.clientID)).toEqual({ cursor: 99 });
    ann.awareness.setLocalState({ cursor: 100 });
    ann.close();
    expect(cancel).toHaveBeenCalledWith(1);
    nextFrame(1);
    expect(send).toHaveBeenCalledTimes(1);
    peer.destroy();
    peerDoc.destroy();
    await Promise.resolve();
  });
});

describe('sync reply', () => {
  it('carries an update with or without the state vector', () => {
    const update = Uint8Array.of(1, 2, 3);
    const vector = Uint8Array.of(9, 8);

    const both = decodeSyncReply(encodeSyncReply(update, vector));
    expect(both?.update).toEqual(update);
    expect(both?.stateVector).toEqual(vector);

    const alone = decodeSyncReply(encodeSyncReply(update));
    expect(alone?.update).toEqual(update);
    expect(alone?.stateVector).toBeNull();

    const empty = decodeSyncReply(encodeSyncReply(new Uint8Array(0)));
    expect(empty?.update.byteLength).toBe(0);
  });

  it('refuses a payload that is cut short', () => {
    expect(decodeSyncReply(Uint8Array.of(0, 0))).toBeNull();
    // Claims ten bytes of update and has two.
    expect(decodeSyncReply(Uint8Array.of(0, 0, 0, 10, 1, 2))).toBeNull();
  });
});
