/**
 * Browser-side ink page renderer for handwriting recognition plugins.
 * Mirrors `mindstream-ink::render_png` using Canvas2D so the browser Wasm
 * storage engine does not need to bundle `tiny-skia` and `png`.
 */

export interface RenderInkPoint {
  x: number;
  y: number;
  pressure: number;
}

export interface RenderInkStroke {
  /** ARGB 32-bit integer. */
  color: number;
  width: number;
  points: RenderInkPoint[];
}

export const INK_RENDER_PADDING = 24;
export const INK_RENDER_MAX_SIDE = 1600;

export interface RenderGeometry {
  minX: number;
  minY: number;
  width: number;
  height: number;
  scale: number;
}

export function computeRenderGeometry(
  strokes: readonly RenderInkStroke[]
): RenderGeometry | null {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const stroke of strokes) {
    const radius = stroke.width / 2;
    for (const point of stroke.points) {
      if (!Number.isFinite(point.x) || !Number.isFinite(point.y)) continue;
      if (point.x - radius < minX) minX = point.x - radius;
      if (point.y - radius < minY) minY = point.y - radius;
      if (point.x + radius > maxX) maxX = point.x + radius;
      if (point.y + radius > maxY) maxY = point.y + radius;
    }
  }
  if (minX > maxX) return null;
  const rawW = maxX - minX + INK_RENDER_PADDING * 2;
  const rawH = maxY - minY + INK_RENDER_PADDING * 2;
  const scale = Math.min(INK_RENDER_MAX_SIDE / Math.max(rawW, rawH), 1);
  const width = Math.min(
    Math.max(Math.ceil(rawW * scale), 1),
    INK_RENDER_MAX_SIDE
  );
  const height = Math.min(
    Math.max(Math.ceil(rawH * scale), 1),
    INK_RENDER_MAX_SIDE
  );
  return { minX, minY, width, height, scale };
}

function rgbaCss(argb: number): string {
  const a = ((argb >>> 24) & 0xff) / 255;
  const r = (argb >>> 16) & 0xff;
  const g = (argb >>> 8) & 0xff;
  const b = argb & 0xff;
  return `rgba(${r}, ${g}, ${b}, ${a})`;
}

function widthAt(strokeWidth: number, scale: number, pressure: number): number {
  const clamped = Math.min(Math.max(pressure, 0), 1);
  const w = Math.max(strokeWidth * scale * (0.25 + 0.75 * clamped), 1);
  return Math.round(w * 4) / 4;
}

function drawStrokes(
  ctx: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D,
  strokes: readonly RenderInkStroke[],
  geom: RenderGeometry
): void {
  ctx.fillStyle = '#ffffff';
  ctx.fillRect(0, 0, geom.width, geom.height);
  ctx.save();
  ctx.scale(geom.scale, geom.scale);
  ctx.translate(INK_RENDER_PADDING - geom.minX, INK_RENDER_PADDING - geom.minY);
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';

  for (const stroke of strokes) {
    const points = stroke.points.filter(
      (p) => Number.isFinite(p.x) && Number.isFinite(p.y)
    );
    if (points.length === 0) continue;
    const color = rgbaCss(stroke.color);
    ctx.strokeStyle = color;
    ctx.fillStyle = color;

    const dot = (p: RenderInkPoint) => {
      const r = widthAt(stroke.width, geom.scale, p.pressure) / geom.scale / 2;
      ctx.beginPath();
      ctx.arc(p.x, p.y, r, 0, Math.PI * 2);
      ctx.fill();
    };

    if (points.length === 1) {
      dot(points[0]);
      continue;
    }

    let start = 0;
    while (start + 1 < points.length) {
      const w = widthAt(stroke.width, geom.scale, points[start + 1].pressure);
      let end = start + 1;
      while (
        end + 1 < points.length &&
        widthAt(stroke.width, geom.scale, points[end + 1].pressure) === w
      ) {
        end += 1;
      }
      ctx.lineWidth = w / geom.scale;
      ctx.beginPath();
      ctx.moveTo(points[start].x, points[start].y);
      for (let i = start + 1; i <= end; i += 1) {
        ctx.lineTo(points[i].x, points[i].y);
      }
      ctx.stroke();
      start = end;
    }
  }
  ctx.restore();
}

export async function renderInkStrokesToPng(
  strokes: readonly RenderInkStroke[]
): Promise<Uint8Array | null> {
  const geom = computeRenderGeometry(strokes);
  if (!geom) return null;
  if (typeof OffscreenCanvas !== 'undefined') {
    const canvas = new OffscreenCanvas(geom.width, geom.height);
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;
    drawStrokes(ctx, strokes, geom);
    const blob = await canvas.convertToBlob({ type: 'image/png' });
    return new Uint8Array(await blob.arrayBuffer());
  }
  if (typeof document !== 'undefined') {
    const canvas = document.createElement('canvas');
    canvas.width = geom.width;
    canvas.height = geom.height;
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;
    drawStrokes(ctx, strokes, geom);
    const blob = await new Promise<Blob | null>((resolve) =>
      canvas.toBlob(resolve, 'image/png')
    );
    return blob ? new Uint8Array(await blob.arrayBuffer()) : null;
  }
  return null;
}
