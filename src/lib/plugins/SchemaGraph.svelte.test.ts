import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { LayoutPositions, LayoutRequest } from './graph-layout';
import type { GraphFrame } from './graph-renderer';

const h = vi.hoisted(() => ({
  frames: [] as unknown[],
  positions: (_: unknown) => {},
  request: undefined as unknown,
  links: new Map<string, string[]>(),
  loads: 0
}));
vi.mock('./PluginSettingsPanel.svelte', () => ({ default: () => {} }));
vi.mock('$lib/notes/note-relations', () => ({
  loadLinksAround: async () => (h.loads++, new Map(h.links)),
  loadNoteLinks: async () => (h.loads++, new Map(h.links))
}));
vi.mock('./graph-layout', async (original) => ({
  ...(await original<typeof import('./graph-layout')>()),
  startLayoutWorker: (onPositions: (positions: unknown) => void) => {
    h.positions = onPositions;
    return {
      send: (request: unknown) => (h.request = request),
      stop: () => {}
    };
  }
}));
// Three nodes never have too many links; what counts is that it is asked.
vi.mock('./graph-detail', async (original) => ({
  ...(await original<typeof import('./graph-detail')>()),
  linkShares: () => ({ both: 0.5, one: 0.5, none: 0.5 })
}));
vi.mock('./graph-renderer', async (original) => ({
  ...(await original<typeof import('./graph-renderer')>()),
  rgba: () => [0, 0, 0, 1],
  createGraphRenderer: () => ({
    setScene: () => {},
    setStyles: () => {},
    setPositions: () => {},
    setLitLinks: () => {},
    draw: (frame: unknown) => {
      h.frames.push(frame);
      now += drawing;
    },
    destroy: () => {}
  })
}));

import type { NoteSummary } from '$lib/api';
import { tree } from '$lib/stores/tree.svelte';
import SchemaGraph from './SchemaGraph.svelte';

// happy-dom's parsed comments fail `instanceof Comment`, so Svelte does not
// skip the anchor that opens a fragment and renders the wrong nodes.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

let now = 0;
/** How much of a frame drawing the graph takes. */
let drawing = 0;
let redrawn = 0;
let waiting: FrameRequestCallback[] = [];

/** The screen redraws, `ms` after the last time. */
function frame(ms: number) {
  now = redrawn += ms;
  const due = waiting;
  waiting = [];
  for (const callback of due) callback(now);
}

function sendPositions(at: number) {
  const { version } = h.request as LayoutRequest;
  h.positions({
    version,
    active: 3,
    settled: true,
    x: Float32Array.of(0, at, -at),
    y: Float32Array.of(0, at, at)
  } satisfies LayoutPositions);
}

const props = (links: [string, string][], focus?: string) => ({
  pluginId: 'p',
  node: {
    type: 'graph' as const,
    nodes: ['a', 'b', 'c'].map((id) => ({ id, label: id.toUpperCase() })),
    links,
    focus,
    depth: 1,
    orphans: true,
    directions: false,
    onSelect: 'open'
  },
  onEvent: () => {},
  onAction: () => {}
});

async function mountGraph() {
  const graph = render(SchemaGraph, props([['a', 'b']]));
  await vi.waitFor(() => expect(h.request).toBeDefined());
  return graph;
}

const sampled = () => (h.frames.at(-1) as GraphFrame).shares.both < 1;

beforeEach(() => {
  now = redrawn = 1000;
  drawing = 0;
  waiting = [];
  h.frames = [];
  h.request = undefined;
  h.links = new Map();
  h.loads = 0;
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) =>
    waiting.push(callback)
  );
  vi.spyOn(performance, 'now').mockImplementation(() => now);
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(
    new Proxy({} as CanvasRenderingContext2D, {
      get: () => () => ({ width: 0 }),
      set: () => true
    }) as never
  );
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it.each([
  { ms: 16, perBatch: 2, fewer: false },
  { ms: 16, perBatch: 2, fewer: false, busy: 12 },
  { ms: 30, perBatch: 2, fewer: true },
  { ms: 110, perBatch: 2, fewer: true },
  // The layout can be faster than the screen, so each frame ends a glide.
  { ms: 150, perBatch: 1, fewer: true }
])(
  'draws fewer links: $fewer, with $ms ms a frame, $perBatch to a batch, $busy ms of drawing',
  async ({ ms, perBatch, fewer, busy = 0 }) => {
    drawing = busy;
    await mountGraph();
    for (let i = 0; i < 40; i++) {
      if (i % perBatch === 0) sendPositions(i);
      frame(ms);
    }
    expect(sampled()).toBe(fewer);
  }
);

it('draws every link after pauses between movements', async () => {
  await mountGraph();
  for (let i = 0; i < 30; i++) {
    sendPositions(i);
    frame(16);
    frame(16);
    redrawn += 80;
  }
  expect(sampled()).toBe(false);
});

it('names the node of the arrow keys as soon as there is one', async () => {
  const { container, rerender } = await mountGraph();
  const spoken = container.querySelector('[aria-live]')!;
  const canvas = screen.getByRole('application');
  canvas.focus();
  expect(spoken.textContent).toBe('');
  sendPositions(50);
  frame(16);
  await tick();
  expect(spoken.textContent).toBe('A, 1 link');

  h.request = undefined;
  await rerender(
    props([
      ['a', 'b'],
      ['a', 'c']
    ])
  );
  await vi.waitFor(() => expect(h.request).toBeDefined());
  await tick();
  expect(spoken.textContent).toBe('A, 2 links');

  await fireEvent.keyDown(canvas, { key: 'Escape' });
  expect(document.activeElement).not.toBe(canvas);
  expect(spoken.textContent).toBe('');
});

it.each([undefined, 'a'])(
  'shows a link once the note is saved, with the graph around %s',
  async (focus) => {
    render(SchemaGraph, props([['a', 'b']], focus));
    await vi.waitFor(() => expect(h.request).toBeDefined());
    const save = async () => {
      const loads = h.loads;
      tree.patchNote('a', { id: 'a' } as NoteSummary, true);
      await vi.waitFor(() => expect(h.loads).toBeGreaterThan(loads));
      await tick();
    };

    h.request = undefined;
    h.links = new Map([['a', ['c', 'b']]]);
    await save();
    await vi.waitFor(() => expect(h.request).toBeDefined());
    expect(
      (h.request as Extract<LayoutRequest, { type: 'layout' }>).links
    ).toHaveLength(4);

    h.request = undefined;
    h.links = new Map([['a', ['b', 'c']]]);
    await save();
    expect(h.request).toBeUndefined();
  }
);

type Layout = Extract<LayoutRequest, { type: 'layout' }>;

/** A graph of notes in a ring that has come to rest, 100 apart in a row. */
async function restingRing(size = 40) {
  const ids = Array.from({ length: size }, (_, i) => `n${i}`);
  const ring = ids.map((id, i): [string, string] => [id, ids[(i + 1) % size]]);
  const ringProps = (order: string[], links: [string, string][]) => {
    const given = props(links);
    given.node.nodes = order.map((id) => ({ id, label: id }));
    return given;
  };
  const graph = render(SchemaGraph, ringProps(ids, ring));
  await vi.waitFor(() => expect(h.request).toBeDefined());
  const grown = h.request as Layout;
  const rest = (settled: boolean) => {
    h.positions({
      version: grown.version,
      active: size,
      settled,
      x: Float32Array.from(ids, (_, i) => 100 * i),
      y: new Float32Array(size)
    } satisfies LayoutPositions);
    frame(16);
    frame(16);
  };
  rest(true);
  h.request = undefined;
  const canvas = screen.getByRole('application');
  canvas.setPointerCapture = canvas.releasePointerCapture = () => {};
  return {
    ids,
    ring,
    canvas,
    rest,
    /** Drags a note and gives the indexes of those that may move with it. */
    drag: async (index: number) => {
      const at = { clientX: 100 * index, clientY: 0, button: 0, pointerId: 1 };
      await fireEvent.pointerDown(canvas, at);
      await fireEvent.pointerMove(canvas, { ...at, clientY: 30 });
      const { free } = h.request as Extract<LayoutRequest, { type: 'drag' }>;
      await fireEvent.pointerUp(canvas, at);
      return [...free!].flatMap((one, i) => (one ? [i] : []));
    },
    update: async (order: string[], links: [string, string][]) => {
      await graph.rerender(ringProps(order, links));
      await vi.waitFor(() => expect(h.request).toBeDefined());
      return h.request as Layout;
    }
  };
}

it('keeps every note in place when only their order changed', async () => {
  const { ids, ring, update } = await restingRing();
  const request = await update([...ids].reverse(), ring);
  expect(request.free).toEqual(new Uint8Array(40));
  expect(request.alpha).toBe(0);
  expect(request.x[0]).toBe(3900);
});

it('moves only the notes a new link joins', async () => {
  const { ids, ring, update } = await restingRing();
  const request = await update(ids, [...ring, ['n3', 'n20']]);
  const free = [...request.free!].flatMap((one, i) => (one ? [i] : []));
  expect(free).toEqual([3, 20]);
});

it('lays the whole graph out again after a large change', async () => {
  const { ids, ring, update } = await restingRing();
  const more = Array.from({ length: 10 }, (_, i) => `m${i}`);
  expect((await update([...ids, ...more], ring)).free).toBeUndefined();
});

it('lays the whole graph out again after many notes went', async () => {
  const { ids, ring, update } = await restingRing();
  const left = ids.slice(0, 30);
  expect((await update(left, ring.slice(0, 29))).free).toBeUndefined();
});

it('stirs a small graph with a drag, and only the linked notes of a large one', async () => {
  const small = await restingRing();
  expect(await small.drag(3)).toHaveLength(40);
  cleanup();
  h.request = undefined;

  const large = await restingRing(5001);
  expect(await large.drag(3)).toEqual([2, 3, 4]);
  // The first drag has not settled yet.
  large.rest(false);
  expect(await large.drag(9)).toEqual([8, 9, 10]);
});

it('lets a large graph that is still being laid out finish during a drag', async () => {
  const { drag } = await restingRing(5001);
  await fireEvent.click(screen.getByRole('button', { name: /replay/i }));
  h.positions({
    version: (h.request as Layout).version,
    active: 5001,
    settled: false,
    x: Float32Array.from({ length: 5001 }, (_, i) => 100 * i),
    y: new Float32Array(5001)
  } satisfies LayoutPositions);
  frame(16);
  frame(16);
  expect(await drag(3)).toHaveLength(5001);
});

it('leaves the layout at rest when a note is only clicked', async () => {
  const { canvas } = await restingRing();
  const at = { clientX: 0, clientY: 0, button: 0, pointerId: 1 };
  await fireEvent.pointerDown(canvas, at);
  await fireEvent.pointerUp(canvas, at);
  expect(h.request).toBeUndefined();
});
