import { describe, expect, it } from 'vitest';
import * as Y from 'yjs';
import { InkDocument } from './document';
import {
  DEFAULT_PAGE,
  DEFAULT_PAGE_GAP,
  layoutForPages,
  pageRect,
  documentHeight,
  pageIndexAt
} from './page';
import {
  clipPoints,
  INK_PAGES,
  INK_PAGE_ORDER,
  INK_DELETED_PAGES,
  pageOffset
} from './page-document';
import { backgroundSignature } from './pdf-backgrounds';
import { readRecognizedText } from './page-document';
import { parsePageRange, migratePdfInk } from './pdf-import';
import { sharedInkAnnotations } from './pdf-annotations';

const pages = [
  { id: 'a', width: 200, height: 300 },
  {
    id: 'b',
    width: 400,
    height: 200,
    background: { assetId: 'asset_pdf', pageIndex: 4 }
  }
];
const stroke = {
  color: 0xff000000,
  width: 4,
  points: [
    { x: 120, y: 20, pressure: 0.4 },
    { x: 140, y: 60, pressure: 0.8 }
  ]
};

describe('explicit ink pages', () => {
  it('restores snapshot PDF annotations and form values alongside pages and handwriting', () => {
    const ink = new InkDocument(),
      snapshot = new InkDocument();
    snapshot.restorePages(pages);
    snapshot.addStrokes([stroke]);
    snapshot.doc
      .getMap('pdf_annotations')
      .set('restored', { type: 'comment', body: 'keep me' });
    snapshot.doc.getMap('pdf_form_values').set('name', 'Restored value');
    ink.doc.getMap('pdf_annotations').set('obsolete', { type: 'comment' });
    ink.doc.getMap('pdf_form_values').set('obsolete', 'remove me');
    try {
      ink.restoreSnapshot(snapshot);
      expect(ink.pages()).toEqual(snapshot.pages());
      expect([...ink.doc.getMap('pdf_annotations').entries()]).toEqual([
        ['restored', { type: 'comment', body: 'keep me' }]
      ]);
      expect([...ink.doc.getMap('pdf_form_values').entries()]).toEqual([
        ['name', 'Restored value']
      ]);
      expect(ink.visibleStrokes().map(({ points }) => points)).toEqual(
        snapshot.visibleStrokes().map(({ points }) => points)
      );
      expect(ink.undo).toHaveLength(0);
      expect(ink.redo).toHaveLength(0);
      const reopened = InkDocument.fromBytes(ink.encode());
      expect([...reopened.doc.getMap('pdf_form_values').entries()]).toEqual([
        ['name', 'Restored value']
      ]);
      reopened.doc.destroy();
    } finally {
      ink.doc.destroy();
      snapshot.doc.destroy();
    }
  });

  it('keeps a restored note when another device has it open', () => {
    const open: InkDocument[] = [];
    const device = (from?: InkDocument) => {
      const ink = from
        ? InkDocument.fromBytes(from.encode())
        : new InkDocument();
      open.push(ink);
      return ink;
    };
    const content = (ink: InkDocument) => {
      const read = device(ink);
      return {
        pages: read.pages(),
        strokes: read.visibleStrokes().map(({ points }) => points),
        annotations: read.doc.getMap('pdf_annotations').toJSON(),
        form: read.doc.getMap('pdf_form_values').toJSON()
      };
    };
    try {
      const mine = device();
      mine.restorePages(pages);
      mine.addStrokes([stroke]);
      mine.doc.getMap('pdf_annotations').set('note', { body: 'old' });
      mine.doc.getMap('pdf_form_values').set('name', 'old');
      const version = device(mine);
      const other = device(mine);
      let answers = 0;
      const connect = (from: InkDocument, to: InkDocument) =>
        from.doc.on(
          'update',
          (update: Uint8Array, _origin, _doc, { local }: Y.Transaction) => {
            if (!local) return;
            if (from === other) answers += 1;
            to.applyRemoteUpdate(update);
          }
        );
      connect(mine, other);
      connect(other, mine);

      other.clearAll();
      other.addStrokes([
        { ...stroke, points: stroke.points.map((p) => ({ ...p, x: p.x + 9 })) }
      ]);
      other.deletePage(pages[0].id);
      other.doc.getMap('pdf_annotations').set('note', { body: 'new' });
      other.doc.getMap('pdf_annotations').set('later', { body: 'new' });
      other.doc.getMap('pdf_form_values').delete('name');
      expect(content(mine)).toEqual(content(other));
      expect(content(mine)).not.toEqual(content(version));

      answers = 0;
      mine.restoreSnapshot(version);
      expect(content(mine)).toEqual(content(version));
      expect(content(other)).toEqual(content(version));
      expect(answers).toBe(0);
    } finally {
      for (const ink of open) ink.doc.destroy();
    }
  });

  it('drops recognized text when its page is deleted or loses its last stroke', () => {
    const ink = new InkDocument();
    const page = { width: 200, height: 300 };
    ink.restorePages([
      { id: 'a', ...page },
      { id: 'b', ...page },
      { id: 'c', ...page }
    ]);
    const onPage = (index: number) => ({
      ...stroke,
      points: stroke.points.map((p) => ({
        ...p,
        y: p.y + index * (page.height + DEFAULT_PAGE_GAP)
      }))
    });
    const [, b1, b2] = ink.addStrokes([onPage(0), onPage(1), onPage(1)]).value;
    const recognized = ink.doc.getMap('ink:handwriting');
    for (const id of ['a', 'b', 'c'])
      recognized.set(id, { text: id, signature: 's', plugin: 'p' });
    try {
      ink.deletePage('a');
      ink.deleteStrokes([b1]);
      expect([...recognized.keys()].sort()).toEqual(['b']);
      ink.deleteStrokes([b2]);
      expect(recognized.size).toBe(0);
    } finally {
      ink.doc.destroy();
    }
  });

  it('keeps recognized text when a history restore leaves its page written', () => {
    const ink = new InkDocument();
    ink.restorePages([{ id: 'a', width: 200, height: 300 }]);
    ink.addStrokes([stroke]);
    const snapshot = InkDocument.fromBytes(ink.encode());
    const recognized = ink.doc.getMap('ink:handwriting');
    recognized.set('a', { text: 'a', signature: 's', plugin: 'p' });
    try {
      ink.restoreSnapshot(snapshot);
      expect([...recognized.keys()]).toEqual(['a']);
    } finally {
      ink.doc.destroy();
      snapshot.doc.destroy();
    }
  });

  it('redos page reordering while preserving page-local strokes', () => {
    const ink = new InkDocument();
    try {
      ink.restorePages(pages);
      ink.addStrokes([stroke]);
      ink.movePage('a', 1);
      ink.undoLast();
      expect(ink.pages().map((p) => p.id)).toEqual(['a', 'b']);
      ink.redoLast();
      expect(ink.pages().map((p) => p.id)).toEqual(['b', 'a']);
      expect(ink.pageStrokes('a')).toHaveLength(1);
      expect(pageOffset(ink.pages(), 'unknown')).toBeNull();
    } finally {
      ink.doc.destroy();
    }
  });

  it('clips pen taps and disconnected out-of-page paths without adding false ink', () => {
    const point = { x: 20, y: 30, pressure: 0.5 };
    expect(clipPoints([point], [0, 0, 100, 100])).toEqual([[point]]);
    expect(clipPoints([{ ...point, x: -10 }], [0, 0, 100, 100])).toEqual([]);
    expect(
      clipPoints(
        [
          { ...point, x: -10 },
          { ...point, x: -10, y: 80 }
        ],
        [0, 0, 100, 100]
      )
    ).toEqual([]);
  });
  it('keeps appending a saved blank page when writing after manual page operations', () => {
    const ink = new InkDocument();
    ink.insertPages([{ id: 'manual-blank', ...DEFAULT_PAGE }]);
    const before = ink.pages();
    const last = before.at(-1)!;
    const rect = pageRect(ink.layout(), before.length - 1)!;
    ink.beginStroke();
    ink.pushPoint(rect[0] + 100, rect[1] + 100);
    const { update } = ink.endStroke();
    expect(update).not.toBeNull();
    expect(ink.pages()).toHaveLength(before.length + 1);
    expect(ink.pageStrokes(last.id)).toHaveLength(1);
    expect(ink.pageStrokes(ink.pages().at(-1)!.id)).toHaveLength(0);
    const reopened = InkDocument.fromBytes(ink.encode());
    expect(reopened.pages()).toEqual(ink.pages());
    const nextRect = pageRect(reopened.layout(), reopened.pages().length - 1)!;
    reopened.addStrokes([
      { ...stroke, points: [{ x: 100, y: nextRect[1] + 100, pressure: 1 }] }
    ]);
    expect(reopened.pages()).toHaveLength(before.length + 2);
  });

  it('does not append while drawing before the last page or on PDF backgrounds', () => {
    const ink = new InkDocument();
    ink.insertPages([{ id: 'manual-blank', ...DEFAULT_PAGE }]);
    const count = ink.pages().length;
    ink.addStrokes([stroke]);
    expect(ink.pages()).toHaveLength(count);
    const pdf = new InkDocument();
    pdf.restorePages([pages[1]]);
    pdf.addStrokes([stroke]);
    expect(pdf.pages()).toHaveLength(1);
  });

  it('merges simultaneous automatic appends into a single blank page', () => {
    const a = new InkDocument();
    a.restorePages([{ id: 'last', ...DEFAULT_PAGE }]);
    const b = InkDocument.fromBytes(a.encode());
    a.addStrokes([stroke]);
    b.addStrokes([stroke]);
    const aa = a.encode(),
      bb = b.encode();
    a.applyRemoteUpdate(bb);
    b.applyRemoteUpdate(aa);
    expect(a.pages()).toEqual(b.pages());
    expect(a.pages()).toHaveLength(2);
    expect(a.pageStrokes('last')).toHaveLength(2);
  });

  it('lays out differently sized pages with centered widths and actual heights', () => {
    const layout = layoutForPages(pages);
    expect(pageRect(layout, 0)).toEqual([100, 0, 300, 300]);
    expect(pageRect(layout, 1)).toEqual([0, 372, 400, 572]);
    expect(documentHeight(layout)).toBe(572);
    expect(pageIndexAt(layout, 90, 20)).toBeNull();
    expect(pageIndexAt(layout, 20, 380)).toBe(1);
    expect(pageIndexAt(layout, 20, 350)).toBeNull();
    expect(pageIndexAt(layout, 100, 0)).toBe(0);
    expect(pageIndexAt(layout, 300, 300)).toBe(0);
    expect(pageIndexAt(layout, 300, 300.001)).toBeNull();
    expect(pageIndexAt(layout, 0, 372)).toBe(1);
  });
  it('persists page-local strokes and keeps them attached through reorder, delete and undo', () => {
    const ink = new InkDocument();
    ink.restorePages(pages);
    ink.addStrokes([stroke]);
    expect(ink.pageStrokes('a')[0].points[0]).toEqual({
      x: 20,
      y: 20,
      pressure: expect.closeTo(0.4)
    });
    ink.movePage('a', 1);
    expect(ink.pageStrokes('a')[0].points[0].x).toBe(20);
    expect(ink.visibleStrokes()[0].points[0].y).toBe(292);
    ink.deletePage('a');
    expect(ink.visibleStrokes()).toHaveLength(0);
    ink.undoLast();
    expect(ink.pageStrokes('a')).toHaveLength(1);
    const reopened = InkDocument.fromBytes(ink.encode());
    expect(reopened.pages().map((p) => p.id)).toEqual(['b', 'a']);
    expect(reopened.pageStrokes('a')[0].points).toEqual(
      ink.pageStrokes('a')[0].points
    );
  });
  it('lists strokes per page before any page operation stores the page list', () => {
    const ink = new InkDocument();
    const second = DEFAULT_PAGE.height + DEFAULT_PAGE_GAP;
    ink.addStrokes([
      stroke,
      {
        ...stroke,
        points: stroke.points.map((p) => ({ ...p, y: p.y + second }))
      }
    ]);
    expect(ink.hasPages()).toBe(false);
    const [first, next] = ink.pages();
    expect(ink.pageStrokes(first.id).map((s) => s.points[0].y)).toEqual([20]);
    expect(ink.pageStrokes(next.id).map((s) => s.points[0].y)).toEqual([20]);
  });
  it('migrates legacy geometry and retains its appearance when importing pages', () => {
    const ink = new InkDocument();
    ink.addStrokes([stroke]);
    ink.insertPages(
      [
        {
          id: 'pdf',
          width: 1684,
          height: 1190,
          background: { assetId: 'asset_x', pageIndex: 0 }
        }
      ],
      0
    );
    const local = ink.pageStrokes('legacy-page-0')[0];
    expect(local.points).toEqual(
      stroke.points.map((p) => ({
        ...p,
        pressure: expect.closeTo(p.pressure)
      }))
    );
    ink.undoLast();
    expect(ink.pages()).toHaveLength(2);
    expect(ink.visibleStrokes()[0].points[0].x).toBe(120);
  });
  it('converges concurrent moves and deletion without duplicate pages or resurrection', () => {
    const a = new InkDocument();
    a.restorePages([...pages, { id: 'c', ...DEFAULT_PAGE }]);
    const b = InkDocument.fromBytes(a.encode());
    a.movePage('b', 0);
    b.deletePage('b');
    const aa = a.encode(),
      bb = b.encode();
    a.applyRemoteUpdate(bb);
    b.applyRemoteUpdate(aa);
    expect(a.pages()).toEqual(b.pages());
    expect(a.pages().map((p) => p.id)).not.toContain('b');
  });
  it('restores page backgrounds and strokes from history, including background-only pages', () => {
    const ink = new InkDocument();
    ink.restorePages(pages);
    ink.addStrokes([stroke]);
    const snapshot = InkDocument.fromBytes(ink.encode());
    ink.deletePage('b');
    ink.clearAll();
    ink.restoreSnapshot(snapshot);
    expect(ink.pages()).toEqual(pages);
    expect(ink.pageStrokes('a')).toHaveLength(1);
  });
  it('two-device legacy migration produces one logical page set', () => {
    const a = new InkDocument();
    a.addStrokes([stroke]);
    const b = InkDocument.fromBytes(a.encode());
    a.insertPages([{ id: 'new-a', ...DEFAULT_PAGE }]);
    b.insertPages([{ id: 'new-b', ...DEFAULT_PAGE }]);
    const aa = a.encode(),
      bb = b.encode();
    a.applyRemoteUpdate(bb);
    b.applyRemoteUpdate(aa);
    expect(a.pages()).toEqual(b.pages());
    expect(new Set(a.pages().map((p) => p.id)).size).toBe(4);
  });
  it.each([
    ['blank', pages.map(({ id }) => ({ id, ...DEFAULT_PAGE }))],
    ['imported', pages]
  ])('keeps the first of the %s pages two devices deleted', (_, list) => {
    const a = new InkDocument();
    a.restorePages(list);
    const b = InkDocument.fromBytes(a.encode());
    a.deletePage('a');
    b.deletePage('b');
    const both = a.encode();
    a.applyRemoteUpdate(b.encode());
    b.applyRemoteUpdate(both);
    expect(a.pages().map((page) => page.id)).toEqual(['a']);
    expect(b.pages()).toEqual(a.pages());

    // Each draws on it, and one gets another page.
    a.addStrokes([stroke]);
    b.addStrokes([stroke]);
    b.insertPages([{ id: 'new', ...DEFAULT_PAGE }]);
    a.applyRemoteUpdate(b.encode());
    b.applyRemoteUpdate(a.encode());
    expect(a.pageStrokes('a')).toHaveLength(2);
    expect(a.pages()).toEqual(b.pages());
  });
  it('keeps page metadata in independently mergeable roots', () => {
    const ink = new InkDocument();
    ink.restorePages(pages);
    expect(ink.doc.getMap(INK_PAGES).size).toBe(2);
    expect(ink.doc.getMap(INK_PAGE_ORDER).size).toBe(2);
    expect(ink.doc.getMap(INK_DELETED_PAGES).get('a')).toBe(false);
    expect(Y.encodeStateAsUpdate(ink.doc).length).toBeGreaterThan(0);
  });
});

it('clips legacy page crossings and interpolates pressure', () => {
  expect(
    clipPoints(
      [
        { x: 10, y: -10, pressure: 0.2 },
        { x: 10, y: 10, pressure: 0.8 }
      ],
      [0, 0, 100, 100]
    )[0][0]
  ).toEqual({ x: 10, y: 0, pressure: 0.5 });
});

it('rejects unknown future ink schemas instead of editing them as an empty note', () => {
  const doc = new Y.Doc();
  doc.getMap('ink:meta').set('schema', 99);
  expect(() => InkDocument.fromBytes(Y.encodeStateAsUpdate(doc))).toThrow(
    'newer app'
  );
});

it('splits legacy strokes crossing page boundaries without duplicating them on two-device migration', () => {
  const a = new InkDocument();
  a.addStrokes([
    {
      ...stroke,
      points: [
        { x: 100, y: 1670, pressure: 0.2 },
        { x: 100, y: 1780, pressure: 0.8 }
      ]
    }
  ]);
  const b = InkDocument.fromBytes(a.encode());
  a.insertPages([{ id: 'new-a', ...DEFAULT_PAGE }]);
  b.insertPages([{ id: 'new-b', ...DEFAULT_PAGE }]);
  const aa = a.encode(),
    bb = b.encode();
  a.applyRemoteUpdate(bb);
  b.applyRemoteUpdate(aa);
  expect(a.visibleStrokes()).toHaveLength(2);
  expect(a.visibleStrokes()).toEqual(b.visibleStrokes());
});

it('adapts horizontal shared strokes into nonzero PDF hit boxes with pressure intact', () => {
  const ink = new InkDocument();
  ink.restorePages([{ id: 'pdf-page-0', ...DEFAULT_PAGE }]);
  ink.addStrokes([
    {
      ...stroke,
      points: [
        { x: 10, y: 20, pressure: 0.25 },
        { x: 50, y: 20, pressure: 0.75 }
      ]
    }
  ]);
  const [annotation] = sharedInkAnnotations(ink.encode());
  expect(annotation.rects[0].width).toBeGreaterThan(0);
  expect(annotation.rects[0].height).toBeGreaterThan(0);
  expect(annotation.strokes![0].points[0]).toEqual({
    x: 5,
    y: 832,
    pressure: 0.25
  });
});

it('migrates legacy PDF strokes into editable shared ink once, preserving their fixed width', () => {
  const ink = new InkDocument();
  ink.restorePages([{ id: 'pdf-page-0', ...DEFAULT_PAGE }]);
  ink.doc.getMap('pdf_annotations').set('old', {
    id: 'old',
    type: 'ink',
    pageIndex: 0,
    opacity: 1,
    strokes: [
      {
        id: 's',
        color: '#112233',
        width: 2,
        points: [
          { x: 10, y: 20 },
          { x: 50, y: 40 }
        ]
      }
    ]
  });
  const peer = InkDocument.fromBytes(ink.encode());
  ink.transactLocalUpdate(() => migratePdfInk(ink));
  peer.transactLocalUpdate(() => migratePdfInk(peer));
  const before = ink.encode();
  ink.applyRemoteUpdate(peer.encode());
  peer.applyRemoteUpdate(before);
  expect(ink.visibleStrokes()).toHaveLength(1);
  expect(ink.visibleStrokes()).toEqual(peer.visibleStrokes());
  expect(ink.visibleStrokes()[0].width).toBe(4);
  expect(ink.visibleStrokes()[0].points[0]).toEqual({
    x: 20,
    y: 1644,
    pressure: 1
  });
  expect(ink.doc.getMap('pdf_annotations').size).toBe(0);
});
it('parses selected pages and rejects invalid ranges', () => {
  expect(parsePageRange('1, 3-5, 3', 5)).toEqual([0, 2, 3, 4]);
  for (const value of ['', '0', '6', '4-2', 'x'])
    expect(() => parsePageRange(value, 5)).toThrow();
});
it('signs only the ordered imported page instances and their text sources', () => {
  expect(backgroundSignature(pages)).toBe('[["b","asset_pdf",4]]');
  expect(backgroundSignature([...pages].reverse())).toBe(
    backgroundSignature(pages)
  );
  expect(backgroundSignature([pages[0]])).toBe('[]');
});
it('signs recognized text after backgrounds, as yrs_doc.rs does', () => {
  const doc = new Y.Doc();
  doc.getMap('ink:handwriting').set('a', {
    text: 'héllo',
    signature: '1:x',
    plugin: 'com.example.recognizer'
  });
  doc.getMap('ink:handwriting').set('gone', {
    text: 'old',
    signature: '1:y',
    plugin: 'com.example.recognizer'
  });
  doc.getMap('ink:deletedPages').set('gone', true);
  // `recognized_text_changes_the_search_signature_only_when_present` in
  // handwriting/tests.rs asserts the same string.
  expect(backgroundSignature([], readRecognizedText(doc))).toBe(
    '[["a","handwriting","kpl1s0"]]'
  );
  expect(backgroundSignature(pages, readRecognizedText(doc))).toBe(
    '[["b","asset_pdf",4],["a","handwriting","kpl1s0"]]'
  );
  // The one page left when all are marked as deleted keeps its text.
  doc.getMap('ink:pages').set('a', pages[0]);
  doc.getMap('ink:deletedPages').set('a', true);
  expect(readRecognizedText(doc)).toEqual([{ pageId: 'a', text: 'héllo' }]);
});
