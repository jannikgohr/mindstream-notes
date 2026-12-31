/**
 * Yjs adapter for Kanban-board notes.
 *
 * A board lives in the note's Y.Doc as `Y.Array`s of `Y.Map`s, one for
 * columns, one for cards, one for labels, so field-level edits from different
 * devices merge cleanly (a title change on device A and a move on device B
 * don't clobber each other). This is the same at-rest + live-collab substrate
 * every other note kind uses: `KanbanNoteEditor` serialises the doc as
 * `yrs_state` into etebase and attaches the generic `CollabProvider` for
 * real-time sync.
 *
 * Ordering is carried in an `order` field on each card/column rather than in the
 * `Y.Array` position. Reordering a shared `Y.Array` across a merge is fiddly and
 * churns the CRDT; a number in `order` (last-writer-wins on conflict, id as a
 * stable tiebreak) keeps writes to a single field and never reshuffles the
 * array. New items append; display order is decided at read time. A move gives
 * the moved item a number between its neighbours' and leaves theirs alone, so
 * two moves made apart both stand.
 *
 * Since version 3 (`note_schema::BOARD`) a card's map also holds, from the
 * first change on:
 * - `description:<hash>`, a `Y.Text` two devices can type in at once. The hash
 *   is of the plain `description`, which stays as it was, see {@link textKey}.
 * - `tag:<id>` and `user:<id>`, which add to the plain `tags` and `users` or
 *   take away from them, see {@link readSet}.
 *
 * Nothing of the older format is taken out, so boards of both versions merge,
 * and an older app can still show one. The first edit converts a board;
 * opening it writes nothing.
 *
 * Echo guard: every local write is tagged with {@link KANBAN_LOCAL_ORIGIN}. The
 * editor's `observeDeep` handler ignores transactions carrying that origin, so
 * mirroring a local widget action into the doc doesn't bounce straight back and
 * remount the board — only genuine remote updates rebuild the widget props.
 */

import * as Y from 'yjs';
import { tUi } from '$lib/settings/i18n.svelte';

/** Transaction origin stamped on writes the local widget makes. */
export const KANBAN_LOCAL_ORIGIN = 'kanban-local';
/** Transaction origin for the one-time default-board seed. */
export const KANBAN_SEED_ORIGIN = 'kanban-seed';
/** Transaction origin for a history-snapshot restore. */
export const KANBAN_RESTORE_ORIGIN = 'kanban-restore';

const COLUMNS_KEY = 'kanban:columns';
const CARDS_KEY = 'kanban:cards';
const LABELS_KEY = 'kanban:labels';
const META_KEY = 'kanban:meta';

/** The version of a board as this app writes it. */
export const BOARD_VERSION = 3;
/** In {@link META_KEY}, for whoever has the document but not the note's row. */
const VERSION_KEY = `v${BOARD_VERSION}`;

/** Lists whose entries merge one by one, and what the key of one starts with. */
const SETS = { tags: 'tag:', users: 'user:' } as const;
type SetField = keyof typeof SETS;

export interface KanbanColumnData {
  id: string;
  label: string;
  collapsed?: boolean;
  order: number;
}

export interface KanbanLabelData {
  id: string;
  label: string;
  color?: string;
  order: number;
}

/**
 * A card, in the plain shape the SVAR widget consumes. `deadline` is an ISO
 * string in the Y.Doc but is hydrated to a `Date` for the widget (see
 * {@link readBoardFromYDoc}); the widget hands it back as a `Date`, which
 * {@link writeBoardToYDoc} re-serialises.
 */
export interface KanbanCardData {
  id: string;
  label: string;
  column: string;
  description?: string;
  priority?: number;
  progress?: number;
  deadline?: Date;
  tags?: string[];
  users?: string[];
  /** Id of another note this card links to (wikilink-to-note). */
  linkedNoteId?: string;
  order: number;
}

export interface KanbanBoard {
  columns: KanbanColumnData[];
  cards: KanbanCardData[];
  labels?: KanbanLabelData[];
}

/** Card fields that round-trip through the Y.Map, minus `id`/`order`. */
const CARD_FIELDS = [
  'label',
  'column',
  'description',
  'priority',
  'progress',
  'deadline',
  'tags',
  'users',
  'linkedNoteId'
] as const;

function columnsArray(doc: Y.Doc): Y.Array<Y.Map<unknown>> {
  return doc.getArray<Y.Map<unknown>>(COLUMNS_KEY);
}

function cardsArray(doc: Y.Doc): Y.Array<Y.Map<unknown>> {
  return doc.getArray<Y.Map<unknown>>(CARDS_KEY);
}

function labelsArray(doc: Y.Doc): Y.Array<Y.Map<unknown>> {
  return doc.getArray<Y.Map<unknown>>(LABELS_KEY);
}

/** True when the doc has no board yet (freshly created / never opened). */
export function isBoardEmpty(doc: Y.Doc): boolean {
  return (
    columnsArray(doc).length === 0 &&
    cardsArray(doc).length === 0 &&
    labelsArray(doc).length === 0
  );
}

/** The columns a brand-new board starts with. */
export function defaultColumns(): KanbanColumnData[] {
  return [
    { id: 'todo', label: tUi('editor.kanban.defaultList.todo'), order: 0 },
    { id: 'doing', label: tUi('editor.kanban.defaultList.doing'), order: 1 },
    { id: 'done', label: tUi('editor.kanban.defaultList.done'), order: 2 }
  ];
}

function jsonEqual(a: unknown, b: unknown): boolean {
  return JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
}

/** Normalise a stored/widget field value for comparison + serialisation. */
function toStored(key: string, value: unknown): unknown {
  if (value == null || value === '') return undefined;
  if (key === 'deadline') {
    if (value instanceof Date) return value.toISOString();
    return typeof value === 'string' ? value : undefined;
  }
  return value;
}

/** Set `key` on `map` only when the stored value actually changes, so a
 *  no-op reconcile pass produces zero CRDT ops. Clears the key when the
 *  new value is empty. */
function setIfChanged(map: Y.Map<unknown>, key: string, next: unknown): void {
  const stored = toStored(key, next);
  const current = map.get(key);
  if (stored === undefined) {
    if (current !== undefined) map.delete(key);
    return;
  }
  if (!jsonEqual(current, stored)) map.set(key, stored);
}

/**
 * The stored entries of each id, in the order of the array. Usually one: but
 * two devices that open a new board before they sync both store its default
 * lists, and the merged board has each of them twice.
 */
function entriesById(
  arr: Y.Array<Y.Map<unknown>>
): Map<string, Y.Map<unknown>[]> {
  const out = new Map<string, Y.Map<unknown>[]>();
  arr.forEach((map) => {
    const id = map.get('id');
    if (typeof id !== 'string') return;
    const entries = out.get(id);
    if (entries) entries.push(map);
    else out.set(id, [map]);
  });
  return out;
}

/**
 * A client id made from `text`, above the 32 bits of those Yjs draws. Stored
 * documents depend on it: a change here makes a text started on two devices
 * show twice.
 */
function clientFor(text: string): number {
  let a = 0xdeadbeef;
  let b = 0x41c6ce57;
  for (const byte of new TextEncoder().encode(text)) {
    a = Math.imul(a ^ byte, 2654435761);
    b = Math.imul(b ^ byte, 1597334677);
  }
  a = Math.imul(a ^ (a >>> 16), 2246822507);
  a ^= Math.imul(b ^ (b >>> 13), 3266489909);
  b = Math.imul(b ^ (b >>> 16), 2246822507);
  b ^= Math.imul(a ^ (a >>> 13), 3266489909);
  return 2 ** 52 + (b & 0xfffff) * 2 ** 32 + (a >>> 0);
}

/**
 * Write what every device writes the same, under a client id made from `what`:
 * Yjs then takes the writes of two devices for one. They are only the same
 * when nothing was ever at that place (`unused`), since the bytes name what
 * was. `what` has to name the place and all that is written there.
 */
function writeAlike(
  doc: Y.Doc,
  what: string,
  unused: boolean,
  change: () => void
): void {
  doc.transact(() => {
    const own = doc.clientID;
    const shared = clientFor(what);
    if (unused && Y.getState(doc.store, shared) === 0) doc.clientID = shared;
    // Back before the observers run: what they write is not alike.
    try {
      change();
    } finally {
      doc.clientID = own;
    }
  }, KANBAN_SEED_ORIGIN);
}

const hashes = new WeakMap<object, string>();

/**
 * The key of a card's shared description: a hash of the plain one it was made
 * from. An app before version 3 only changes the plain one, and what it wrote
 * is then what the card says. Texts made from different plain ones never mix.
 */
function textKey(entry: Y.Map<unknown>): string {
  const item = entry._map.get('description');
  if (!item || item.deleted) return 'description:';
  let hash = hashes.get(item);
  if (hash === undefined) {
    const plain = entry.get('description');
    hash =
      typeof plain === 'string' && plain ? clientFor(plain).toString(36) : '';
    hashes.set(item, hash);
  }
  return `description:${hash}`;
}

/** Written by the first two changes of an entry's shared description, so that
 *  {@link rewritten} tells which of two entries has a changed one. */
const TEXT_CHANGED = 'description!';

function sharedDescription(entry: Y.Map<unknown>): Y.Text | undefined {
  const text = entry.get(textKey(entry));
  return text instanceof Y.Text ? text : undefined;
}

function entryDescription(entry: Y.Map<unknown>): string {
  const text = sharedDescription(entry);
  if (text) return text.toString();
  const plain = entry.get('description');
  return typeof plain === 'string' ? plain : '';
}

function readDescription(entries: Y.Map<unknown>[]): string {
  const latest = [...entries].reverse();
  const entry =
    latest.find(
      (map) => rewritten(map, 'description') || rewritten(map, TEXT_CHANGED)
    ) ??
    latest.find(sharedDescription) ??
    latest.find((map) => map._map.has('description'));
  return entry ? entryDescription(entry) : '';
}

/**
 * Give the cards whose description differs in `cards` a shared one. Never
 * inside a transaction that undo takes back: the text would go with it, and
 * with it what others typed there.
 */
function shareDescriptions(
  doc: Y.Doc,
  cards: Pick<KanbanCardData, 'id' | 'description'>[]
): void {
  const stored = indexById(cardsArray(doc));
  for (const card of cards) {
    const entry = stored.get(card.id);
    if (!entry) continue;
    const now = entryDescription(entry);
    if ((card.description ?? '') === now) continue;
    if (!sharedDescription(entry)) {
      const key = textKey(entry);
      const { client, clock } = entry._item!.id;
      writeAlike(doc, `${client} ${clock} ${key}`, !entry._map.has(key), () =>
        entry.set(key, new Y.Text(now))
      );
    }
    if (!rewritten(entry, TEXT_CHANGED))
      doc.transact(() => entry.set(TEXT_CHANGED, true), KANBAN_SEED_ORIGIN);
  }
}

/** What to replace in `now` to get `next`: all between what they share at
 *  either end. Null when they are the same. */
export function textChange(
  now: string,
  next: string
): { from: number; to: number; insert: string } | null {
  if (now === next) return null;
  const shorter = Math.min(now.length, next.length);
  let start = 0;
  while (start < shorter && now[start] === next[start]) start++;
  let end = 0;
  while (
    end < shorter - start &&
    now[now.length - 1 - end] === next[next.length - 1 - end]
  )
    end++;
  // Not through the middle of an emoji, which Yjs would store as two halves.
  const splits = (text: string, at: number) =>
    /^[\uD800-\uDBFF][\uDC00-\uDFFF]$/.test(text.slice(at - 1, at + 1));
  if (splits(now, start) || splits(next, start)) start--;
  if (splits(now, now.length - end) || splits(next, next.length - end)) end--;
  return {
    from: start,
    to: now.length - end,
    insert: next.slice(start, next.length - end)
  };
}

/**
 * What to replace in `now` to get `next`, at the places where `transaction`
 * changed a shared description. A cursor between two of them then stays.
 */
export function textChanges(
  transaction: Y.Transaction,
  now: string,
  next: string
): { from: number; to?: number; insert?: string }[] {
  for (const [type, events] of transaction.changedParentTypes) {
    if (!(type instanceof Y.Text)) continue;
    const changes = [];
    let result = '';
    let at = 0;
    for (const { retain = 0, delete: gone = 0, insert } of events[0].delta) {
      result += now.slice(at, at + retain);
      at += retain;
      if (gone) changes.push({ from: at, to: at + gone });
      at += gone;
      if (typeof insert !== 'string') continue;
      changes.push({ from: at, insert });
      result += insert;
    }
    if (at <= now.length && result + now.slice(at) === next) return changes;
  }
  // The card shows another text than before.
  return [textChange(now, next) ?? []].flat();
}

/**
 * A list as the plain one has it, with what the entries' own keys say on top:
 * a number adds the entry, in the order of the numbers, and `false` takes it
 * away.
 */
function readSet(
  entries: Y.Map<unknown>[],
  field: SetField
): string[] | undefined {
  const prefix = SETS[field];
  const plain = readField(entries, field) as string[] | undefined;
  const keys = new Set(
    entries.flatMap((entry) =>
      [...entry.keys()].filter((key) => key.startsWith(prefix))
    )
  );
  if (keys.size === 0) return plain;
  const added: [string, number][] = [];
  for (const key of keys) {
    const at = readField(entries, key);
    if (typeof at === 'number') added.push([key.slice(prefix.length), at]);
    // Undone in the entry that counts, as if it had never been set.
    else if (at === undefined) keys.delete(key);
  }
  added.sort(([a, i], [b, j]) => i - j || (a < b ? -1 : 1));
  return [
    ...(plain ?? []).filter((id) => !keys.has(prefix + id)),
    ...added.map(([id]) => id)
  ];
}

function writeSet(
  entry: Y.Map<unknown>,
  field: SetField,
  next: readonly string[]
): void {
  const now = readSet([entry], field) ?? [];
  const prefix = SETS[field];
  for (const id of now) if (!next.includes(id)) entry.set(prefix + id, false);
  let last = -1;
  for (const [key, at] of entry.entries())
    if (key.startsWith(prefix) && typeof at === 'number')
      last = Math.max(last, at);
  for (const id of new Set(next))
    if (!now.includes(id)) entry.set(prefix + id, ++last);
}

/** Write a field of a card the board has. */
function writeCardField(
  entry: Y.Map<unknown>,
  key: (typeof CARD_FIELDS)[number],
  value: unknown
): void {
  if (key === 'tags' || key === 'users')
    writeSet(entry, key, (value as string[] | undefined) ?? []);
  else if (key !== 'description') setIfChanged(entry, key, value);
  else {
    const change = textChange(
      entryDescription(entry),
      (value as string | undefined) ?? ''
    );
    const text = sharedDescription(entry);
    if (!change || !text) return;
    text.delete(change.from, change.to - change.from);
    text.insert(change.from, change.insert);
  }
}

/** Whether the document holds anything written at {@link BOARD_VERSION}. */
export function isConverted(doc: Y.Doc): boolean {
  return doc.getMap(META_KEY).has(VERSION_KEY);
}

function convert(doc: Y.Doc): void {
  if (isConverted(doc)) return;
  doc.transact(() => {
    doc.getMap(META_KEY).set(VERSION_KEY, true);
    // The rendered description older apps stored with each card.
    cardsArray(doc).forEach((card) => {
      if (card.has('descriptionHtml')) card.delete('descriptionHtml');
    });
  }, KANBAN_SEED_ORIGIN);
}

/** Call `wrote` when something comes in, from here or elsewhere, that only
 *  {@link BOARD_VERSION} has. */
export function observeConversion(doc: Y.Doc, wrote: () => void): void {
  doc.getMap(META_KEY).observe(wrote);
  cardsArray(doc).observeDeep((events) => {
    const own = events.some(
      ({ target, keys }) =>
        target instanceof Y.Text ||
        [...keys.keys()].some((key) => /[:!]/.test(key))
    );
    if (own) wrote();
  });
}

/** Whether a field was written again or cleared after its entry was made. */
function rewritten(entry: Y.Map<unknown>, key: string): boolean {
  const value = entry._map.get(key);
  return value !== undefined && (value.left !== null || value.deleted);
}

/**
 * The value of a field over all entries of an id. One that was changed since
 * its entry was made comes before one that was not, so a list renamed on
 * either device keeps its new name. Between two changed ones the entry later
 * in the array wins, which is the same one on every device.
 */
function readField(entries: Y.Map<unknown>[], key: string): unknown {
  if (entries.length === 1) return entries[0].get(key);
  const latest = [...entries].reverse();
  const entry =
    latest.find((map) => rewritten(map, key)) ??
    latest.find((map) => map._map.has(key));
  return entry?.get(key);
}

/**
 * Make one entry of those that share an id, with the values the board shows.
 * Runs before every edit and outside the undo history. Up to 0.5.2 the app
 * cannot open a board that has an id twice, so the first edit makes it usable
 * there again. The last entry is the one that stays: devices that know
 * different entries then never delete all of them between them.
 */
function mergeDuplicates(doc: Y.Doc): void {
  doc.transact(() => {
    for (const arr of [columnsArray(doc), cardsArray(doc), labelsArray(doc)]) {
      const extra = new Set<Y.Map<unknown>>();
      for (const entries of entriesById(arr).values()) {
        if (entries.length === 1) continue;
        const keys = new Set(entries.flatMap((map) => [...map._map.keys()]));
        const last = entries[entries.length - 1];
        for (const key of keys)
          if (!key.startsWith('description'))
            setIfChanged(last, key, readField(entries, key));
        const description = readDescription(entries);
        if (entryDescription(last) !== description) {
          // Alike on every device that does it: a change of the shared one
          // would be there once for each.
          last.set('description', description);
          if (sharedDescription(last)) last.delete(textKey(last));
        }
        for (const map of entries) if (map !== last) extra.add(map);
      }
      for (let i = arr.length - 1; extra.size > 0 && i >= 0; i--)
        if (extra.delete(arr.get(i))) arr.delete(i, 1);
    }
  }, KANBAN_SEED_ORIGIN);
}

/** Write an edit the user made. One that changes nothing, such as closing a
 *  card, converts nothing either. */
function edit(doc: Y.Doc, origin: unknown, change: () => void): void {
  mergeDuplicates(doc);
  const changed = doc.transact((transaction) => {
    change();
    return transaction.changed.size > 0;
  }, origin);
  if (changed) convert(doc);
}

function readCard(
  id: string,
  entries: Y.Map<unknown>[],
  index: number
): KanbanCardData {
  const get = (key: string) => readField(entries, key);
  const rawDeadline = get('deadline');
  const deadline =
    typeof rawDeadline === 'string' ? new Date(rawDeadline) : undefined;
  const orderRaw = get('order');
  return {
    id,
    label: (get('label') as string) ?? '',
    column: (get('column') as string) ?? '',
    description: readDescription(entries) || undefined,
    priority: get('priority') as number | undefined,
    progress: get('progress') as number | undefined,
    deadline:
      deadline && !Number.isNaN(deadline.getTime()) ? deadline : undefined,
    tags: readSet(entries, 'tags'),
    users: readSet(entries, 'users'),
    linkedNoteId: get('linkedNoteId') as string | undefined,
    order: typeof orderRaw === 'number' ? orderRaw : index
  };
}

function readColumn(
  id: string,
  entries: Y.Map<unknown>[],
  index: number
): KanbanColumnData {
  const get = (key: string) => readField(entries, key);
  const orderRaw = get('order');
  return {
    id,
    label: (get('label') as string) ?? '',
    collapsed: (get('collapsed') as boolean | undefined) || undefined,
    order: typeof orderRaw === 'number' ? orderRaw : index
  };
}

function readLabel(
  id: string,
  entries: Y.Map<unknown>[],
  index: number
): KanbanLabelData {
  const get = (key: string) => readField(entries, key);
  const orderRaw = get('order');
  return {
    id,
    label: (get('label') as string) ?? '',
    color: get('color') as string | undefined,
    order: typeof orderRaw === 'number' ? orderRaw : index
  };
}

/** The description of one card, for the field it is typed in. */
export function readCardDescription(doc: Y.Doc, id: string): string {
  const entries: Y.Map<unknown>[] = [];
  cardsArray(doc).forEach((map) => {
    if (map.get('id') === id) entries.push(map);
  });
  return readDescription(entries);
}

/** Each item of an array once, sorted. */
function readItems<T extends { order: number; id: string }>(
  arr: Y.Array<Y.Map<unknown>>,
  read: (id: string, entries: Y.Map<unknown>[], index: number) => T
): T[] {
  return [...entriesById(arr)]
    .map(([id, entries], i) => read(id, entries, i))
    .sort(byOrder);
}

/** The order the board shows its lists, cards and labels in. */
export function byOrder<T extends { order: number; id: string }>(
  a: T,
  b: T
): number {
  if (a.order !== b.order) return a.order - b.order;
  return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
}

/**
 * Materialise the board from the Y.Doc into the plain arrays the SVAR widget
 * consumes, sorted by `order`. A card whose list was deleted elsewhere is in
 * the first list here. The doc keeps the list it names until a user moves the
 * card, or every device that opens the board would write.
 */
export function readBoardFromYDoc(doc: Y.Doc): KanbanBoard {
  const columns = readItems(columnsArray(doc), readColumn);
  const cards = readItems(cardsArray(doc), readCard);
  const labels = readItems(labelsArray(doc), readLabel);
  const known = new Set(columns.map((column) => column.id));
  for (const card of cards)
    if (columns.length > 0 && !known.has(card.column))
      card.column = columns[0].id;
  return { columns, cards, labels };
}

function indexById(arr: Y.Array<Y.Map<unknown>>): Map<string, Y.Map<unknown>> {
  const out = new Map<string, Y.Map<unknown>>();
  arr.forEach((map) => {
    const id = map.get('id');
    if (typeof id === 'string') out.set(id, map);
  });
  return out;
}

/**
 * Reconcile the whole board into the Y.Doc: upsert changed fields on existing
 * items (matched by id), append new items, and rewrite `order`. When
 * `prune` is true (the default) it also DROPS doc items not present in `board`
 * — a full replace, used for the default-board seed, a history-snapshot
 * restore, and tests.
 *
 * The live editor must NOT prune: that deletes any card the passed board
 * omits, such as one that a sync has just brought. It writes what the user did
 * and nothing else, so a card only ever leaves the doc on a genuine user
 * delete ({@link removeCardFromYDoc}).
 */
export function writeBoardToYDoc(
  doc: Y.Doc,
  board: KanbanBoard,
  origin: unknown = KANBAN_LOCAL_ORIGIN,
  prune = true
): void {
  mergeDuplicates(doc);
  shareDescriptions(doc, board.cards);
  edit(doc, origin, () => {
    reconcileColumns(doc, board.columns, prune);
    reconcileCards(doc, board.cards, prune);
    reconcileLabels(doc, board.labels ?? [], prune);
  });
}

/** Additive board write: upsert the given columns, cards and labels, never
 *  delete. For adding single items; a whole board would undo what others did
 *  since it was read. */
export function upsertBoardIntoYDoc(
  doc: Y.Doc,
  board: KanbanBoard,
  origin: unknown = KANBAN_LOCAL_ORIGIN
): void {
  writeBoardToYDoc(doc, board, origin, false);
}

/**
 * Community-license undo/redo for the board. SVAR's built-in history is a PRO
 * feature, so the editor tracks our own Yjs writes instead. Only local widget
 * writes carry `KANBAN_LOCAL_ORIGIN`, which keeps remote sync merges and
 * history restores out of the user's undo stack.
 */
export function createKanbanUndoManager(doc: Y.Doc): Y.UndoManager {
  return new Y.UndoManager(
    [columnsArray(doc), cardsArray(doc), labelsArray(doc)],
    {
      trackedOrigins: new Set([KANBAN_LOCAL_ORIGIN]),
      captureTimeout: 0
    }
  );
}

/** Closer than this, two numbers count as having no room between them. */
const MIN_ORDER_GAP = 1e-6;

/**
 * The numbers to write so that `id` comes before `before`, or last when that
 * is null. `items` are the list it goes into, sorted. Only `id` gets one,
 * unless its new neighbours have no room between them: then as many of the
 * items after it as it takes get one too.
 */
function ordersToPlace(
  items: { id: string; order: number }[],
  id: string,
  before: string | null
): Map<string, number> {
  const at = items.findIndex((item) => item.id === id);
  if (at >= 0 && (items[at + 1]?.id ?? null) === before) return new Map();
  const others = items.filter((item) => item.id !== id);
  const found = others.findIndex((item) => item.id === before);
  const index = found < 0 ? others.length : found;
  const low = others[index - 1]?.order;
  const placed = [id];
  for (let end = index; ; end++) {
    const high = others[end]?.order;
    const step =
      low === undefined || high === undefined
        ? 1
        : (high - low) / (placed.length + 1);
    if (step >= MIN_ORDER_GAP) {
      const start = low ?? (high ?? placed.length) - placed.length - 1;
      return new Map(placed.map((item, i) => [item, start + step * (i + 1)]));
    }
    placed.push(others[end].id);
  }
}

function writeOrders(
  arr: Y.Array<Y.Map<unknown>>,
  orders: Map<string, number>
): void {
  const stored = indexById(arr);
  for (const [id, order] of orders) stored.get(id)?.set('order', order);
}

/** Put a card before the card `before` of its list, or last when that is null.
 *  A card the board does not have yet is added. */
export function placeCardInYDoc(
  doc: Y.Doc,
  card: Omit<KanbanCardData, 'order'>,
  before: string | null,
  origin: unknown = KANBAN_LOCAL_ORIGIN
): void {
  const arr = cardsArray(doc);
  const list = readBoardFromYDoc(doc).cards.filter(
    (other) => other.column === card.column
  );
  const orders = ordersToPlace(list, card.id, before);
  edit(doc, origin, () => {
    const stored = indexById(arr).get(card.id);
    if (stored) setIfChanged(stored, 'column', card.column);
    else arr.push([newCard({ ...card, order: 0 })]);
    writeOrders(arr, orders);
  });
}

/** Put a list before the list `before`, or last when that is null. */
export function moveColumnInYDoc(
  doc: Y.Doc,
  id: string,
  before: string | null,
  origin: unknown = KANBAN_LOCAL_ORIGIN
): void {
  const orders = ordersToPlace(readBoardFromYDoc(doc).columns, id, before);
  if (orders.size === 0) return;
  edit(doc, origin, () => writeOrders(columnsArray(doc), orders));
}

/** Change the given fields of a card the board still has. */
export function updateCardInYDoc(
  doc: Y.Doc,
  id: string,
  fields: Partial<KanbanCardData>,
  origin: unknown = KANBAN_LOCAL_ORIGIN
): void {
  mergeDuplicates(doc);
  if ('description' in fields)
    shareDescriptions(doc, [{ id, description: fields.description }]);
  edit(doc, origin, () => {
    const stored = indexById(cardsArray(doc)).get(id);
    if (!stored) return;
    for (const key of CARD_FIELDS)
      if (key in fields) writeCardField(stored, key, fields[key]);
  });
}

/** Change the given fields of a list the board still has. */
export function updateColumnInYDoc(
  doc: Y.Doc,
  id: string,
  fields: Partial<Pick<KanbanColumnData, 'label' | 'collapsed'>>,
  origin: unknown = KANBAN_LOCAL_ORIGIN
): void {
  edit(doc, origin, () => {
    const stored = indexById(columnsArray(doc)).get(id);
    if (!stored) return;
    for (const key of ['label', 'collapsed'] as const)
      if (key in fields) setIfChanged(stored, key, fields[key]);
  });
}

/** Remove a single card by id — the only way the live editor deletes a card. */
export function removeCardFromYDoc(
  doc: Y.Doc,
  id: string,
  origin: unknown = KANBAN_LOCAL_ORIGIN
): void {
  const arr = cardsArray(doc);
  edit(doc, origin, () => {
    for (let i = arr.length - 1; i >= 0; i--) {
      if (arr.get(i).get('id') === id) {
        arr.delete(i, 1);
        break;
      }
    }
  });
}

/**
 * Remove a column by id. SVAR has no delete-column action, so column removal is
 * driven by the app's own UI. `deleteCards` also drops every card the board
 * shows in that column; pass false to keep them.
 */
export function removeColumnFromYDoc(
  doc: Y.Doc,
  id: string,
  deleteCards: boolean,
  origin: unknown = KANBAN_LOCAL_ORIGIN
): void {
  const cols = columnsArray(doc);
  const cards = cardsArray(doc);
  const inColumn = new Set(
    readBoardFromYDoc(doc)
      .cards.filter((card) => card.column === id)
      .map((card) => card.id)
  );
  edit(doc, origin, () => {
    for (let i = cols.length - 1; i >= 0; i--) {
      if (cols.get(i).get('id') === id) {
        cols.delete(i, 1);
        break;
      }
    }
    if (deleteCards) {
      for (let i = cards.length - 1; i >= 0; i--) {
        if (inColumn.has(cards.get(i).get('id') as string)) cards.delete(i, 1);
      }
    }
  });
}

/** Remove a board-local label definition by id. Card tag selections are left
 *  untouched; callers should only expose this for unused labels. */
export function removeLabelFromYDoc(
  doc: Y.Doc,
  id: string,
  origin: unknown = KANBAN_LOCAL_ORIGIN
): void {
  const arr = labelsArray(doc);
  edit(doc, origin, () => {
    for (let i = arr.length - 1; i >= 0; i--) {
      if (arr.get(i).get('id') === id) {
        arr.delete(i, 1);
        break;
      }
    }
  });
}

function reconcileColumns(
  doc: Y.Doc,
  columns: KanbanColumnData[],
  prune: boolean
): void {
  const arr = columnsArray(doc);
  const existing = indexById(arr);
  const desiredIds = new Set(columns.map((c) => c.id));

  for (const col of columns) {
    const map = existing.get(col.id);
    if (map) {
      setIfChanged(map, 'label', col.label);
      setIfChanged(map, 'collapsed', col.collapsed);
      if (map.get('order') !== col.order) map.set('order', col.order);
    } else {
      const created = new Y.Map<unknown>();
      created.set('id', col.id);
      created.set('label', col.label);
      created.set('order', col.order);
      if (col.collapsed) created.set('collapsed', true);
      arr.push([created]);
    }
  }

  if (!prune) return;
  // Delete removed columns, walking back-to-front so indices stay valid.
  for (let i = arr.length - 1; i >= 0; i--) {
    const id = arr.get(i).get('id');
    if (typeof id === 'string' && !desiredIds.has(id)) arr.delete(i, 1);
  }
}

function newCard(card: KanbanCardData): Y.Map<unknown> {
  const created = new Y.Map<unknown>();
  created.set('id', card.id);
  created.set('order', card.order);
  for (const key of CARD_FIELDS) {
    const stored = toStored(key, card[key]);
    if (stored !== undefined) created.set(key, stored);
  }
  return created;
}

function reconcileCards(
  doc: Y.Doc,
  cards: KanbanCardData[],
  prune: boolean
): void {
  const arr = cardsArray(doc);
  const existing = indexById(arr);
  const desiredIds = new Set(cards.map((c) => c.id));

  for (const card of cards) {
    const map = existing.get(card.id);
    if (map) {
      for (const key of CARD_FIELDS) writeCardField(map, key, card[key]);
      if (map.get('order') !== card.order) map.set('order', card.order);
    } else {
      arr.push([newCard(card)]);
    }
  }

  if (!prune) return;
  for (let i = arr.length - 1; i >= 0; i--) {
    const id = arr.get(i).get('id');
    if (typeof id === 'string' && !desiredIds.has(id)) arr.delete(i, 1);
  }
}

function reconcileLabels(
  doc: Y.Doc,
  labels: KanbanLabelData[],
  prune: boolean
): void {
  const arr = labelsArray(doc);
  const existing = indexById(arr);
  const desiredIds = new Set(labels.map((label) => label.id));

  for (const label of labels) {
    const map = existing.get(label.id);
    if (map) {
      setIfChanged(map, 'label', label.label);
      setIfChanged(map, 'color', label.color);
      if (map.get('order') !== label.order) map.set('order', label.order);
    } else {
      const created = new Y.Map<unknown>();
      created.set('id', label.id);
      created.set('label', label.label);
      created.set('order', label.order);
      if (label.color) created.set('color', label.color);
      arr.push([created]);
    }
  }

  if (!prune) return;
  for (let i = arr.length - 1; i >= 0; i--) {
    const id = arr.get(i).get('id');
    if (typeof id === 'string' && !desiredIds.has(id)) arr.delete(i, 1);
  }
}

/**
 * Seed a fresh doc with the default columns (no-op if it already has data).
 * Two devices that open a new board apart make the same ones.
 */
export function seedDefaultBoard(doc: Y.Doc): void {
  if (!isBoardEmpty(doc)) return;
  const columns = defaultColumns();
  const unused = columnsArray(doc)._start === null;
  writeAlike(doc, JSON.stringify(columns), unused, () =>
    reconcileColumns(doc, columns, false)
  );
  convert(doc);
}

/**
 * Plaintext projection of the board (column + card titles and descriptions)
 * written into the note `body` on save, so full-text search and content-stats
 * — which index `body` for non-pdf kinds — find cards by their text.
 */
export function boardToPlainText(board: KanbanBoard): string {
  const colLabel = new Map(board.columns.map((c) => [c.id, c.label]));
  const labels = new Map((board.labels ?? []).map((l) => [l.id, l.label]));
  const lines: string[] = [];
  for (const col of [...board.columns].sort(byOrder)) {
    lines.push(`## ${col.label}`);
  }
  for (const card of [...board.cards].sort(byOrder)) {
    const where = colLabel.get(card.column);
    lines.push(where ? `- ${card.label} (${where})` : `- ${card.label}`);
    if (card.description) lines.push(card.description);
    if (card.tags?.length) {
      lines.push(card.tags.map((id) => labels.get(id) ?? id).join(' '));
    }
  }
  return lines.join('\n');
}

/**
 * True when every event in the batch came from a local/seed/restore write —
 * i.e. nothing to fold back into the widget. The editor uses this to skip
 * rebuilding widget props on its own edits.
 */
export function isLocalOnly(
  events: Y.YEvent<Y.AbstractType<unknown>>[]
): boolean {
  return events.every((event) => {
    const origin = event.transaction.origin;
    return (
      origin === KANBAN_LOCAL_ORIGIN ||
      origin === KANBAN_SEED_ORIGIN ||
      origin === KANBAN_RESTORE_ORIGIN
    );
  });
}

/**
 * Observe both board arrays; `handler` fires once per transaction. A single
 * transaction can touch both the columns and the cards array, which would
 * otherwise invoke each `observeDeep` separately — we de-duplicate on the
 * transaction identity so the handler runs once. All events in a transaction
 * share its origin, so passing the first array's events is enough for the
 * origin check the caller does via {@link isLocalOnly}.
 */
export function observeBoard(
  doc: Y.Doc,
  handler: (events: Y.YEvent<Y.AbstractType<unknown>>[]) => void
): () => void {
  let lastTransaction: Y.Transaction | null = null;
  const onEvents = (events: Y.YEvent<Y.AbstractType<unknown>>[]) => {
    const transaction = events[0]?.transaction ?? null;
    if (transaction && transaction === lastTransaction) return;
    lastTransaction = transaction;
    handler(events);
  };
  columnsArray(doc).observeDeep(onEvents);
  cardsArray(doc).observeDeep(onEvents);
  labelsArray(doc).observeDeep(onEvents);
  return () => {
    columnsArray(doc).unobserveDeep(onEvents);
    cardsArray(doc).unobserveDeep(onEvents);
    labelsArray(doc).unobserveDeep(onEvents);
  };
}
