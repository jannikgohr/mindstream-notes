import { describe, expect, it } from 'vitest';
import {
  computeRenderGeometry,
  INK_RENDER_MAX_SIDE,
  INK_RENDER_PADDING
} from './render-png';

describe('computeRenderGeometry', () => {
  it('matches mindstream-ink bounds, padding and clamping', () => {
    const geom = computeRenderGeometry([
      {
        color: 0xff000000,
        width: 64,
        points: [
          { x: 100, y: 200, pressure: 1 },
          { x: 300, y: 200, pressure: 1 }
        ]
      }
    ]);
    expect(geom).toEqual({
      minX: 68,
      minY: 168,
      width: 312,
      height: 112,
      scale: 1
    });
  });

  it('scales large pages down to MAX_SIDE', () => {
    const geom = computeRenderGeometry([
      {
        color: 0xff000000,
        width: 4,
        points: [
          { x: 0, y: 0, pressure: 1 },
          { x: 4000, y: 0, pressure: 1 }
        ]
      },
      {
        color: 0xff000000,
        width: 4,
        points: [{ x: 2000, y: 500, pressure: 1 }]
      }
    ]);
    expect(geom).not.toBeNull();
    expect(geom!.width).toBe(INK_RENDER_MAX_SIDE);
    expect(geom!.height).toBeLessThan(300);
    expect(geom!.scale).toBeCloseTo(
      INK_RENDER_MAX_SIDE / (4004 + INK_RENDER_PADDING * 2)
    );
  });

  it('returns null without finite points', () => {
    expect(computeRenderGeometry([])).toBeNull();
    expect(
      computeRenderGeometry([
        { color: 0xff000000, width: 4, points: [{ x: NaN, y: 1, pressure: 1 }] }
      ])
    ).toBeNull();
  });
});
