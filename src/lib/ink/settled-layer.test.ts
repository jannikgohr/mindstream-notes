// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  createSettledLayer,
  type SettledFrame,
  type SettledStroke
} from './settled-layer';

afterEach(() => vi.restoreAllMocks());

function stroke(minX: number, maxX: number, color = '#000'): SettledStroke {
  return {
    points: [
      { x: minX, y: 10, pressure: 1 },
      { x: maxX, y: 10, pressure: 1 }
    ],
    bounds: { minX, minY: 10, maxX, maxY: 10 },
    color,
    width: 4
  };
}

/** A layer whose bitmap is the list of what was painted into it. */
function harness() {
  const context = { isContextLost: () => false };
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(
    context as never
  );
  const onLost = vi.fn();
  const layer = createSettledLayer({ onLost });
  let bitmap: SettledStroke[] = [];
  let strokes: SettledStroke[] = [];
  let version = 0;
  const work = { scenes: 0, strokes: 0, lists: 0 };
  const frame: SettledFrame = {
    width: 100,
    height: 50,
    spill: 1,
    scene: ['view'],
    content: [version],
    strokes: () => {
      work.lists++;
      return strokes;
    },
    paintScene: () => {
      work.scenes++;
      bitmap = [];
    },
    paintStroke: (_ctx, stroke) => {
      work.strokes++;
      bitmap.push(stroke);
    }
  };
  return {
    layer,
    onLost,
    context,
    bitmap: () => bitmap,
    /** Draw a frame and say what it had to paint. */
    draw(change: Partial<SettledFrame> & { list?: SettledStroke[] } = {}) {
      const { list, ...rest } = change;
      if (list) {
        strokes = list;
        frame.content = [++version];
      }
      Object.assign(frame, rest, { scene: rest.scene ?? [...frame.scene] });
      Object.assign(work, { scenes: 0, strokes: 0, lists: 0 });
      const canvas = layer.update(frame)!;
      return { canvas, ...work };
    }
  };
}

describe('settled ink layer', () => {
  const a = stroke(0, 10);
  const b = stroke(100, 110);

  it('paints nothing while neither the scene nor the strokes change', () => {
    const { draw } = harness();
    expect(draw({ list: [a, b] })).toMatchObject({ scenes: 1, strokes: 2 });
    expect(draw()).toMatchObject({ scenes: 0, strokes: 0, lists: 0 });
  });

  it('adds a new stroke without painting the others', () => {
    const { draw, bitmap } = harness();
    draw({ list: [a] });
    expect(draw({ list: [a, b] })).toMatchObject({ scenes: 0, strokes: 1 });
    expect(bitmap()).toEqual([a, b]);
  });

  it('adds a stroke below one it does not touch, and repaints when it does', () => {
    const { draw, bitmap } = harness();
    draw({ list: [b] });
    expect(draw({ list: [a, b] })).toMatchObject({ scenes: 0, strokes: 1 });
    const crossing = stroke(5, 105);
    expect(draw({ list: [a, crossing, b] })).toMatchObject({
      scenes: 1,
      strokes: 3
    });
    expect(bitmap()).toEqual([a, crossing, b]);
  });

  it('repaints when a stroke goes, changes colour or moves', () => {
    const { draw, bitmap } = harness();
    draw({ list: [a, b] });
    for (const list of [
      [a],
      [{ ...a, color: '#f00' }],
      [{ ...a, points: [...a.points] }],
      []
    ]) {
      expect(draw({ list }).scenes).toBe(1);
      expect(bitmap()).toEqual(list);
    }
  });

  it('repaints when the scene or the canvas size changes', () => {
    const { draw } = harness();
    draw({ list: [a, b] });
    expect(draw({ scene: ['panned'] })).toMatchObject({
      scenes: 1,
      strokes: 2
    });
    const resized = draw({ width: 200 });
    expect(resized).toMatchObject({ scenes: 1, strokes: 2 });
    expect(resized.canvas.width).toBe(200);
  });

  it('repaints after the browser dropped the bitmap', () => {
    const { draw, onLost } = harness();
    const { canvas } = draw({ list: [a] });
    canvas.dispatchEvent(new Event('contextrestored'));
    expect(onLost).toHaveBeenCalledOnce();
    expect(draw()).toMatchObject({ scenes: 1, strokes: 1 });
  });

  it('has no bitmap to offer while its context is lost', () => {
    const { layer, draw, context } = harness();
    draw({ list: [a] });
    context.isContextLost = () => true;
    expect(draw().canvas).toBeNull();
    context.isContextLost = () => false;
    layer.invalidate();
    expect(draw()).toMatchObject({ scenes: 1, strokes: 1 });
  });

  it('gives its memory back, and starts over when needed again', () => {
    const { draw, layer } = harness();
    const { canvas } = draw({ list: [a] });
    layer.release();
    expect([canvas.width, canvas.height]).toEqual([0, 0]);
    expect(draw()).toMatchObject({ scenes: 1, strokes: 1 });
  });
});
