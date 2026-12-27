import { describe, expect, it, vi } from 'vitest';
import { InkDocument } from './document';
import { decodePayload } from './stroke-codec';

vi.mock('./stroke-codec', async (original) => {
  const codec = await original<typeof import('./stroke-codec')>();
  return { ...codec, decodePayload: vi.fn(codec.decodePayload) };
});

const VIEW = { minX: -50, minY: -50, maxX: 1300, maxY: 4000 };

function write(doc: InkDocument, x: number, y: number, width = 4) {
  doc.beginStroke(0xff112233, width);
  for (let i = 0; i < 6; i++) doc.pushPoint(x + i * 30.1, y + i / 3, 0.3);
  return doc.endStroke().value!;
}

function written(count: number) {
  const doc = new InkDocument();
  for (let i = 0; i < count; i++) write(doc, 40 + i * 11, 60 + i * 13);
  doc.visibleStrokesInBounds(VIEW);
  return doc;
}

/** What a document that reads everything afresh would show. */
function expectSameAsReopened(doc: InkDocument) {
  const fresh = InkDocument.fromBytes(doc.encode());
  expect(doc.visibleStrokes()).toEqual(fresh.visibleStrokes());
  expect(doc.visibleStrokesInBounds(VIEW, 2)).toEqual(
    fresh.visibleStrokesInBounds(VIEW, 2)
  );
  expect(doc.layout()).toEqual(fresh.layout());
}

describe('finishing a stroke', () => {
  it('reads only the new stroke', () => {
    const doc = written(40);
    vi.mocked(decodePayload).mockClear();
    write(doc, 500, 500, 9);
    expect(doc.visibleStrokesInBounds(VIEW)).toHaveLength(41);
    expect(decodePayload).toHaveBeenCalledTimes(1);
    expectSameAsReopened(doc);
  });

  it('leaves the other strokes the objects they were', () => {
    const doc = written(3);
    const before = doc.visibleStrokesInBounds(VIEW).map((s) => s.points);
    write(doc, 500, 500);
    const after = doc.visibleStrokesInBounds(VIEW).map((s) => s.points);
    expect(before.every((points) => after.includes(points))).toBe(true);
  });

  it('can be erased, selected and undone right away', () => {
    const doc = written(5);
    const id = write(doc, 700, 900);
    expect(
      doc.strokeIdsInLasso([
        { x: 650, y: 850 },
        { x: 950, y: 850 },
        { x: 950, y: 950 },
        { x: 650, y: 950 }
      ])
    ).toEqual([id]);
    doc.undoLast();
    expectSameAsReopened(doc);
    doc.redoLast();
    expectSameAsReopened(doc);
    expect(doc.eraseAt({ x: 700, y: 900 }, 6).value).toEqual([id]);
    expectSameAsReopened(doc);
  });

  it('matches a reopened note with stored pages, onto a new last page too', () => {
    const doc = written(5);
    doc.insertPages([{ id: 'wide', width: 1400, height: 900 }], 1);
    write(doc, 300, 200);
    expectSameAsReopened(doc);
    const pages = doc.pages().length;
    write(doc, 300, doc.contentMaxY() + 1700);
    write(doc, 300, 1684 + 72 + 900 + 72 + 100);
    expect(doc.pages().length).toBeGreaterThan(pages);
    write(doc, 310, 250);
    expectSameAsReopened(doc);
  });
});
