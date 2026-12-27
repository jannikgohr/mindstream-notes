/**
 * The part of the canvas that stays the same from one frame to the next:
 * the pages and the finished strokes, kept in a bitmap of the canvas's
 * size. A frame that only moves the pen copies it and draws the live
 * stroke on top.
 *
 * The bitmap must equal what painting everything again would give, pixel
 * for pixel. So whatever the pages depend on goes into `scene`, and a
 * change there repaints it all. A change of the strokes repaints it all
 * too, except when strokes were only added and none belongs below one
 * that is already there.
 */

import type { InkPoint } from '$lib/ink/page';
import type { StrokeBounds } from '$lib/ink/stroke-types';

export interface SettledStroke {
  points: InkPoint[];
  bounds: StrokeBounds;
  /** CSS colour, as displayed. */
  color: string;
  width: number;
}

export interface SettledFrame {
  /** Size of the canvas in device pixels. */
  width: number;
  height: number;
  /** How far past its own width a stroke can colour pixels, in page units. */
  spill: number;
  /** Everything the pages and the view are painted from. */
  scene: readonly unknown[];
  /** Everything `strokes` is derived from, besides `scene`. */
  content: readonly unknown[];
  strokes(): SettledStroke[];
  /** Paints the pages. Leaves the context ready for `paintStroke`. */
  paintScene(ctx: CanvasRenderingContext2D): void;
  paintStroke(ctx: CanvasRenderingContext2D, stroke: SettledStroke): void;
}

export function createSettledLayer(options: {
  /** The browser dropped the bitmap, so the canvas needs a new frame. */
  onLost(): void;
}) {
  let canvas: HTMLCanvasElement | null = null;
  let scene: readonly unknown[] | null = null;
  let content: readonly unknown[] = [];
  let painted: SettledStroke[] = [];

  function invalidate(): void {
    scene = null;
  }

  function lost(): void {
    invalidate();
    options.onLost();
  }

  /**
   * The bitmap for this frame, painted as far as needed, or null when there
   * is none to be had and the frame has to be painted directly.
   */
  function update(frame: SettledFrame): HTMLCanvasElement | null {
    if (!canvas) {
      canvas = document.createElement('canvas');
      canvas.addEventListener('contextrestored', lost);
    }
    const ctx = canvas.getContext('2d');
    if (!ctx || ctx.isContextLost?.()) return null;
    if (canvas.width !== frame.width || canvas.height !== frame.height) {
      canvas.width = frame.width;
      canvas.height = frame.height;
      invalidate();
    }
    const sameScene = scene !== null && sameItems(scene, frame.scene);
    if (sameScene && sameItems(content, frame.content)) return canvas;

    const strokes = frame.strokes();
    let missing = sameScene
      ? strokesToAdd(painted, strokes, frame.spill)
      : null;
    if (!missing) {
      frame.paintScene(ctx);
      missing = strokes;
    }
    for (const stroke of missing) frame.paintStroke(ctx, stroke);
    scene = frame.scene;
    content = frame.content;
    painted = strokes;
    return canvas;
  }

  /** Give the memory back. The next `update` starts over. */
  function release(): void {
    if (!canvas) return;
    canvas.removeEventListener('contextrestored', lost);
    canvas.width = 0;
    canvas.height = 0;
    canvas = null;
    painted = [];
    invalidate();
  }

  return { update, invalidate, release };
}

/**
 * The strokes of `next` to paint over a bitmap that shows `painted`, or
 * null when that would not look like painting all of `next` in order.
 */
export function strokesToAdd(
  painted: SettledStroke[],
  next: SettledStroke[],
  spill: number
): SettledStroke[] | null {
  const added: SettledStroke[] = [];
  let at = 0;
  for (const stroke of next) {
    const before = painted[at];
    if (
      before?.points === stroke.points &&
      before.color === stroke.color &&
      before.width === stroke.width
    ) {
      if (added.some((below) => mayTouch(below, stroke, spill))) return null;
      at += 1;
    } else {
      added.push(stroke);
    }
  }
  return at === painted.length ? added : null;
}

function mayTouch(a: SettledStroke, b: SettledStroke, spill: number): boolean {
  const reach = (a.width + b.width) / 2 + 2 * spill;
  return (
    a.bounds.minX - reach <= b.bounds.maxX &&
    a.bounds.maxX + reach >= b.bounds.minX &&
    a.bounds.minY - reach <= b.bounds.maxY &&
    a.bounds.maxY + reach >= b.bounds.minY
  );
}

function sameItems(a: readonly unknown[], b: readonly unknown[]): boolean {
  return a.length === b.length && a.every((item, i) => Object.is(item, b[i]));
}
