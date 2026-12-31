import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor
} from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';
import type { Note } from '$lib/api';
import { emit, TauriEventName, type TauriEvents } from '$lib/api/events';
import { parseHistorySnapshot } from '$lib/history/snapshot';
import { InkDocument } from '$lib/ink/document';
import { DEFAULT_PAGE, type InkPage } from '$lib/ink/page';
import { INK_FINGER_SETTING } from '$lib/ink/editor-helpers';
import { INK_PAGES } from '$lib/ink/page-document';
import type { createCollabSession } from '$lib/editor/collab-session';
import { setSettingValue } from '$lib/settings/store.svelte';
import { getNoteHistory } from '$lib/stores/note-history-bridge.svelte';
import { tree } from '$lib/stores/tree.svelte';

const stored = vi.hoisted(() => ({
  state: [] as number[],
  loads: 0,
  save: vi.fn(async (_id: string, _state: unknown) => {})
}));
type Room = Parameters<typeof createCollabSession<RoomContext, never>>[0];
type RoomContext = {
  handle: { apply_remote_update: (update: Uint8Array) => boolean };
};
const live = vi.hoisted(() => ({ room: null as unknown }));
vi.mock('$lib/editor/collab-session', () => ({
  createCollabSession: (room: unknown) => {
    live.room = room;
    return { setup: async () => {}, disconnect() {}, destroy() {} };
  }
}));
vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  loadNote: async (id: string) => {
    stored.loads++;
    return {
      id,
      note_kind: 'ink',
      body: '',
      yrs_state: stored.state
    } as unknown as Note;
  },
  getRoomSocketUrl: () => 'wss://room',
  drawingSaveInkState: stored.save
}));

import InkWebNoteEditor from './InkWebNoteEditor.svelte';

// See KanbanCardContent.svelte.test.ts.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  tree.ready = false;
});

const shown = () => {
  const snapshot = parseHistorySnapshot(
    getNoteHistory('note')!.currentSnapshot() as string,
    'ink'
  );
  return InkDocument.fromBytes(
    'bytes' in snapshot ? snapshot.bytes : new Uint8Array()
  );
};
const strokes = () => shown().visibleStrokes();

const pdfPage: InkPage = {
  id: 'pdf_page_1',
  ...DEFAULT_PAGE,
  background: { kind: 'image', assetId: 'asset_pdf', pageIndex: 0 }
};

const stroke = (x: number, y = 5) => ({
  color: 0,
  width: 2,
  points: [
    { x, y, pressure: 1 },
    { x: x + 1, y, pressure: 1 }
  ]
});

/** An open note, and another device that has its ink. */
async function openNote(seedPages?: InkPage[]) {
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue(
    new DOMRect(0, 0, 800, 600)
  );
  const peer = new InkDocument();
  if (seedPages) peer.restorePages(seedPages);
  else peer.insertPages([]);
  stored.state = Array.from(peer.encode());
  const { component, unmount } = render(InkWebNoteEditor, {
    noteId: 'note',
    ariaLabel: 'Ink',
    seedPages
  });
  const canvas = screen.getByLabelText('Ink') as HTMLCanvasElement;
  canvas.setPointerCapture = () => {};
  await waitFor(() => expect(shown().hasPages()).toBe(true));
  await component.flush();
  stored.save.mockClear();

  const pull = async () => {
    // Another device that opens a PDF writes its pages again.
    for (const page of seedPages ?? [])
      peer.doc.getMap<InkPage>(INK_PAGES).set(page.id, page);
    stored.state = Array.from(peer.encode());
    const loads = stored.loads;
    await emit(TauriEventName.SyncCompleted, {
      notes_pulled_ids: ['note']
    } as unknown as TauriEvents['sync-completed']);
    await waitFor(() => expect(stored.loads).toBeGreaterThan(loads));
    // The editor takes the loaded note in before the next task.
    await new Promise((resolve) => setTimeout(resolve));
  };
  const pen = (type: 'Down' | 'Move' | 'Up', x: number, y = 300) =>
    fireEvent[`pointer${type}`](canvas, {
      pointerId: 1,
      pointerType: 'pen',
      pressure: 0.5,
      buttons: 1,
      clientX: x,
      clientY: y
    });
  const touch = (type: 'Down' | 'Move' | 'Up', pointerId: number, x: number) =>
    fireEvent[`pointer${type}`](canvas, {
      pointerId,
      pointerType: 'touch',
      clientX: x,
      clientY: 500
    });
  const press = (name: string) =>
    fireEvent.click(screen.getByRole('button', { name }));
  // The tool is remembered from one note to the next.
  await press('Pen');
  return { component, unmount, peer, pull, pen, touch, press };
}

it.each([
  ['a handwritten note', undefined],
  ['handwriting on a PDF', [pdfPage]]
])('takes in pulled strokes in %s', async (_, seedPages) => {
  const { component, peer, pull, pen, press } = await openNote(seedPages);
  await pen('Down', 300);
  await pen('Move', 340);

  peer.addStrokes([stroke(5)]);
  await pull();
  await pen('Move', 380);
  await pen('Up', 380);
  expect(strokes()).toHaveLength(2);
  const own = strokes().find((it) => it.points[0].x > 9)!;
  expect(own.points.at(-1)!.x - own.points[0].x).toBeGreaterThan(40);

  await component.flush();
  stored.save.mockClear();
  peer.addStrokes([stroke(9)]);
  await pull();
  await press('Undo');
  expect(strokes()).toHaveLength(3);
  await component.flush();
  expect(stored.save).not.toHaveBeenCalled();

  if (seedPages) return;
  const [first] = shown().pages();
  const pageOf = () => shown().pageStrokes(first.id).length;
  expect(pageOf()).toBe(3);
  await pen('Down', 300);
  peer.movePage(first.id, 1);
  await pull();
  await pen('Move', 380);
  await pen('Up', 380);
  expect(shown().pages()[1].id).toBe(first.id);
  expect(pageOf()).toBe(4);
});

it('keeps a move of a selection and a change that arrives while it is dragged', async () => {
  const { component, peer, pull, pen, press } = await openNote();
  await pen('Down', 300);
  await pen('Move', 340);
  await pen('Up', 340);
  await component.flush();
  peer.applyRemoteUpdate(shown().encode());
  const [{ id, points }] = strokes();

  await press('Lasso select');
  await pen('Down', 200, 200);
  await pen('Move', 500, 200);
  await pen('Move', 500, 400);
  await pen('Move', 200, 400);
  await pen('Up', 200, 400);
  await pen('Down', 320);
  await pen('Move', 360);
  peer.styleStrokes([id], { width: 9 });
  peer.insertPages([{ id: 'last', ...DEFAULT_PAGE }]);
  await pull();
  await pen('Up', 360);

  const [moved] = strokes();
  expect(moved.width).toBe(9);
  expect(moved.points[0].x).toBeGreaterThan(points[0].x + 10);
});

it.each([
  ['during', true],
  ['before', false]
])(
  'leaves a selection on its page that moves %s a resize',
  async (_, during) => {
    const { component, peer, pull, pen, press } = await openNote();
    await pen('Down', 300, 250);
    await pen('Move', 400, 350);
    await pen('Up', 400, 350);
    await component.flush();
    peer.applyRemoteUpdate(shown().encode());
    const [first] = shown().pages();

    await press('Lasso select');
    await pen('Down', 200, 200);
    await pen('Move', 500, 200);
    await pen('Move', 500, 400);
    await pen('Move', 200, 400);
    await pen('Up', 200, 400);
    peer.movePage(first.id, 1);
    if (!during) await pull();
    await pen('Down', 400, 350);
    await pen('Move', 350, 300);
    if (during) await pull();
    await pen('Up', 350, 300);

    expect(shown().pages()[1].id).toBe(first.id);
    expect(shown().pageStrokes(first.id)).toEqual(peer.pageStrokes(first.id));
    if (!during) return;
    // Still selected, only the drag is off.
    await fireEvent.keyDown(document.activeElement!, { key: 'Delete' });
    expect(strokes()).toHaveLength(0);
  }
);

it('undoes nothing while a change waits for the pen', async () => {
  const { component, peer, pull, pen, press } = await openNote();
  await pen('Down', 300);
  await pen('Move', 340);
  await pen('Up', 340);
  await component.flush();
  peer.applyRemoteUpdate(shown().encode());
  await pen('Down', 300, 400);
  await pen('Move', 340, 400);
  peer.styleStrokes([strokes()[0].id], { width: 9 });
  await pull();
  await press('Undo');
  await pen('Up', 340, 400);
  await press('Undo');

  expect(strokes().map((it) => it.width)).toEqual([9, expect.any(Number)]);
});

it('brings back no erased stroke that the other device cut meanwhile', async () => {
  const { peer, pull, pen, press } = await openNote();
  await pen('Down', 300);
  await pen('Move', 500);
  await pen('Up', 500);
  peer.applyRemoteUpdate(shown().encode());
  const { points } = strokes()[0];

  await press('Eraser');
  await pen('Down', 300);
  await waitFor(() => expect(strokes()).toHaveLength(0));
  const half = points[0].x + (points.at(-1)!.x - points[0].x) / 2;
  peer.sliceAtMany([{ x: half, y: points[0].y }], 10);
  await pull();
  await pen('Up', 300);
  expect(strokes()).toHaveLength(2);
  await press('Undo');
  expect(strokes()).toHaveLength(2);
});

it('saves what a live room sends during a stroke, and the stroke on closing', async () => {
  const { component, unmount, peer, pen } = await openNote();
  const saved = () => {
    const doc = InkDocument.fromBytes(peer.encode());
    for (const [, state] of stored.save.mock.calls)
      doc.applyRemoteUpdate(new Uint8Array(state as number[]));
    return doc.visibleStrokes();
  };
  await pen('Down', 300);
  await pen('Move', 340);
  const other = InkDocument.fromBytes(peer.encode());
  other.addStrokes([stroke(5)]);
  const { handle } = (live.room as Room).getContext()!.value;
  expect(handle.apply_remote_update(new Uint8Array([1, 2, 3]))).toBe(false);
  handle.apply_remote_update(other.encode());
  await component.flush();
  expect(saved()).toHaveLength(1);

  unmount();
  await waitFor(() => expect(saved()).toHaveLength(2));
});

it.each([
  ['drawing with a finger is on', true],
  ['drawing with a finger is off', false]
])('keeps a pen stroke when a palm touches and %s', async (_, finger) => {
  await setSettingValue(INK_FINGER_SETTING, finger);
  const { pen, touch } = await openNote();
  const write = async (during: () => Promise<unknown>) => {
    await pen('Down', 300);
    await pen('Move', 340);
    await during();
    await pen('Move', 380);
    await pen('Up', 380);
    return strokes().at(-1)!.points;
  };
  const alone = await write(async () => {});

  const during = await write(async () => {
    await touch('Down', 2, 500);
    await touch('Move', 2, 520);
    await touch('Down', 3, 600);
    await touch('Move', 3, 640);
  });
  await touch('Move', 2, 560);
  await touch('Up', 3, 640);
  await touch('Up', 2, 560);

  await touch('Down', 4, 500);
  await touch('Move', 4, 500);
  await touch('Down', 5, 600);
  const after = await write(async () => {
    await touch('Move', 4, 560);
  });
  await touch('Move', 4, 600);
  await touch('Up', 5, 600);
  await touch('Up', 4, 600);

  // The same points each time: the page didn't move either.
  expect(during).toEqual(alone);
  expect(after).toEqual(alone);
  expect(strokes()).toHaveLength(3);
});

it.each([
  ['Pen', false],
  ['Lasso select', false],
  ['Eraser', false],
  ['Pen', true]
])(
  'lets a finger draw after the pen button took over from the %s (in the trash: %s)',
  async (tool, trashed) => {
    await setSettingValue(INK_FINGER_SETTING, true);
    const { pen, touch, press } = await openNote();
    const button = (action: string) =>
      window.dispatchEvent(
        new CustomEvent('mindstream:android-stylus-eraser', {
          detail: { action, points: [{ x: 700, y: 500 }] }
        })
      );
    await press(tool);
    // A note missing from a loaded tree is in the trash.
    tree.ready = trashed;
    await pen('Down', 300);
    await pen('Move', 340);
    // From here on the page hears nothing more of the pen, its lifting included.
    button('move');
    button('up');
    tree.ready = false;
    await press('Pen');
    const before = strokes().length;
    await touch('Down', 2, 400);
    await touch('Move', 2, 440);
    await touch('Up', 2, 440);
    expect(strokes()).toHaveLength(before + 1);
  }
);
