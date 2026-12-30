import { describe, expect, it } from 'vitest';
import { nearestTo, nextNode } from './graph-navigate';

const ARROWS = ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'];

function walk(points: [number, number][], count = points.length) {
  const xs = Float32Array.from(points, ([x]) => x);
  const ys = Float32Array.from(points, ([, y]) => y);
  return (from: number, arrow: string) => nextNode(from, arrow, xs, ys, count);
}

describe('nextNode', () => {
  it('goes to the nearest node on the side of the arrow', () => {
    const go = walk([
      [0, 0],
      [30, 10],
      [80, 0],
      [-20, 5],
      [3, -40],
      [-5, 60]
    ]);
    expect(ARROWS.map((arrow) => go(0, arrow))).toEqual([3, 1, 4, 5]);
    expect(go(2, 'ArrowRight')).toBe(2);
  });

  it('passes over nodes that are not laid out yet', () => {
    const points: [number, number][] = [
      [0, 0],
      [NaN, NaN],
      [50, 0],
      [10, 0]
    ];
    expect(walk(points, 3)(0, 'ArrowRight')).toBe(2);
  });

  it('reaches every node from every other', () => {
    // Two far apart clusters, points on a grid, and two on one spot.
    const points: [number, number][] = [];
    for (let i = 0; i < 40; i++)
      points.push([(i * 37) % 101, (i * 53) % 97], [900 + (i % 7) * 10, i * 4]);
    points.push([...points[0]]);
    const go = walk(points);
    for (const start of points.keys()) {
      const seen = new Set([start]);
      for (const at of seen)
        for (const arrow of ARROWS) seen.add(go(at, arrow));
      expect(seen.size).toBe(points.length);
    }
  });
});

it('finds the node nearest to a point', () => {
  const xs = Float32Array.of(0, NaN, 10, 6);
  const ys = Float32Array.of(0, NaN, 10, 6);
  expect(nearestTo(7, 7, xs, ys, 4)).toBe(3);
  expect(nearestTo(7, 7, xs, ys, 3)).toBe(2);
  expect(nearestTo(7, 7, xs, ys, 0)).toBe(-1);
});
