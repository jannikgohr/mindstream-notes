import { describe, expect, it } from 'vitest';
import { linkShares } from './graph-detail';

const view = { width: 100, height: 100, x: 0, y: 0, k: 1 };

/** Links from [ax, ay, bx, by], in world units: the view spans -50 to 50. */
function shares(links: number[][], budget: number, at = view) {
  const xs = Float32Array.from(links.flatMap(([ax, , bx]) => [ax, bx]));
  const ys = Float32Array.from(links.flatMap(([, ay, , by]) => [ay, by]));
  const pairs = Uint32Array.from(xs.keys());
  return linkShares(pairs, pairs.length, xs, ys, at, budget);
}

const BOTH = [-10, 0, 10, 0];
const ONE = [0, 0, 100, 0];
const NONE = [-100, 0, 100, 0];

describe('linkShares', () => {
  it('draws every link that fits the budget', () => {
    expect(shares([BOTH, ONE, NONE], 1000)).toEqual({
      both: 1,
      one: 1,
      none: 1
    });
  });

  it('counts only the part of a link on screen', () => {
    // 20, 50 and 100 pixels of them are.
    expect(shares([BOTH, ONE, NONE], 170).none).toBe(1);
    expect(shares([BOTH, ONE, NONE], 169).none).toBeLessThan(1);
    expect(shares([[60, -100, 60, 100]], 0.001).none).toBe(1);
  });

  it('spends the budget, on links between two nodes in view first', () => {
    for (const budget of [5, 40, 60, 120]) {
      const { both, one, none } = shares([BOTH, ONE, NONE], budget);
      expect(both * 20 + one * 50 + none * 100).toBeCloseTo(budget, 4);
      expect(both).toBeGreaterThanOrEqual(one);
      expect(one).toBeGreaterThanOrEqual(none);
    }
  });

  it('draws more of them the closer the view is', () => {
    const links = Array.from({ length: 400 }, (_, i) => {
      const [x, y] = [(i % 20) * 5 - 48, Math.floor(i / 20) * 5 - 48];
      return [x, y, x + 4, y + 4];
    });
    const near = shares(links, 500, { ...view, k: 8 });
    expect(shares(links, 500).both).toBeLessThan(near.both);
  });

  it('leaves out links whose ends have no place yet', () => {
    const { both } = shares([BOTH, [NaN, NaN, 10, 0]], 20);
    expect(both).toBe(1);
  });
});
