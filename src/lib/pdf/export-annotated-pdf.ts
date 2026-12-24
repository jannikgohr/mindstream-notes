/**
 * Render a PDF note's local-first annotations into the PDF binary as
 * real PDF annotation objects, so external readers (Acrobat, Preview,
 * Foxit, etc.) see them as native highlights / ink / sticky notes
 * and the underlying text stays selectable.
 *
 * Mapping (lossy on purpose — we pick the closest standard PDF type):
 *   highlight  -> /Subtype /Highlight  (with optional /Contents body)
 *   comment    -> /Subtype /Square     (rect outline + /Contents body)
 *   ink        -> /Subtype /Ink        (PDF ink polylines)
 *   signature  -> /Subtype /Ink        (pad-local strokes mapped into
 *                                       the placement rect, with a filled
 *                                       appearance stream for variable width)
 *
 * Coordinates: our model already stores points in PDF user space
 * (origin bottom-left, Y up) — see PdfNoteViewer's use of
 * viewport.convertToPdfPoint. We pass them through unchanged.
 */

import type { PDFRef } from 'pdf-lib';
import type {
  PdfAnnotation,
  PdfInkStroke,
  PdfRect,
  PdfSignatureSnapshot
} from './types';
import {
  outlineSegments,
  strokeBounds,
  strokeOutlinePoints
} from './stroke-utils';
import { pressureWidth } from '$lib/ink/editor-helpers';

const ANNOT_FLAG_PRINT = 4;
export const COMMENT_BORDER_WIDTH = 1.5;

export function hexToRgb(hex: string): [number, number, number] {
  const v = hex.replace('#', '');
  if (v.length !== 6) return [0, 0, 0];
  const r = parseInt(v.slice(0, 2), 16) / 255;
  const g = parseInt(v.slice(2, 4), 16) / 255;
  const b = parseInt(v.slice(4, 6), 16) / 255;
  if (Number.isNaN(r) || Number.isNaN(g) || Number.isNaN(b)) return [0, 0, 0];
  return [r, g, b];
}

function rectArray(rect: PdfRect): [number, number, number, number] {
  return [rect.x, rect.y, rect.x + rect.width, rect.y + rect.height];
}

export function unionRects(rects: PdfRect[]): PdfRect {
  if (rects.length === 0) return { x: 0, y: 0, width: 0, height: 0 };
  let minX = Number.POSITIVE_INFINITY;
  let minY = Number.POSITIVE_INFINITY;
  let maxX = Number.NEGATIVE_INFINITY;
  let maxY = Number.NEGATIVE_INFINITY;
  for (const r of rects) {
    minX = Math.min(minX, r.x);
    minY = Math.min(minY, r.y);
    maxX = Math.max(maxX, r.x + r.width);
    maxY = Math.max(maxY, r.y + r.height);
  }
  return { x: minX, y: minY, width: maxX - minX, height: maxY - minY };
}

// PDF 1.7 §12.5.6.10: 8 numbers per quad. Acrobat reads them in
// top-left, top-right, bottom-left, bottom-right order; we match that.
function quadPointsForRect(rect: PdfRect): number[] {
  const x1 = rect.x;
  const x2 = rect.x + rect.width;
  const yBot = rect.y;
  const yTop = rect.y + rect.height;
  return [x1, yTop, x2, yTop, x1, yBot, x2, yBot];
}

/** Bounding box of a set of strokes, padded by the widest stroke. */
export function inkBounds(strokes: PdfInkStroke[]): PdfRect {
  return strokeBounds(
    strokes.flatMap((s) => s.points),
    Math.max(...strokes.map((s) => s.width))
  );
}

function inkListFromStrokes(strokes: PdfInkStroke[]): number[][] {
  return strokes
    .filter((s) => s.points.length >= 2)
    .map((s) => s.points.flatMap((p) => [p.x, p.y]));
}

/** Map a signature's pad-local stroke (top-down Y in 0..pad.height)
 *  into the annotation's placement rect (PDF user space, Y up). */
function mapSignatureToPlacement(
  signature: PdfSignatureSnapshot,
  placement: PdfRect
): PdfInkStroke[] {
  const sx = placement.width / Math.max(1, signature.width);
  const sy = placement.height / Math.max(1, signature.height);
  return signature.strokes.map((stroke) => ({
    id: stroke.id,
    color: stroke.color,
    // PDF /BS /W is in user-space units. The on-screen pad is small;
    // scale stroke width by the placement's Y scale so signatures
    // dropped at different sizes look proportional.
    width: Math.max(0.5, stroke.width * sy),
    points: stroke.points.map((point) => ({
      x: placement.x + point.x * sx,
      y: placement.y + placement.height - point.y * sy
    }))
  }));
}

function annotationIsLive(annotation: PdfAnnotation): boolean {
  return !annotation.deletedAt;
}

export type PdfLibModule = typeof import('pdf-lib');
export type PdfDocument = Awaited<
  ReturnType<PdfLibModule['PDFDocument']['load']>
>;
export type PdfContext = PdfDocument['context'];

function buildHighlight(
  annotation: PdfAnnotation,
  lib: PdfLibModule,
  context: PdfContext
) {
  const [r, g, b] = hexToRgb(annotation.color);
  const quadPoints = annotation.rects.flatMap(quadPointsForRect);
  const bbox = unionRects(annotation.rects);
  const dict: Record<string, unknown> = {
    Type: 'Annot',
    Subtype: 'Highlight',
    Rect: rectArray(bbox),
    QuadPoints: quadPoints,
    C: [r, g, b],
    CA: annotation.opacity,
    F: ANNOT_FLAG_PRINT,
    T: lib.PDFHexString.fromText(annotation.authorId),
    M: lib.PDFString.of(toPdfDate(annotation.updatedAt))
  };
  const appearance = buildRectsAppearanceRef(annotation, bbox, context);
  if (appearance) dict.AP = { N: appearance };
  if (annotation.body) {
    dict.Contents = lib.PDFHexString.fromText(annotation.body);
  }
  return dict;
}

function buildComment(
  annotation: PdfAnnotation,
  lib: PdfLibModule,
  context: PdfContext
) {
  const [r, g, b] = hexToRgb(annotation.color);
  const rect = unionRects(annotation.rects);
  const appearance = buildRectsAppearanceRef(annotation, rect, context);
  return {
    Type: 'Annot',
    Subtype: 'Square',
    Rect: rectArray(rect),
    C: [r, g, b],
    CA: annotation.opacity,
    F: ANNOT_FLAG_PRINT,
    BS: { Type: 'Border', W: COMMENT_BORDER_WIDTH },
    T: lib.PDFHexString.fromText(annotation.authorId),
    M: lib.PDFString.of(toPdfDate(annotation.updatedAt)),
    Contents: lib.PDFHexString.fromText(annotation.body ?? ''),
    ...(appearance ? { AP: { N: appearance } } : {})
  };
}

function buildInk(
  annotation: PdfAnnotation,
  lib: PdfLibModule,
  context: PdfContext
) {
  if (!annotation.strokes || annotation.strokes.length === 0) return null;
  const inkList = inkListFromStrokes(annotation.strokes);
  if (inkList.length === 0) return null;
  const bbox = inkBounds(annotation.strokes);
  const [r, g, b] = hexToRgb(annotation.strokes[0].color || annotation.color);
  const width = annotation.strokes[0]?.width ?? 1.5;
  const dict: Record<string, unknown> = {
    Type: 'Annot',
    Subtype: 'Ink',
    Rect: rectArray(bbox),
    InkList: inkList,
    C: [r, g, b],
    CA: annotation.opacity,
    F: ANNOT_FLAG_PRINT,
    BS: { Type: 'Border', W: width },
    T: lib.PDFHexString.fromText(annotation.authorId),
    M: lib.PDFString.of(toPdfDate(annotation.updatedAt))
  };
  if (annotation.body) {
    dict.Contents = lib.PDFHexString.fromText(annotation.body);
  }
  const appearance = annotation.id.startsWith('shared:')
    ? buildSharedInkAppearanceRef(
        annotation.strokes,
        annotation.opacity,
        bbox,
        context
      )
    : buildPolylineInkAppearanceRef(
        annotation.strokes,
        annotation.color,
        annotation.opacity,
        bbox,
        context
      );
  if (appearance) dict.AP = { N: appearance };
  return dict;
}

/** False for malformed geometry, which no appearance can be scaled to. */
function hasArea({ width, height }: PdfRect): boolean {
  return width > 0 && height > 0 && Number.isFinite(width * height);
}

/**
 * Appearance of a highlight or comment as the viewer draws it, relative to
 * `box`: each rect filled under the text, a comment's outlined too. Without
 * one, every reader makes up its own look. Null when there is nothing to draw.
 */
function buildRectsAppearanceRef(
  { type, rects, color, opacity }: PdfAnnotation,
  box: PdfRect,
  context: PdfContext
): PDFRef | null {
  if (!hasArea(box)) return null;
  const [r, g, b] = hexToRgb(color).map(pdfNumber);
  const outlined = type === 'comment';
  // Keeps the outline inside the rect, like the viewer's border box.
  const inset = outlined ? COMMENT_BORDER_WIDTH / 2 : 0;
  const body = [`${r} ${g} ${b} rg`];
  if (outlined)
    body.push(`${r} ${g} ${b} RG`, `${pdfNumber(COMMENT_BORDER_WIDTH)} w`);
  for (const rect of rects) {
    const sides = [
      rect.x - box.x + inset,
      rect.y - box.y + inset,
      Math.max(0, rect.width - inset * 2),
      Math.max(0, rect.height - inset * 2)
    ];
    body.push(`${sides.map(pdfNumber).join(' ')} re`, outlined ? 'B' : 'f');
  }
  return formRef(context, body, box, {
    ca: opacity,
    CA: 1,
    BM: 'Multiply'
  });
}

/**
 * Form XObject that paints `body` with `opacity` applied to every paint,
 * over a box the size of `size`.
 */
export function opacityFormRef(
  context: PdfContext,
  body: string[],
  size: { width: number; height: number },
  opacity: number
): PDFRef {
  return formRef(context, body, size, { CA: opacity, ca: opacity });
}

function formRef(
  context: PdfContext,
  body: string[],
  size: { width: number; height: number },
  graphicsState: Record<string, number | string>
): PDFRef {
  return context.register(
    context.flateStream(['q', '/GS0 gs', ...body, 'Q'].join('\n'), {
      Type: 'XObject',
      Subtype: 'Form',
      BBox: [0, 0, size.width, size.height],
      Resources: { ExtGState: { GS0: graphicsState } }
    })
  );
}

/**
 * Appearance stream for shared (handwriting-layer) ink: one segment per
 * point pair so pressure can vary the width along the stroke. Coordinates
 * are relative to `bbox`'s origin.
 */
export function buildSharedInkAppearanceRef(
  strokes: PdfInkStroke[],
  opacity: number,
  bbox: PdfRect,
  context: PdfContext
): PDFRef {
  const commands = ['1 J', '1 j'];
  for (const stroke of strokes) {
    const [red, green, blue] = hexToRgb(stroke.color);
    commands.push(`${red} ${green} ${blue} RG`);
    for (let i = 1; i < stroke.points.length; i++) {
      const a = stroke.points[i - 1],
        b = stroke.points[i];
      const width =
        stroke.width *
        pressureWidth(((a.pressure ?? 1) + (b.pressure ?? 1)) / 2);
      commands.push(
        `${pdfNumber(width)} w`,
        `${pdfNumber(a.x - bbox.x)} ${pdfNumber(a.y - bbox.y)} m`,
        `${pdfNumber(b.x - bbox.x)} ${pdfNumber(b.y - bbox.y)} l`,
        'S'
      );
    }
  }
  return opacityFormRef(context, commands, bbox, opacity);
}

/**
 * Legacy PDF-layer ink, drawn the way the viewer draws it: one polyline
 * per stroke at its nominal width with round caps and joins.
 */
export function buildPolylineInkAppearanceRef(
  strokes: PdfInkStroke[],
  fallbackColor: string,
  opacity: number,
  bbox: PdfRect,
  context: PdfContext
): PDFRef | null {
  if (!hasArea(bbox)) return null;
  const commands = ['1 J', '1 j'];
  for (const stroke of strokes) {
    if (stroke.points.length < 2) continue;
    const [r, g, b] = hexToRgb(stroke.color || fallbackColor);
    commands.push(
      `${pdfNumber(r)} ${pdfNumber(g)} ${pdfNumber(b)} RG`,
      `${pdfNumber(stroke.width)} w`
    );
    stroke.points.forEach((point, index) => {
      commands.push(
        `${pdfNumber(point.x - bbox.x)} ${pdfNumber(point.y - bbox.y)} ${index === 0 ? 'm' : 'l'}`
      );
    });
    commands.push('S');
  }
  if (commands.length === 2) return null;
  return opacityFormRef(context, commands, bbox, opacity);
}

export function pdfNumber(value: number): string {
  return Number.isFinite(value) ? value.toFixed(3).replace(/\.?0+$/, '') : '0';
}

function signaturePointToAppearance(
  point: { x: number; y: number },
  signature: PdfSignatureSnapshot,
  placement: PdfRect
): { x: number; y: number } {
  const sx = placement.width / Math.max(1, signature.width);
  const sy = placement.height / Math.max(1, signature.height);
  return {
    x: point.x * sx,
    y: placement.height - point.y * sy
  };
}

function quadraticToCubic(
  start: { x: number; y: number },
  control: { x: number; y: number },
  end: { x: number; y: number }
): string {
  const c1 = {
    x: start.x + (2 / 3) * (control.x - start.x),
    y: start.y + (2 / 3) * (control.y - start.y)
  };
  const c2 = {
    x: end.x + (2 / 3) * (control.x - end.x),
    y: end.y + (2 / 3) * (control.y - end.y)
  };
  return `${pdfNumber(c1.x)} ${pdfNumber(c1.y)} ${pdfNumber(c2.x)} ${pdfNumber(c2.y)} ${pdfNumber(end.x)} ${pdfNumber(end.y)} c`;
}

function signatureStrokeAppearancePath(
  stroke: PdfInkStroke,
  signature: PdfSignatureSnapshot,
  placement: PdfRect
): string {
  const outline = strokeOutlinePoints(stroke);
  if (outline.length === 0) return '';

  // Control and end points keep the two decimals the outline path has
  // always been written with, and a non-finite point drops the whole stroke.
  const toAppearance = (x: number, y: number) => {
    const point = { x: Number(x.toFixed(2)), y: Number(y.toFixed(2)) };
    if (!Number.isFinite(point.x) || !Number.isFinite(point.y)) return null;
    return signaturePointToAppearance(point, signature, placement);
  };

  let current = toAppearance(outline[0][0], outline[0][1]);
  if (!current) return '';
  const commands = [`${pdfNumber(current.x)} ${pdfNumber(current.y)} m`];

  for (const [control, end] of outlineSegments(outline)) {
    const c = toAppearance(control[0], control[1]);
    const e = toAppearance(end[0], end[1]);
    if (!c || !e) return '';
    commands.push(quadraticToCubic(current, c, e));
    current = e;
  }

  commands.push('f');
  return commands.join('\n');
}

async function buildSignatureImageAppearanceRef(
  image: PdfSignatureSnapshot['image'],
  placement: PdfRect,
  opacity: number,
  out: PdfDocument,
  context: PdfContext
): Promise<PDFRef | null> {
  if (!image?.dataUrl || image.mimeType !== 'image/png') return null;
  try {
    const png = await out.embedPng(image.dataUrl);
    const stream = context.flateStream(
      [
        'q',
        '/GS0 gs',
        `${pdfNumber(placement.width)} 0 0 ${pdfNumber(placement.height)} 0 0 cm`,
        '/Im0 Do',
        'Q'
      ].join('\n'),
      {
        Type: 'XObject',
        Subtype: 'Form',
        BBox: [0, 0, placement.width, placement.height],
        Resources: {
          XObject: {
            Im0: png.ref
          },
          ExtGState: {
            GS0: {
              ca: opacity,
              CA: opacity
            }
          }
        }
      }
    );
    return context.register(stream);
  } catch {
    return null;
  }
}

function buildSignatureStrokeAppearanceRef(
  signature: PdfSignatureSnapshot,
  placement: PdfRect,
  opacity: number,
  context: PdfContext
): PDFRef | null {
  const commands: string[] = [];
  for (const stroke of signature.strokes) {
    const path = signatureStrokeAppearancePath(stroke, signature, placement);
    if (!path) continue;
    const [r, g, b] = hexToRgb(stroke.color);
    commands.push(`${pdfNumber(r)} ${pdfNumber(g)} ${pdfNumber(b)} rg`, path);
  }
  if (commands.length === 0) return null;
  return opacityFormRef(context, commands, placement, opacity);
}

/**
 * Appearance stream for a signature placed at `placement`, with
 * coordinates relative to the placement's origin. Prefers the captured PNG
 * and falls back to the vector strokes.
 */
export async function buildSignatureAppearanceRef(
  signature: PdfSignatureSnapshot,
  placement: PdfRect,
  opacity: number,
  out: PdfDocument,
  context: PdfContext
): Promise<PDFRef | null> {
  return (
    (await buildSignatureImageAppearanceRef(
      signature.image,
      placement,
      opacity,
      out,
      context
    )) ??
    buildSignatureStrokeAppearanceRef(signature, placement, opacity, context)
  );
}

async function buildSignature(
  annotation: PdfAnnotation,
  lib: PdfLibModule,
  out: PdfDocument,
  context: PdfContext
): Promise<Record<string, unknown> | null> {
  if (!annotation.signature) return null;
  const placement = unionRects(annotation.rects);
  const strokes = mapSignatureToPlacement(annotation.signature, placement);
  const inkList = inkListFromStrokes(strokes);
  if (inkList.length === 0) return null;
  const [r, g, b] = hexToRgb(strokes[0].color || annotation.color);
  const width = strokes[0]?.width ?? 1.5;
  const dict: Record<string, unknown> = {
    Type: 'Annot',
    Subtype: 'Ink',
    Rect: rectArray(placement),
    InkList: inkList,
    C: [r, g, b],
    CA: annotation.opacity,
    F: ANNOT_FLAG_PRINT,
    BS: { Type: 'Border', W: width },
    T: lib.PDFHexString.fromText(annotation.authorId),
    M: lib.PDFString.of(toPdfDate(annotation.updatedAt))
  };
  const appearanceRef = await buildSignatureAppearanceRef(
    annotation.signature,
    placement,
    annotation.opacity,
    out,
    context
  );
  if (appearanceRef) dict.AP = { N: appearanceRef };
  if (annotation.body) {
    dict.Contents = lib.PDFHexString.fromText(annotation.body);
  }
  return dict;
}

function toPdfDate(iso: string): string {
  // PDF date string: D:YYYYMMDDHHmmSSZ
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) {
    return `D:${new Date().toISOString().replace(/[-:T]/g, '').slice(0, 14)}Z`;
  }
  const pad = (n: number) => n.toString().padStart(2, '0');
  return (
    `D:${d.getUTCFullYear()}${pad(d.getUTCMonth() + 1)}${pad(d.getUTCDate())}` +
    `${pad(d.getUTCHours())}${pad(d.getUTCMinutes())}${pad(d.getUTCSeconds())}Z`
  );
}

async function buildAnnotationDict(
  annotation: PdfAnnotation,
  lib: PdfLibModule,
  context: PdfContext,
  out: PdfDocument
): Promise<Record<string, unknown> | null> {
  switch (annotation.type) {
    case 'highlight':
      return buildHighlight(annotation, lib, context);
    case 'comment':
      return buildComment(annotation, lib, context);
    case 'ink':
      return buildInk(annotation, lib, context);
    case 'signature':
      return buildSignature(annotation, lib, out, context);
    default:
      return null;
  }
}

/**
 * Build an annotated copy of the source PDF. Pure: takes bytes in, gets
 * bytes out, never touches the DOM or Yjs. The component layer is
 * responsible for fetching the source bytes and triggering the download.
 */
export async function exportAnnotatedPdf(
  sourceBytes: Uint8Array,
  annotations: PdfAnnotation[]
): Promise<Uint8Array> {
  const lib = await import('pdf-lib');
  const out = await lib.PDFDocument.load(sourceBytes, {
    // Trust the source: it's bytes we already opened with pdf.js in
    // the same session. Allowing updates is the default; we just don't
    // want pdf-lib failing on quirky-but-readable PDFs.
    updateMetadata: false,
    ignoreEncryption: false
  });
  const context = out.context;
  const pages = out.getPages();
  const annotsKey = lib.PDFName.of('Annots');

  for (const annotation of annotations) {
    if (!annotationIsLive(annotation)) continue;
    if (annotation.pageIndex < 0 || annotation.pageIndex >= pages.length)
      continue;
    const dict = await buildAnnotationDict(annotation, lib, context, out);
    if (!dict) continue;
    // pdf-lib types `obj` as accepting a recursive Literal shape, which
    // isn't an exported type — Record<string, unknown> is structurally
    // identical but TS can't prove it. Cast at the boundary instead of
    // polluting each builder's return type with internal pdf-lib types.
    const annotObj = context.obj(dict as Parameters<typeof context.obj>[0]);
    const ref = context.register(annotObj);
    const page = pages[annotation.pageIndex];
    const existing = page.node.get(annotsKey);
    if (existing instanceof lib.PDFArray) {
      existing.push(ref);
    } else {
      page.node.set(annotsKey, context.obj([ref]));
    }
  }

  return await out.save();
}
