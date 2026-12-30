import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { LayoutPositions, LayoutRequest } from './graph-layout';
import type { GraphFrame } from './graph-renderer';

const h = vi.hoisted(() => ({
  frames: [] as unknown[],
  positions: (_: unknown) => {},
  request: undefined as unknown
}));
vi.mock('./PluginSettingsPanel.svelte', () => ({ default: () => {} }));
vi.mock('$lib/notes/note-relations', () => ({
  loadLinksAround: async () => new Map(),
  loadNoteLinks: async () => new Map()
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
    x: Float32Array.of(0, at, -at),
    y: Float32Array.of(0, at, at)
  } satisfies LayoutPositions);
}

const props = (links: [string, string][]) => ({
  pluginId: 'p',
  node: {
    type: 'graph' as const,
    nodes: ['a', 'b', 'c'].map((id) => ({ id, label: id.toUpperCase() })),
    links,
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

const sampled = () => (h.frames.at(-1) as GraphFrame).throughEvery > 1;

beforeEach(() => {
  now = redrawn = 1000;
  drawing = 0;
  waiting = [];
  h.frames = [];
  h.request = undefined;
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
