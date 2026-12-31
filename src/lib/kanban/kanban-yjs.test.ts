import { describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';
import {
  KANBAN_LOCAL_ORIGIN,
  boardToPlainText,
  createKanbanUndoManager,
  defaultColumns,
  isBoardEmpty,
  isLocalOnly,
  moveColumnInYDoc,
  observeBoard,
  observeConversion,
  placeCardInYDoc,
  readBoardFromYDoc,
  removeCardFromYDoc,
  removeColumnFromYDoc,
  removeLabelFromYDoc,
  seedDefaultBoard,
  textChange,
  updateCardInYDoc,
  updateColumnInYDoc,
  upsertBoardIntoYDoc,
  writeBoardToYDoc,
  type KanbanBoard
} from './kanban-yjs';

function sampleBoard(): KanbanBoard {
  return {
    columns: [
      { id: 'todo', label: 'To Do', order: 0 },
      { id: 'done', label: 'Done', order: 1 }
    ],
    labels: [
      { id: 'blocked', label: 'Blocked', color: '#ef4444', order: 0 },
      { id: 'frontend', label: 'Frontend', color: '#3b82f6', order: 1 }
    ],
    cards: [
      {
        id: 'c1',
        label: 'First',
        column: 'todo',
        description: 'do the thing',
        priority: 2,
        tags: ['blocked'],
        users: ['alice'],
        deadline: new Date('2026-01-02T00:00:00.000Z'),
        order: 0
      },
      { id: 'c2', label: 'Second', column: 'done', order: 1 }
    ]
  };
}

describe('kanban-yjs round-trip', () => {
  it('writes a board and reads it back unchanged', () => {
    const doc = new Y.Doc();
    const board = sampleBoard();
    writeBoardToYDoc(doc, board);
    const read = readBoardFromYDoc(doc);

    expect(read.columns).toEqual(board.columns);
    expect(read.cards).toHaveLength(2);
    const c1 = read.cards.find((c) => c.id === 'c1')!;
    expect(c1.label).toBe('First');
    expect(c1.description).toBe('do the thing');
    expect(c1.priority).toBe(2);
    expect(c1.tags).toEqual(['blocked']);
    expect(c1.users).toEqual(['alice']);
    expect(read.labels).toEqual(board.labels);
    // Deadline serialises to ISO and hydrates back to an equal Date.
    expect(c1.deadline).toBeInstanceOf(Date);
    expect(c1.deadline?.toISOString()).toBe('2026-01-02T00:00:00.000Z');
  });

  it('sorts by order and tiebreaks by id', () => {
    const doc = new Y.Doc();
    writeBoardToYDoc(doc, {
      columns: [],
      cards: [
        { id: 'b', label: 'B', column: 'todo', order: 5 },
        { id: 'a', label: 'A', column: 'todo', order: 5 },
        { id: 'c', label: 'C', column: 'todo', order: 1 }
      ]
    });
    expect(readBoardFromYDoc(doc).cards.map((c) => c.id)).toEqual([
      'c',
      'a',
      'b'
    ]);
  });

  it('upserts changed fields, adds new cards and drops removed ones', () => {
    const doc = new Y.Doc();
    writeBoardToYDoc(doc, sampleBoard());
    writeBoardToYDoc(doc, {
      columns: [{ id: 'todo', label: 'Backlog', order: 0 }],
      labels: [{ id: 'urgent', label: 'Urgent', color: '#f59e0b', order: 0 }],
      cards: [
        { id: 'c1', label: 'First (edited)', column: 'todo', order: 0 },
        { id: 'c3', label: 'Third', column: 'todo', order: 1 }
      ]
    });
    const read = readBoardFromYDoc(doc);
    expect(read.columns).toEqual([{ id: 'todo', label: 'Backlog', order: 0 }]);
    expect(read.labels).toEqual([
      { id: 'urgent', label: 'Urgent', color: '#f59e0b', order: 0 }
    ]);
    expect(read.cards.map((c) => c.id)).toEqual(['c1', 'c3']);
    const c1 = read.cards.find((c) => c.id === 'c1')!;
    expect(c1.label).toBe('First (edited)');
    // Cleared field (description) is gone after the edit.
    expect(c1.description).toBeUndefined();
  });
});

describe('kanban-yjs additive live-editing (data-loss guard)', () => {
  it('upsert does NOT delete doc cards missing from a partial snapshot', () => {
    // The live editor's widget snapshot can be transiently incomplete (e.g.
    // right after a remote re-init). Upserting that partial view must never
    // drop the cards it happens to omit — that was the data-loss bug.
    const doc = new Y.Doc();
    writeBoardToYDoc(doc, sampleBoard()); // doc has c1, c2
    upsertBoardIntoYDoc(doc, {
      columns: [],
      cards: [{ id: 'c1', label: 'First (edited)', column: 'todo', order: 0 }]
    });
    const ids = readBoardFromYDoc(doc)
      .cards.map((c) => c.id)
      .sort();
    // c2 survives even though the snapshot omitted it.
    expect(ids).toEqual(['c1', 'c2']);
    expect(readBoardFromYDoc(doc).cards.find((c) => c.id === 'c1')?.label).toBe(
      'First (edited)'
    );
  });

  it('upsert adds a brand-new card without touching the rest', () => {
    const doc = new Y.Doc();
    writeBoardToYDoc(doc, sampleBoard());
    upsertBoardIntoYDoc(doc, {
      columns: [],
      cards: [{ id: 'c3', label: 'Third', column: 'todo', order: 2 }]
    });
    expect(
      readBoardFromYDoc(doc)
        .cards.map((c) => c.id)
        .sort()
    ).toEqual(['c1', 'c2', 'c3']);
    expect(readBoardFromYDoc(doc).labels).toEqual(sampleBoard().labels);
  });

  it('upsert adds labels without pruning existing labels', () => {
    const doc = new Y.Doc();
    writeBoardToYDoc(doc, sampleBoard());
    upsertBoardIntoYDoc(doc, {
      columns: [],
      cards: [],
      labels: [{ id: 'review', label: 'Review', color: '#22c55e', order: 2 }]
    });
    expect(readBoardFromYDoc(doc).labels?.map((label) => label.id)).toEqual([
      'blocked',
      'frontend',
      'review'
    ]);
  });

  it('removeLabelFromYDoc deletes only the label definition', () => {
    const doc = new Y.Doc();
    writeBoardToYDoc(doc, sampleBoard());
    removeLabelFromYDoc(doc, 'frontend');
    const read = readBoardFromYDoc(doc);
    expect(read.labels?.map((label) => label.id)).toEqual(['blocked']);
    expect(read.cards.find((card) => card.id === 'c1')?.tags).toEqual([
      'blocked'
    ]);
  });

  it('removeCardFromYDoc deletes exactly one card by id', () => {
    const doc = new Y.Doc();
    writeBoardToYDoc(doc, sampleBoard());
    removeCardFromYDoc(doc, 'c1');
    expect(readBoardFromYDoc(doc).cards.map((c) => c.id)).toEqual(['c2']);
    // Removing an unknown id is a harmless no-op.
    removeCardFromYDoc(doc, 'nope');
    expect(readBoardFromYDoc(doc).cards.map((c) => c.id)).toEqual(['c2']);
  });

  it('removeColumnFromYDoc drops the column and, opt-in, its cards', () => {
    const doc = new Y.Doc();
    writeBoardToYDoc(doc, sampleBoard()); // cols: todo, done; c1@todo, c2@done
    // Keep cards: only the column row goes; its card shows in the first list.
    removeColumnFromYDoc(doc, 'done', false);
    let read = readBoardFromYDoc(doc);
    expect(read.columns.map((c) => c.id)).toEqual(['todo']);
    expect(read.cards.map((c) => c.id).sort()).toEqual(['c1', 'c2']);

    // Delete cards too: the column and every card shown in it are removed.
    removeColumnFromYDoc(doc, 'todo', true);
    read = readBoardFromYDoc(doc);
    expect(read.columns).toEqual([]);
    expect(read.cards).toEqual([]);
  });
});

/** Two devices with the same list of cards, and a sync between them. */
function twoDevices(ids: string[]) {
  const one = new Y.Doc();
  upsertBoardIntoYDoc(one, {
    columns: defaultColumns(),
    cards: ids.map((id, order) => ({ id, label: id, column: 'todo', order }))
  });
  const two = new Y.Doc();
  Y.applyUpdate(two, Y.encodeStateAsUpdate(one));
  return {
    one,
    two,
    sync: () => {
      Y.applyUpdate(two, Y.encodeStateAsUpdate(one));
      Y.applyUpdate(one, Y.encodeStateAsUpdate(two));
    }
  };
}

const cardIds = (doc: Y.Doc) =>
  readBoardFromYDoc(doc)
    .cards.map((card) => card.id)
    .join(' ');

const place = (doc: Y.Doc, id: string, before: string | null) =>
  placeCardInYDoc(doc, { id, label: id, column: 'todo' }, before);

/** How many numbers `change` writes. */
function ordersWritten(doc: Y.Doc, change: () => void): number {
  let written = 0;
  const count = (events: Y.YEvent<Y.AbstractType<unknown>>[]) => {
    for (const event of events)
      if (event.changes.keys.has('order')) written += 1;
  };
  const stop = observeBoard(doc, count);
  change();
  stop();
  return written;
}

describe('kanban-yjs moves', () => {
  it('keeps two moves made apart', () => {
    const { one, two, sync } = twoDevices(['a', 'b', 'c', 'd']);
    place(one, 'd', 'a');
    place(two, 'a', null);
    moveColumnInYDoc(one, 'done', 'todo');
    moveColumnInYDoc(two, 'todo', null);
    sync();
    for (const doc of [one, two]) {
      expect(cardIds(doc)).toBe('d b c a');
      expect(readBoardFromYDoc(doc).columns.map((c) => c.id)).toEqual([
        'done',
        'doing',
        'todo'
      ]);
    }
  });

  it('writes nothing for a card that stays where it is', () => {
    const { one } = twoDevices(['a', 'b', 'c']);
    const update = vi.fn();
    one.on('update', update);
    place(one, 'b', 'c');
    place(one, 'c', null);
    expect(update).not.toHaveBeenCalled();
  });

  it('puts cards with the same number in one order everywhere', () => {
    const { one, two, sync } = twoDevices(['a', 'b', 'x', 'y']);
    place(one, 'y', 'b');
    place(two, 'x', 'b');
    sync();
    expect(cardIds(one)).toBe('a x y b');
    expect(cardIds(two)).toBe('a x y b');

    // No number fits between the two, so one of them gets a new one as well.
    expect(ordersWritten(one, () => place(one, 'b', 'y'))).toBe(2);
    sync();
    expect(cardIds(one)).toBe('a x b y');
    expect(cardIds(two)).toBe('a x b y');
  });

  it('keeps the order through many moves to the same place', () => {
    const { one } = twoDevices(['a', 'b', 'c', 'd', 'e']);
    let written = 0;
    for (let i = 0; i < 1000; i++) {
      const [moved, rest] = i % 2 ? ['b', 'c d e'] : ['c', 'b d e'];
      written += ordersWritten(one, () => place(one, moved, rest[0]));
      expect(cardIds(one)).toBe(`a ${moved} ${rest}`);
    }
    expect(written).toBeLessThan(1200);
  });
});

describe('kanban-yjs cards of a deleted list', () => {
  /** One device deletes 'doing' while the other moves the card 'b' into it. */
  function movedIntoDeleted() {
    const devices = twoDevices(['a', 'b', 'c']);
    removeColumnFromYDoc(devices.one, 'doing', true);
    placeCardInYDoc(
      devices.two,
      { id: 'b', label: 'b', column: 'doing' },
      null
    );
    devices.sync();
    return devices;
  }
  const lists = (doc: Y.Doc) =>
    readBoardFromYDoc(doc).cards.map((card) => `${card.id} ${card.column}`);
  const storedList = (doc: Y.Doc) =>
    doc.getArray<Y.Map<unknown>>('kanban:cards').get(1).get('column');

  it('shows them in the first list and stores nothing', () => {
    const { one, two } = movedIntoDeleted();
    for (const doc of [one, two]) {
      expect(lists(doc)).toEqual(['a todo', 'b todo', 'c todo']);
      expect(boardToPlainText(readBoardFromYDoc(doc))).toContain('- b (');
      expect(storedList(doc)).toBe('doing');
    }
  });

  it('stores the list a user moves them to', () => {
    const { one } = movedIntoDeleted();
    place(one, 'b', 'c');
    expect(storedList(one)).toBe('todo');
    expect(cardIds(one)).toBe('a b c');
  });

  it('deletes them with the list they are shown in', () => {
    const { one } = movedIntoDeleted();
    const undo = createKanbanUndoManager(one);
    removeColumnFromYDoc(one, 'todo', true);
    expect(cardIds(one)).toBe('');
    undo.undo();
    expect(lists(one)).toEqual(['a todo', 'b todo', 'c todo']);
  });
});

describe('kanban-yjs lists stored twice', () => {
  const columns = (doc: Y.Doc) =>
    readBoardFromYDoc(doc).columns.map((column) => column.label);
  const stored = (doc: Y.Doc, id: string) =>
    doc
      .getArray<Y.Map<unknown>>('kanban:columns')
      .toArray()
      .filter((column) => column.get('id') === id)
      .map((column) => column.get('label'));
  const updates = (doc: Y.Doc) => {
    const seen = vi.fn();
    doc.on('update', seen);
    return seen;
  };

  /** The default lists as an app before version 3 stores them. */
  const seedOldBoard = (doc: Y.Doc) =>
    upsertBoardIntoYDoc(doc, { columns: defaultColumns(), cards: [] });

  /** A new board that two devices open and change before they sync. */
  function openedApart(
    first: (doc: Y.Doc) => void,
    second: (doc: Y.Doc) => void = () => {}
  ) {
    const docs = [first, second].map((change, i) => {
      const doc = new Y.Doc();
      doc.clientID = i + 1;
      seedOldBoard(doc);
      change(doc);
      return doc;
    });
    const [one, two] = docs;
    const sync = () => {
      Y.applyUpdate(two, Y.encodeStateAsUpdate(one));
      Y.applyUpdate(one, Y.encodeStateAsUpdate(two));
    };
    sync();
    expect(stored(one, 'todo')).toHaveLength(2);
    return { one, two, docs, sync };
  }
  const rename = (doc: Y.Doc) =>
    updateColumnInYDoc(doc, 'todo', { label: 'Backlog' });
  const names = defaultColumns().map((column) => column.label);

  it('shows each once, with what was changed on either device', () => {
    for (const { docs } of [
      openedApart(rename, (doc) => {
        moveColumnInYDoc(doc, 'todo', null);
        updateColumnInYDoc(doc, 'doing', { collapsed: true });
      }),
      openedApart((doc) => {
        moveColumnInYDoc(doc, 'todo', null);
        updateColumnInYDoc(doc, 'doing', { collapsed: true });
      }, rename)
    ])
      for (const doc of docs) {
        const written = updates(doc);
        expect(columns(doc)).toEqual([names[1], names[2], 'Backlog']);
        expect(readBoardFromYDoc(doc).columns[0].collapsed).toBe(true);
        expect(written).not.toHaveBeenCalled();
      }
  });

  it('takes one of two names on both devices', () => {
    const { one, two } = openedApart(rename, (doc) =>
      updateColumnInYDoc(doc, 'todo', { label: 'Ideas' })
    );
    expect(columns(one)).toEqual(['Ideas', names[1], names[2]]);
    expect(columns(two)).toEqual(columns(one));
  });

  // Yjs merges a cleared value with the ones before it in a stored state.
  it('reads a cleared value the same from a stored state', () => {
    const { one } = openedApart((doc) => {
      updateColumnInYDoc(doc, 'todo', { collapsed: true });
      updateColumnInYDoc(doc, 'todo', { collapsed: undefined });
    });
    const loaded = new Y.Doc();
    Y.applyUpdate(loaded, Y.encodeStateAsUpdate(one));
    const [todo] = readBoardFromYDoc(one).columns;
    expect(todo.collapsed).toBeUndefined();
    expect(readBoardFromYDoc(loaded).columns[0]).toEqual(todo);
  });

  // Which value was changed is read from how Yjs keeps it, so that has to be
  // the same however a device got the board.
  it('shows the same after any order of updates and after a reload', () => {
    const collapse = (doc: Y.Doc, id: string, collapsed?: boolean) =>
      updateColumnInYDoc(doc, id, { collapsed });
    const recorded = (change: (doc: Y.Doc) => void) => {
      const made: Uint8Array[] = [];
      const record = (update: Uint8Array) => made.push(update);
      const run = (doc: Y.Doc) => {
        record(Y.encodeStateAsUpdate(doc));
        doc.on('update', record);
        change(doc);
        doc.off('update', record);
      };
      return { made, run };
    };
    const first = recorded((doc) => {
      rename(doc);
      updateColumnInYDoc(doc, 'todo', { label: 'Ideas' });
      collapse(doc, 'doing', true);
      collapse(doc, 'doing');
      collapse(doc, 'doing', true);
      collapse(doc, 'doing');
    });
    const second = recorded((doc) => {
      moveColumnInYDoc(doc, 'todo', null);
      collapse(doc, 'doing', true);
      updateColumnInYDoc(doc, 'done', { label: 'Shipped' });
    });
    openedApart(first.run, second.run);

    const reload = (doc: Y.Doc) => {
      const loaded = new Y.Doc();
      Y.applyUpdate(loaded, Y.encodeStateAsUpdate(doc));
      return loaded;
    };
    for (const updates of [
      [...first.made, ...second.made],
      [...second.made, ...first.made],
      [...first.made, ...second.made].reverse()
    ])
      for (const everyTime of [false, true]) {
        let doc = new Y.Doc();
        for (const update of updates) {
          Y.applyUpdate(doc, update);
          if (everyTime) doc = reload(doc);
        }
        for (const board of [doc, reload(doc)])
          expect(
            readBoardFromYDoc(board).columns.map((column) => [
              column.label,
              column.collapsed
            ])
          ).toEqual([
            [names[1], undefined],
            ['Shipped', undefined],
            ['Ideas', undefined]
          ]);
      }
  });

  it('renames, moves and deletes both', () => {
    const { one, two, sync } = openedApart(() => {});
    rename(one);
    moveColumnInYDoc(one, 'done', 'todo');
    removeColumnFromYDoc(one, 'doing', true);
    sync();
    for (const doc of [one, two])
      expect(columns(doc)).toEqual([names[2], 'Backlog']);
  });

  it('goes back to the name shown before when a rename is undone', () => {
    const { one } = openedApart(rename);
    const undo = createKanbanUndoManager(one);
    updateColumnInYDoc(one, 'todo', { label: 'Ideas' });
    undo.undo();
    expect(columns(one)[0]).toBe('Backlog');
  });

  // Up to 0.5.2 the app cannot open a board that has a list twice.
  it('stores each once with the next edit, also when both devices edit', () => {
    const { one, two, sync } = openedApart(rename);
    place(one, 'a', null);
    place(two, 'b', null);
    sync();
    for (const doc of [one, two]) {
      expect(stored(doc, 'todo')).toEqual(['Backlog']);
      expect(columns(doc)).toEqual(['Backlog', names[1], names[2]]);
      expect(cardIds(doc)).toBe('a b');
    }
  });

  it('keeps every list when each of three devices has seen two copies', () => {
    const seeds = [1, 2, 3].map((client) => {
      const doc = new Y.Doc();
      doc.clientID = client;
      seedOldBoard(doc);
      return Y.encodeStateAsUpdate(doc);
    });
    const devices = [
      [0, 1],
      [1, 2],
      [0, 2]
    ].map((seen, i) => {
      const doc = new Y.Doc();
      for (const seed of seen) Y.applyUpdate(doc, seeds[seed]);
      place(doc, `card ${i}`, null);
      return Y.encodeStateAsUpdate(doc);
    });
    const merged = new Y.Doc();
    for (const device of devices) Y.applyUpdate(merged, device);
    expect(columns(merged)).toEqual(names);
    expect(stored(merged, 'todo')).toHaveLength(1);
  });
});

describe('kanban-yjs single edits', () => {
  it('changes only the fields it is given, on what is still there', () => {
    const doc = new Y.Doc();
    writeBoardToYDoc(doc, sampleBoard());
    updateCardInYDoc(doc, 'c1', { label: 'Edited', description: '' });
    updateColumnInYDoc(doc, 'done', { collapsed: true });
    updateCardInYDoc(doc, 'gone', { label: 'Edited' });
    updateColumnInYDoc(doc, 'gone', { label: 'Edited' });

    const [c1, c2] = sampleBoard().cards;
    const [todo, done] = sampleBoard().columns;
    expect(readBoardFromYDoc(doc)).toEqual({
      ...sampleBoard(),
      columns: [todo, { ...done, collapsed: true }],
      cards: [{ ...c1, label: 'Edited', description: undefined }, c2]
    });
  });
});

/** A document with everything in `states`. */
function docOf(...states: Uint8Array[]): Y.Doc {
  const doc = new Y.Doc();
  for (const state of states) Y.applyUpdate(doc, state);
  return doc;
}
const stateOf = (doc: Y.Doc) => Y.encodeStateAsUpdate(doc);

function syncDocs(one: Y.Doc, two: Y.Doc) {
  Y.applyUpdate(two, stateOf(one));
  Y.applyUpdate(one, stateOf(two));
  expect(readBoardFromYDoc(one)).toEqual(readBoardFromYDoc(two));
  expect(readBoardFromYDoc(docOf(stateOf(one)))).toEqual(
    readBoardFromYDoc(one)
  );
}

const storedCard = (doc: Y.Doc) =>
  doc.getArray<Y.Map<unknown>>('kanban:cards').get(0);
const readCard = (doc: Y.Doc) => readBoardFromYDoc(doc).cards[0];

/** Copies of a board with one card, as an app before version 3 stores it.
 *  Such an app changes a card with `storedCard(doc).set(...)`. */
function oldBoard(description?: string): [Y.Doc, Y.Doc] {
  const doc = new Y.Doc();
  doc.transact(() => {
    const card = new Y.Map<unknown>();
    doc.getArray('kanban:cards').push([card]);
    for (const [key, value] of Object.entries({
      id: 'c1',
      label: 'First',
      column: 'todo',
      order: 0,
      tags: ['x', 'y'],
      users: ['ann'],
      ...(description ? { description, descriptionHtml: '<p>x</p>' } : {})
    }))
      card.set(key, value);
    const list = new Y.Map<unknown>();
    doc.getArray('kanban:columns').push([list]);
    list.set('id', 'todo');
    list.set('label', 'To Do');
    list.set('order', 0);
  });
  return [docOf(stateOf(doc)), docOf(stateOf(doc))];
}
const describeCard = (doc: Y.Doc, description: string) =>
  updateCardInYDoc(doc, 'c1', { description });

describe('kanban-yjs changes made apart to the same card', () => {
  it('keeps those of both, also when both convert the board', () => {
    const [one, two] = oldBoard('one two three');
    updateCardInYDoc(one, 'c1', {
      description: 'ONE one two three',
      tags: ['y', 'z'],
      users: ['ann', 'bob']
    });
    updateCardInYDoc(two, 'c1', {
      description: 'one two three FOUR',
      tags: ['x', 'y', 'w'],
      users: [],
      label: 'Named'
    });
    syncDocs(one, two);
    const card = readCard(one);
    expect(card).toMatchObject({
      description: 'ONE one two three FOUR',
      users: ['bob'],
      label: 'Named'
    });
    expect([...card.tags!].sort()).toEqual(['w', 'y', 'z']);
    expect(storedCard(one).has('descriptionHtml')).toBe(false);
  });

  it('takes what an older app wrote, and goes on from it', () => {
    const [one, two] = oldBoard('one');
    describeCard(one, 'one two');
    updateCardInYDoc(one, 'c1', { tags: ['y'] });
    storedCard(two).set('description', 'other');
    storedCard(two).set('tags', ['x', 'y', 'late']);
    syncDocs(one, two);
    expect(readCard(one)).toMatchObject({
      description: 'other',
      tags: ['y', 'late']
    });
    describeCard(one, 'an other');
    describeCard(two, 'other one');
    syncDocs(one, two);
    expect(readCard(one).description).toBe('an other one');
  });

  it('takes back only the own typing', () => {
    for (const start of ['', 'one']) {
      const [one, two] = oldBoard(start);
      const undo = createKanbanUndoManager(one);
      writeBoardToYDoc(one, {
        ...readBoardFromYDoc(one),
        cards: [{ ...readCard(one), description: `${start}!` }]
      });
      syncDocs(one, two);
      describeCard(two, `${start}!?`);
      syncDocs(one, two);
      undo.undo();
      syncDocs(one, two);
      expect(readCard(two).description).toBe(`${start}?`);
      undo.redo();
      expect(readCard(one).description).toBe(`${start}!?`);
    }
  });

  it('shows the changed description of a card two devices brought back', () => {
    for (const changed of [0, 1]) {
      const docs = oldBoard('one');
      describeCard(docs[0], 'one two');
      syncDocs(...docs);
      for (const doc of docs) {
        const undo = createKanbanUndoManager(doc);
        removeCardFromYDoc(doc, 'c1');
        undo.undo();
      }
      describeCard(docs[changed], 'one two three');
      updateCardInYDoc(docs[1 - changed], 'c1', { priority: 2 });
      syncDocs(...docs);
      expect(readCard(docs[0])).toMatchObject({
        description: 'one two three',
        priority: 2
      });
      // The next edit makes one card of the two.
      describeCard(docs[0], 'one two three four');
      syncDocs(...docs);
      expect(docs[0].getArray('kanban:cards')).toHaveLength(1);
      expect(readCard(docs[1])).toMatchObject({
        description: 'one two three four',
        priority: 2
      });
    }
  });

  it('shows a label the same before and after two cards become one', () => {
    const [one, two] = oldBoard();
    for (const doc of [one, two]) {
      const undo = createKanbanUndoManager(doc);
      removeCardFromYDoc(doc, 'c1');
      undo.undo();
      updateCardInYDoc(doc, 'c1', { tags: ['y'] });
      if (doc === one) undo.undo();
    }
    syncDocs(one, two);
    const { tags } = readCard(one);
    updateCardInYDoc(one, 'c1', { priority: 1 });
    expect(readCard(one).tags).toEqual(tags);
  });

  it('merges what others write while the shared description is made', () => {
    const docs = oldBoard('one');
    docs.forEach((doc, i) => {
      const card = storedCard(doc);
      card.observeDeep(() => {
        if (card.get('priority') !== i) card.set('priority', i);
      });
      describeCard(doc, `one ${i}`);
    });
    const states = docs.map(stateOf);
    expect(readCard(docOf(...states))).toEqual(
      readCard(docOf(...states.reverse()))
    );
  });
});

describe('kanban-yjs parts every device writes alike', () => {
  const alike = (doc: Y.Doc) =>
    [...doc.store.clients.keys()].filter((client) => client >= 2 ** 52);

  it('stores the default lists of two devices once', () => {
    const [one, two] = [new Y.Doc(), new Y.Doc()];
    seedDefaultBoard(one);
    seedDefaultBoard(two);
    updateColumnInYDoc(one, 'todo', { label: 'Mine' });
    moveColumnInYDoc(two, 'done', 'todo');
    syncDocs(one, two);
    expect(one.getArray('kanban:columns')).toHaveLength(3);
    const [, doing, done] = defaultColumns();
    expect(readBoardFromYDoc(one).columns.map((list) => list.label)).toEqual([
      done.label,
      'Mine',
      doing.label
    ]);
  });

  // The same id with other bytes would leave two devices apart for good.
  it('writes default lists under its own id where lists were before', () => {
    const [one, two] = oldBoard();
    for (const doc of [one, two]) removeColumnFromYDoc(doc, 'todo', true);
    describeCard(one, 'gone');
    for (const doc of [one, two]) {
      seedDefaultBoard(doc);
      expect(alike(doc)).toEqual([]);
    }
    syncDocs(one, two);
    expect(readBoardFromYDoc(one).columns).toEqual(defaultColumns());
  });

  it('writes a description under its own id where one was before', () => {
    const [one, two] = oldBoard();
    for (const doc of [one, two]) {
      storedCard(doc).set('description:', 'used');
      storedCard(doc).delete('description:');
      describeCard(doc, 'new');
      expect(alike(doc)).toEqual([]);
    }
    syncDocs(one, two);
    expect(readCard(one).description).toBe('new');
  });

  // Boards are stored with these bytes. Other bytes under the same id split
  // devices for good. A field new lists get has to be in the JSON their id is
  // made from: written beside it, it changes the bytes and not the id.
  it('writes these bytes', () => {
    const lists = new Y.Doc();
    lists.clientID = 7;
    seedDefaultBoard(lists);
    const text = new Y.Doc();
    text.clientID = 7;
    text.transact(() => {
      const card = new Y.Map<unknown>();
      text.getArray('kanban:cards').push([card]);
      card.set('id', 'c1');
      card.set('description', 'a\u00e9\u{1f389}');
    });
    const before = Y.encodeStateVector(text);
    describeCard(text, 'a');
    const hex = (bytes: Uint8Array) => Buffer.from(bytes).toString('hex');
    expect({
      lists: alike(lists),
      listBytes: hex(stateOf(lists)),
      text: alike(text),
      textBytes: hex(Y.encodeStateAsUpdate(text, before))
    }).toMatchInlineSnapshot(`
      {
        "listBytes": "020cb59985c9dcbefa090007010e6b616e62616e3a636f6c756d6e73012800b59985c9dcbefa0900026964017704746f646f2800b59985c9dcbefa0900056c6162656c017705546f20446f2800b59985c9dcbefa0900056f72646572017d0087b59985c9dcbefa0900012800b59985c9dcbefa0904026964017705646f696e672800b59985c9dcbefa0904056c6162656c01770b496e2050726f67726573732800b59985c9dcbefa0904056f72646572017d0187b59985c9dcbefa0904012800b59985c9dcbefa0908026964017704646f6e652800b59985c9dcbefa0908056c6162656c017704446f6e652800b59985c9dcbefa0908056f72646572017d0201070028010b6b616e62616e3a6d657461027633017800",
        "lists": [
          5605266408164533,
        ],
        "text": [
          8559052382639210,
        ],
        "textBytes": "0203eaa886e79a8d9a0f0027000700176465736372697074696f6e3a32616f66346c3876367774020400eaa886e79a8d9a0f00016181eaa886e79a8d9a0f0103020703280007000c6465736372697074696f6e21017828010b6b616e62616e3a6d657461027633017801eaa886e79a8d9a0f010203",
      }
    `);
  });
});

describe('observeConversion', () => {
  it('stays quiet for an edit that changes nothing', () => {
    const [doc] = oldBoard('one');
    const before = Y.encodeStateAsUpdate(doc);
    const [card] = readBoardFromYDoc(doc).cards;
    updateCardInYDoc(doc, card.id, card);
    updateCardInYDoc(doc, 'gone', { label: 'x', description: 'x' });
    removeCardFromYDoc(doc, 'gone');
    writeBoardToYDoc(doc, readBoardFromYDoc(doc));
    expect(Y.encodeStateAsUpdate(doc)).toEqual(before);
  });

  it('tells of what only this version writes, from here or elsewhere', () => {
    const [one, two] = oldBoard('one');
    const wrote = vi.fn();
    observeConversion(one, wrote);
    storedCard(two).set('priority', 1);
    syncDocs(one, two);
    expect(wrote).not.toHaveBeenCalled();
    describeCard(two, 'one two');
    syncDocs(one, two);
    expect(wrote).toHaveBeenCalled();
    wrote.mockClear();
    updateCardInYDoc(two, 'c1', { tags: [] });
    syncDocs(one, two);
    expect(wrote).toHaveBeenCalled();
  });
});

it.each([
  ['one', 'one', null],
  ['', 'a', { from: 0, to: 0, insert: 'a' }],
  ['aaa', 'aa', { from: 2, to: 3, insert: '' }],
  ['one two', 'one 2 two', { from: 4, to: 4, insert: '2 ' }],
  // Two emoji that share their first or their second half.
  ['a\u{1f389}b', 'a\u{1f388}b', { from: 1, to: 3, insert: '\u{1f388}' }],
  ['a\u{1f389}b', 'a\u{1f789}b', { from: 1, to: 3, insert: '\u{1f789}' }]
])('textChange from %j to %j', (now, next, change) => {
  expect(textChange(now, next)).toEqual(change);
});

describe('kanban-yjs seeding', () => {
  it('seeds default columns into an empty doc only', () => {
    const doc = new Y.Doc();
    expect(isBoardEmpty(doc)).toBe(true);
    seedDefaultBoard(doc);
    expect(readBoardFromYDoc(doc).columns).toEqual(defaultColumns());

    // Second seed is a no-op — doesn't duplicate or reset.
    writeBoardToYDoc(doc, {
      ...readBoardFromYDoc(doc),
      cards: [{ id: 'x', label: 'X', column: 'todo', order: 0 }]
    });
    seedDefaultBoard(doc);
    expect(readBoardFromYDoc(doc).cards).toHaveLength(1);
  });
});

describe('kanban-yjs plaintext projection', () => {
  it('indexes card label names instead of only label ids', () => {
    const text = boardToPlainText(sampleBoard());
    expect(text).toContain('Blocked');
  });
});

describe('kanban-yjs community undo manager', () => {
  it('undoes and redoes local card and column edits', () => {
    const doc = new Y.Doc();
    writeBoardToYDoc(doc, sampleBoard());
    const undoManager = createKanbanUndoManager(doc);

    upsertBoardIntoYDoc(doc, {
      columns: [
        { id: 'done', label: 'Done', order: 0 },
        { id: 'todo', label: 'To Do', order: 1 }
      ],
      labels: [{ id: 'review', label: 'Review', color: '#22c55e', order: 2 }],
      cards: [{ id: 'c1', label: 'First edited', column: 'done', order: 0 }]
    });

    expect(undoManager.undoStack).toHaveLength(1);
    expect(readBoardFromYDoc(doc).columns.map((c) => c.id)).toEqual([
      'done',
      'todo'
    ]);
    expect(
      readBoardFromYDoc(doc).cards.find((c) => c.id === 'c1')
    ).toMatchObject({
      label: 'First edited',
      column: 'done'
    });
    expect(readBoardFromYDoc(doc).labels?.map((label) => label.id)).toContain(
      'review'
    );

    undoManager.undo();
    expect(readBoardFromYDoc(doc).columns.map((c) => c.id)).toEqual([
      'todo',
      'done'
    ]);
    expect(
      readBoardFromYDoc(doc).cards.find((c) => c.id === 'c1')
    ).toMatchObject({
      label: 'First',
      column: 'todo'
    });
    expect(
      readBoardFromYDoc(doc).labels?.map((label) => label.id)
    ).not.toContain('review');

    undoManager.redo();
    expect(readBoardFromYDoc(doc).columns.map((c) => c.id)).toEqual([
      'done',
      'todo'
    ]);
    expect(
      readBoardFromYDoc(doc).cards.find((c) => c.id === 'c1')
    ).toMatchObject({
      label: 'First edited',
      column: 'done'
    });
    expect(readBoardFromYDoc(doc).labels?.map((label) => label.id)).toContain(
      'review'
    );

    undoManager.destroy();
  });

  it('ignores remote-origin writes', () => {
    const doc = new Y.Doc();
    writeBoardToYDoc(doc, sampleBoard());
    const undoManager = createKanbanUndoManager(doc);

    writeBoardToYDoc(
      doc,
      {
        ...sampleBoard(),
        columns: [{ id: 'remote', label: 'Remote', order: 0 }]
      },
      'remote'
    );

    expect(undoManager.undoStack).toHaveLength(0);
    undoManager.destroy();
  });
});

describe('kanban-yjs echo guard', () => {
  it('flags local/seed writes and not cross-doc updates', () => {
    const doc = new Y.Doc();
    const events: Y.YEvent<Y.AbstractType<unknown>>[][] = [];
    const stop = observeBoard(doc, (e) => events.push(e));

    // Local write → observer sees only local-origin events.
    writeBoardToYDoc(doc, sampleBoard(), KANBAN_LOCAL_ORIGIN);
    expect(events).toHaveLength(1);
    expect(isLocalOnly(events[0])).toBe(true);

    // A remote update applied from a peer doc is NOT local-only, so the editor
    // would rebuild the widget props off it.
    const peer = new Y.Doc();
    writeBoardToYDoc(peer, {
      columns: [],
      cards: [{ id: 'remote', label: 'Remote', column: 'todo', order: 0 }]
    });
    Y.applyUpdate(doc, Y.encodeStateAsUpdate(peer));
    expect(events).toHaveLength(2);
    expect(isLocalOnly(events[1])).toBe(false);

    stop();
  });

  it('a controlled editor would not duplicate a card on remote merge', () => {
    // Simulate the editor: local doc owns a card; a peer adds another; merge.
    const local = new Y.Doc();
    writeBoardToYDoc(local, {
      columns: defaultColumns(),
      cards: [{ id: 'c1', label: 'Local', column: 'todo', order: 0 }]
    });
    const peer = new Y.Doc();
    Y.applyUpdate(peer, Y.encodeStateAsUpdate(local));
    writeBoardToYDoc(peer, {
      ...readBoardFromYDoc(peer),
      cards: [
        ...readBoardFromYDoc(peer).cards,
        { id: 'c2', label: 'Peer', column: 'doing', order: 1 }
      ]
    });
    // Bidirectional merge — the CRDT converges without duplicating c1.
    Y.applyUpdate(local, Y.encodeStateAsUpdate(peer));
    Y.applyUpdate(peer, Y.encodeStateAsUpdate(local));
    const ids = readBoardFromYDoc(local)
      .cards.map((c) => c.id)
      .sort();
    expect(ids).toEqual(['c1', 'c2']);
  });
});

describe('boardToPlainText', () => {
  it('projects column and card text for search indexing', () => {
    const text = boardToPlainText(sampleBoard());
    expect(text).toContain('## To Do');
    expect(text).toContain('## Done');
    expect(text).toContain('First (To Do)');
    expect(text).toContain('do the thing');
    expect(text).toContain('Second (Done)');
  });

  it('projects cards without known columns and falls back to tag ids', () => {
    const text = boardToPlainText({
      columns: [],
      labels: [],
      cards: [
        {
          id: 'orphan',
          label: 'Orphaned',
          column: 'missing',
          tags: ['raw-tag'],
          order: 0
        }
      ]
    });

    expect(text).toContain('- Orphaned');
    expect(text).not.toContain('(missing)');
    expect(text).toContain('raw-tag');
  });
});

describe('kanban-yjs no-op writes', () => {
  it('does not emit a transaction when nothing changes', () => {
    const doc = new Y.Doc();
    writeBoardToYDoc(doc, sampleBoard());
    const observer = vi.fn();
    const stop = observeBoard(doc, observer);
    // Writing the identical board again should produce zero CRDT ops.
    writeBoardToYDoc(doc, readBoardFromYDoc(doc));
    expect(observer).not.toHaveBeenCalled();
    stop();
  });
});
