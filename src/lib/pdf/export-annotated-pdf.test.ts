/**
 * Round-trip tests for the annotated-PDF exporter. We build a blank
 * source PDF with pdf-lib, run it through exportAnnotatedPdf with each
 * annotation type, then re-open the result with pdf-lib and inspect
 * the page's /Annots dictionary to verify the right entries landed.
 *
 * The point isn't pixel-rendering fidelity (that's pdf-lib's job) —
 * it's that our shape mapping doesn't silently drop fields or write
 * malformed dictionaries that crash external readers.
 */

import { describe, expect, it } from 'vitest';
import { PDFArray, PDFDict, PDFDocument, PDFName, PDFString } from 'pdf-lib';
import { inflateSync } from 'node:zlib';
import {
  buildSignatureAppearanceRef,
  exportAnnotatedPdf
} from './export-annotated-pdf';
import { outlineSegments, strokeOutlinePoints } from './stroke-utils';
import type {
  PdfAnnotation,
  PdfInkStroke,
  PdfSignatureSnapshot
} from './types';

const PNG_DATA_URL =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';

async function makeBlankPdfBytes(pageCount = 1): Promise<Uint8Array> {
  const doc = await PDFDocument.create();
  for (let i = 0; i < pageCount; i++) {
    doc.addPage([612, 792]); // US Letter, the default
  }
  return await doc.save();
}

function annotation(overrides: Partial<PdfAnnotation>): PdfAnnotation {
  return {
    id: overrides.id ?? crypto.randomUUID(),
    type: overrides.type ?? 'highlight',
    pageIndex: overrides.pageIndex ?? 0,
    rects: overrides.rects ?? [{ x: 100, y: 100, width: 200, height: 20 }],
    color: overrides.color ?? '#facc15',
    opacity: overrides.opacity ?? 0.5,
    authorId: overrides.authorId ?? 'tester',
    createdAt: overrides.createdAt ?? '2026-06-03T00:00:00.000Z',
    updatedAt: overrides.updatedAt ?? '2026-06-03T00:00:00.000Z',
    body: overrides.body,
    resolved: overrides.resolved,
    deletedAt: overrides.deletedAt,
    strokes: overrides.strokes,
    signature: overrides.signature
  };
}

async function readPageAnnots(bytes: Uint8Array, pageIndex = 0) {
  const doc = await PDFDocument.load(bytes);
  const page = doc.getPage(pageIndex);
  const raw = page.node.get(PDFName.of('Annots'));
  if (!(raw instanceof PDFArray)) return [];
  return raw.asArray().map((ref) => {
    const obj = doc.context.lookup(ref);
    if (!(obj instanceof PDFDict)) throw new Error('annot is not a dict');
    return obj;
  });
}

function arrayNumbers(value: unknown): number[] {
  expect(value).toBeInstanceOf(PDFArray);
  return (value as PDFArray).asArray().map((n) => Number(n.toString()));
}

describe('exportAnnotatedPdf', () => {
  it('preserves shared ink pressure in an appearance stream readable by external PDF readers', async () => {
    const out = await exportAnnotatedPdf(await makeBlankPdfBytes(), [
      annotation({
        id: 'shared:stroke',
        type: 'ink',
        opacity: 0.4,
        strokes: [
          {
            id: 's',
            color: '#ff0000',
            width: 4,
            points: [
              { x: 100, y: 100, pressure: 0.2 },
              { x: 120, y: 110, pressure: 0.4 },
              { x: 150, y: 100, pressure: 1.5 }
            ]
          }
        ]
      })
    ]);
    const doc = await PDFDocument.load(out);
    const [annot] = await readPageAnnots(out);
    const appearance = annot.get(PDFName.of('AP')) as PDFDict;
    const stream = doc.context.lookup(
      appearance.get(PDFName.of('N'))
    ) as unknown as { getContents(): Uint8Array; dict: PDFDict };
    const commands = inflateSync(stream.getContents()).toString('utf8');
    const widths = [...commands.matchAll(/([\d.]+) w/g)].map((m) =>
      Number(m[1])
    );
    expect(widths).toHaveLength(2);
    expect(widths[1]).toBeGreaterThan(widths[0]);
    expect(commands).toContain('1 0 0 RG');
    expect(commands.match(/\nS/g)).toHaveLength(2);
    expect(
      arrayNumbers(stream.dict.get(PDFName.of('BBox')))
        .slice(2)
        .every((size) => size > 0)
    ).toBe(true);
    const resources = stream.dict.lookup(PDFName.of('Resources'), PDFDict);
    const graphics = resources
      .lookup(PDFName.of('ExtGState'), PDFDict)
      .lookup(PDFName.of('GS0'), PDFDict);
    expect(Number(graphics.get(PDFName.of('CA'))!.toString())).toBe(0.4);
    expect(annot.get(PDFName.of('InkList'))).toBeInstanceOf(PDFArray);
  });

  it('exports shared strokes without pressure using the normal pen width', async () => {
    const out = await exportAnnotatedPdf(await makeBlankPdfBytes(), [
      annotation({
        id: 'shared:legacy',
        type: 'ink',
        strokes: [
          {
            id: 's',
            color: '#000000',
            width: 2,
            points: [
              { x: 1, y: 1 },
              { x: 10, y: 10 }
            ]
          }
        ]
      })
    ]);
    const [annot] = await readPageAnnots(out);
    expect(annot.get(PDFName.of('AP'))).toBeInstanceOf(PDFDict);
  });
  it('returns a parseable PDF when no annotations are present', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, []);
    const reopened = await PDFDocument.load(out);
    expect(reopened.getPageCount()).toBe(1);
  });

  it('writes a /Highlight annotation with QuadPoints and Contents', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, [
      annotation({
        type: 'highlight',
        rects: [{ x: 50, y: 700, width: 200, height: 14 }],
        body: 'note on this passage'
      })
    ]);
    const annots = await readPageAnnots(out);
    expect(annots).toHaveLength(1);
    const dict = annots[0];
    expect(dict.get(PDFName.of('Subtype'))).toEqual(PDFName.of('Highlight'));
    const quad = dict.get(PDFName.of('QuadPoints'));
    expect(quad).toBeInstanceOf(PDFArray);
    // 8 numbers per quad × 1 rect = 8 entries
    expect((quad as PDFArray).size()).toBe(8);
    const contents = dict.get(PDFName.of('Contents'));
    expect(contents).toBeDefined();
  });

  it('writes a /Square annotation for comments', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, [
      annotation({ type: 'comment', body: 'is this right?' })
    ]);
    const annots = await readPageAnnots(out);
    expect(annots).toHaveLength(1);
    expect(annots[0].get(PDFName.of('Subtype'))).toEqual(PDFName.of('Square'));
  });

  it('brings along how highlights, comments and ink look', async () => {
    const color = '#ff0000';
    const rects = [
      { x: 50, y: 720, width: 200, height: 14 },
      { x: 50, y: 700, width: 80, height: 14 }
    ];
    const points = [
      { x: 60, y: 60 },
      { x: 80, y: 90 },
      { x: 100, y: 60 }
    ];
    const out = await exportAnnotatedPdf(await makeBlankPdfBytes(), [
      annotation({ type: 'highlight', color, opacity: 0.4, rects }),
      annotation({ type: 'comment', color, opacity: 0.2, rects: [rects[0]] }),
      annotation({
        type: 'ink',
        color,
        opacity: 0.8,
        strokes: [{ id: 's', color, width: 3, points }]
      })
    ]);
    const doc = await PDFDocument.load(out);
    const looks = (await readPageAnnots(out)).map((annot) => {
      const appearance = annot.get(PDFName.of('AP')) as PDFDict;
      const stream = doc.context.lookup(
        appearance.get(PDFName.of('N'))
      ) as unknown as { getContents(): Uint8Array; dict: PDFDict };
      const state = stream.dict
        .lookup(PDFName.of('Resources'), PDFDict)
        .lookup(PDFName.of('ExtGState'), PDFDict)
        .lookup(PDFName.of('GS0'), PDFDict);
      return {
        size: arrayNumbers(stream.dict.get(PDFName.of('BBox'))),
        state: state.toString().replace(/\s+/g, ' '),
        paint: inflateSync(stream.getContents()).toString('utf8').split('\n')
      };
    });
    const [highlight, comment, ink] = looks;
    expect(highlight.size).toEqual([0, 0, 200, 34]);
    expect(highlight.state).toContain('/ca 0.4');
    expect(highlight.state).toContain('/BM /Multiply');
    expect(highlight.paint).toEqual(
      expect.arrayContaining(['1 0 0 rg', '0 20 200 14 re', '0 0 80 14 re'])
    );
    // The frame stays fully opaque and inside the box.
    expect(comment.state).toContain('/ca 0.2');
    expect(comment.state).toContain('/CA 1');
    expect(comment.paint).toEqual(
      expect.arrayContaining(['1.5 w', '0.75 0.75 198.5 12.5 re', 'B'])
    );
    expect(ink.state).toContain('/CA 0.8');
    expect(ink.paint).toEqual(expect.arrayContaining(['3 w', 'S']));
  });

  it('falls back to black and a zero rect for malformed comment geometry', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, [
      annotation({ type: 'comment', color: '#bad', rects: [] })
    ]);
    const [dict] = await readPageAnnots(out);
    expect(arrayNumbers(dict.get(PDFName.of('C')))).toEqual([0, 0, 0]);
    expect(arrayNumbers(dict.get(PDFName.of('Rect')))).toEqual([0, 0, 0, 0]);
    expect(dict.get(PDFName.of('AP'))).toBeUndefined();
  });

  it('writes an /Ink annotation with an InkList for pen strokes', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, [
      annotation({
        type: 'ink',
        rects: [{ x: 100, y: 100, width: 200, height: 50 }],
        strokes: [
          {
            id: 's1',
            color: '#111827',
            width: 2,
            points: [
              { x: 100, y: 100 },
              { x: 150, y: 130 },
              { x: 200, y: 110 }
            ]
          }
        ]
      })
    ]);
    const annots = await readPageAnnots(out);
    expect(annots).toHaveLength(1);
    const dict = annots[0];
    expect(dict.get(PDFName.of('Subtype'))).toEqual(PDFName.of('Ink'));
    const inkList = dict.get(PDFName.of('InkList'));
    expect(inkList).toBeInstanceOf(PDFArray);
    expect((inkList as PDFArray).size()).toBe(1); // one stroke
    const stroke = (inkList as PDFArray).asArray()[0];
    expect(stroke).toBeInstanceOf(PDFArray);
    expect((stroke as PDFArray).size()).toBe(6); // 3 points × (x,y)
  });

  it('writes an /Ink annotation for signatures, mapping pad coords to placement', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, [
      annotation({
        type: 'signature',
        rects: [{ x: 100, y: 100, width: 180, height: 60 }],
        signature: {
          id: 'sig-1',
          width: 420,
          height: 168,
          strokes: [
            {
              id: 'pad-s1',
              color: '#111827',
              width: 3,
              points: [
                { x: 0, y: 0 }, // top-left of pad
                { x: 420, y: 168 } // bottom-right of pad
              ]
            }
          ]
        }
      })
    ]);
    const annots = await readPageAnnots(out);
    expect(annots).toHaveLength(1);
    const dict = annots[0];
    expect(dict.get(PDFName.of('Subtype'))).toEqual(PDFName.of('Ink'));
    const inkList = dict.get(PDFName.of('InkList')) as PDFArray;
    const stroke = inkList.asArray()[0] as PDFArray;
    const nums = stroke.asArray().map((n) => Number(n.toString()));
    // pad (0, 0) -> top-left of placement, which in PDF coords is
    // (rect.x, rect.y + rect.height) = (100, 160)
    expect(nums[0]).toBeCloseTo(100);
    expect(nums[1]).toBeCloseTo(160);
    // pad (420, 168) -> bottom-right -> (rect.x + rect.width, rect.y) = (280, 100)
    expect(nums[2]).toBeCloseTo(280);
    expect(nums[3]).toBeCloseTo(100);
  });

  it('adds a filled appearance stream for variable-width signatures', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, [
      annotation({
        type: 'signature',
        rects: [{ x: 100, y: 100, width: 180, height: 60 }],
        signature: {
          id: 'sig-1',
          width: 420,
          height: 168,
          strokes: [
            {
              id: 'pad-s1',
              color: '#111827',
              width: 6,
              points: [
                { x: 20, y: 80, pressure: 1.6 },
                { x: 140, y: 40, pressure: 1.2 },
                { x: 260, y: 100, pressure: 0.7 },
                { x: 400, y: 70, pressure: 0.4 }
              ]
            }
          ]
        }
      })
    ]);

    const doc = await PDFDocument.load(out);
    const annots = await readPageAnnots(out);
    const ap = annots[0].get(PDFName.of('AP'));
    expect(ap).toBeInstanceOf(PDFDict);
    const normalRef = (ap as PDFDict).get(PDFName.of('N'));
    const normal = doc.context.lookup(normalRef);
    const contents = inflateSync(
      (normal as unknown as { getContents: () => Uint8Array }).getContents()
    ).toString('utf8');
    expect(contents).toContain(' rg');
    expect(contents).toContain(' c');
    expect(contents).toContain('f');
  });

  it('uses the transparent PNG appearance when a scanned signature has one', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, [
      annotation({
        type: 'signature',
        rects: [{ x: 100, y: 100, width: 180, height: 60 }],
        signature: {
          id: 'sig-1',
          width: 420,
          height: 168,
          image: {
            dataUrl: PNG_DATA_URL,
            width: 420,
            height: 168,
            mimeType: 'image/png'
          },
          strokes: [
            {
              id: 'pad-s1',
              color: '#111827',
              width: 3,
              points: [
                { x: 0, y: 0 },
                { x: 420, y: 168 }
              ]
            }
          ]
        }
      })
    ]);

    const doc = await PDFDocument.load(out);
    const annots = await readPageAnnots(out);
    const ap = annots[0].get(PDFName.of('AP')) as PDFDict;
    const normal = doc.context.lookup(ap.get(PDFName.of('N')));
    const contents = inflateSync(
      (normal as unknown as { getContents: () => Uint8Array }).getContents()
    ).toString('utf8');
    expect(contents).toContain('/Im0 Do');
  });

  it('writes Contents for ink and signature annotations with a body', async () => {
    const source = await makeBlankPdfBytes();
    const strokes = [
      {
        id: 's1',
        color: '#111827',
        width: 2,
        points: [
          { x: 100, y: 100 },
          { x: 200, y: 110 }
        ]
      }
    ];
    const out = await exportAnnotatedPdf(source, [
      annotation({ type: 'ink', body: 'ink note', strokes }),
      annotation({
        type: 'signature',
        body: 'signed here',
        signature: { id: 'sig-1', width: 420, height: 168, strokes }
      })
    ]);
    const annots = await readPageAnnots(out);
    expect(annots).toHaveLength(2);
    for (const dict of annots) {
      expect(dict.get(PDFName.of('Contents'))).toBeDefined();
    }
  });

  it('skips ink and signature annotations without exportable strokes', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, [
      annotation({ type: 'ink', strokes: undefined }),
      annotation({
        type: 'ink',
        strokes: [
          { id: 's1', color: '#111827', width: 2, points: [{ x: 1, y: 1 }] }
        ]
      }),
      annotation({ type: 'signature', signature: undefined }),
      annotation({
        type: 'signature',
        signature: {
          id: 'sig-1',
          width: 420,
          height: 168,
          strokes: [
            {
              id: 'pad-s1',
              color: '#111827',
              width: 3,
              points: [{ x: 0, y: 0 }]
            }
          ]
        }
      })
    ]);
    expect(await readPageAnnots(out)).toHaveLength(0);
  });

  it('falls back to the stroke appearance when the PNG cannot be embedded', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, [
      annotation({
        type: 'signature',
        rects: [{ x: 100, y: 100, width: 180, height: 60 }],
        signature: {
          id: 'sig-1',
          width: 420,
          height: 168,
          image: {
            dataUrl: 'data:image/png;base64,not-actually-a-png',
            width: 420,
            height: 168,
            mimeType: 'image/png'
          },
          strokes: [
            {
              id: 'pad-s1',
              color: '#111827',
              width: 3,
              points: [
                { x: 0, y: 0 },
                { x: 420, y: 168 }
              ]
            }
          ]
        }
      })
    ]);
    const doc = await PDFDocument.load(out);
    const annots = await readPageAnnots(out);
    const ap = annots[0].get(PDFName.of('AP')) as PDFDict;
    const normal = doc.context.lookup(ap.get(PDFName.of('N')));
    const contents = inflateSync(
      (normal as unknown as { getContents: () => Uint8Array }).getContents()
    ).toString('utf8');
    // Vector fallback, not the (unembeddable) image.
    expect(contents).not.toContain('/Im0 Do');
    expect(contents).toContain(' rg');
  });

  it('writes a well-formed date even for an unparseable timestamp', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, [
      annotation({ updatedAt: 'not-a-date' })
    ]);
    const annots = await readPageAnnots(out);
    const m = annots[0].get(PDFName.of('M'));
    expect(m).toBeInstanceOf(PDFString);
    expect((m as PDFString).asString()).toMatch(/^D:\d{14}Z$/);
  });

  it('skips annotations of unknown type', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, [
      annotation({ type: 'sticker' as PdfAnnotation['type'] })
    ]);
    expect(await readPageAnnots(out)).toHaveLength(0);
  });

  it('skips annotations that fall outside the page range', async () => {
    const source = await makeBlankPdfBytes(2);
    const out = await exportAnnotatedPdf(source, [
      annotation({ pageIndex: 5, body: 'orphan' }),
      annotation({ pageIndex: -1, body: 'negative' }),
      annotation({ pageIndex: 1, body: 'real' })
    ]);
    expect(await readPageAnnots(out, 0)).toHaveLength(0);
    expect(await readPageAnnots(out, 1)).toHaveLength(1);
  });

  it('skips annotations with deletedAt set', async () => {
    const source = await makeBlankPdfBytes();
    const out = await exportAnnotatedPdf(source, [
      annotation({ body: 'kept' }),
      annotation({ body: 'tombstoned', deletedAt: '2026-06-03T00:00:01.000Z' })
    ]);
    expect(await readPageAnnots(out)).toHaveLength(1);
  });

  it('appends to an existing /Annots array instead of replacing it', async () => {
    // Pre-seed the source PDF with one annotation so we can verify our
    // exporter preserves it. Without the append branch we'd silently
    // wipe whatever the source PDF already had on the page.
    const seed = await PDFDocument.create();
    const page = seed.addPage([612, 792]);
    const pre = seed.context.obj({
      Type: 'Annot',
      Subtype: 'Text',
      Rect: [10, 10, 30, 30],
      Contents: PDFString.of('pre-existing')
    });
    const preRef = seed.context.register(pre);
    page.node.set(PDFName.of('Annots'), seed.context.obj([preRef]));
    const source = await seed.save();

    const out = await exportAnnotatedPdf(source, [annotation({ body: 'new' })]);
    expect(await readPageAnnots(out)).toHaveLength(2);
  });
});

describe('signature stroke appearance geometry', () => {
  const stroke: PdfInkStroke = {
    id: 'pad-s1',
    color: '#111827',
    width: 3,
    points: [
      { x: 10, y: 10, pressure: 0.4 },
      { x: 60, y: 30, pressure: 1 },
      { x: 90, y: 20, pressure: 0.7 },
      { x: 120, y: 60, pressure: 0.5 }
    ]
  };
  const signature: PdfSignatureSnapshot = {
    id: 'sig-geometry',
    width: 200,
    height: 100,
    strokes: [stroke]
  };
  // 2× scale on both axes, with the Y axis flipped.
  const placement = { x: 0, y: 0, width: 400, height: 200 };

  it('draws one cubic per outline segment, ending on the raw midpoints', async () => {
    const doc = await PDFDocument.create();
    const ref = await buildSignatureAppearanceRef(
      signature,
      placement,
      1,
      doc,
      doc.context
    );
    expect(ref).not.toBeNull();
    const stream = doc.context.lookup(ref!) as unknown as {
      getContents: () => Uint8Array;
    };
    const curves = inflateSync(stream.getContents())
      .toString('utf8')
      .split('\n')
      .filter((line) => line.endsWith(' c'))
      .map((line) => line.split(' ').slice(0, 6).map(Number));

    const segments = outlineSegments(strokeOutlinePoints(stroke));
    expect(curves).toHaveLength(segments.length);
    // Each end point is the midpoint of the raw outline, rounded to two
    // decimals, then mapped into placement space.
    const round2 = (value: number) => Number(value.toFixed(2));
    segments.forEach(([, [x, y]], i) => {
      expect(curves[i][4]).toBeCloseTo(round2(x) * 2, 3);
      expect(curves[i][5]).toBeCloseTo(placement.height - round2(y) * 2, 3);
    });
  });

  it('drops a stroke that has a non-finite point', async () => {
    const doc = await PDFDocument.create();
    const broken: PdfSignatureSnapshot = {
      ...signature,
      strokes: [
        {
          ...stroke,
          points: [...stroke.points, { x: NaN, y: 5 }]
        }
      ]
    };
    expect(
      await buildSignatureAppearanceRef(broken, placement, 1, doc, doc.context)
    ).toBeNull();
  });
});
