/**
 * Yjs adapter for Kanban-board notes.
 *
 * A board lives in the note's Y.Doc as two `Y.Array`s of `Y.Map`s — one for
 * columns, one for cards — so field-level edits from different devices merge
 * cleanly (a title change on device A and a move on device B don't clobber each
 * other). This is the same at-rest + live-collab substrate every other note
 * kind uses: `KanbanNoteEditor` serialises the doc as `yrs_state` into etebase
 * and attaches the generic `CollabProvider` for real-time sync.
 *
 * Ordering is carried in an `order` field on each card/column rather than in the
 * `Y.Array` position. Reordering a shared `Y.Array` across a merge is fiddly and
 * churns the CRDT; a number in `order` (last-writer-wins on conflict, id as a
 * stable tiebreak) keeps writes to a single field and never reshuffles the
 * array. New items append; display order is decided at read time. A move gives
 * the moved item a number between its neighbours' and leaves theirs alone, so
 * two moves made apart both stand.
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
/** Cached Milkdown HTML refresh. It is persisted but excluded from undo. */
export const KANBAN_RENDER_ORIGIN = 'kanban-render';

const COLUMNS_KEY = 'kanban:columns';
const CARDS_KEY = 'kanban:cards';
const LABELS_KEY = 'kanban:labels';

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
  /** Sanitized cached rendering of `description` for card-list display. */
  descriptionHtml?: string;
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
  'descriptionHtml',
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

function readCard(map: Y.Map<unknown>, index: number): KanbanCardData | null {
  const id = map.get('id');
  if (typeof id !== 'string') return null;
  const rawDeadline = map.get('deadline');
  const deadline =
    typeof rawDeadline === 'string' ? new Date(rawDeadline) : undefined;
  const orderRaw = map.get('order');
  return {
    id,
    label: (map.get('label') as string) ?? '',
    column: (map.get('column') as string) ?? '',
    description: map.get('description') as string | undefined,
    descriptionHtml: map.get('descriptionHtml') as string | undefined,
    priority: map.get('priority') as number | undefined,
    progress: map.get('progress') as number | undefined,
    deadline:
      deadline && !Number.isNaN(deadline.getTime()) ? deadline : undefined,
    tags: map.get('tags') as string[] | undefined,
    users: map.get('users') as string[] | undefined,
    linkedNoteId: map.get('linkedNoteId') as string | undefined,
    order: typeof orderRaw === 'number' ? orderRaw : index
  };
}

function readColumn(
  map: Y.Map<unknown>,
  index: number
): KanbanColumnData | null {
  const id = map.get('id');
  if (typeof id !== 'string') return null;
  const orderRaw = map.get('order');
  return {
    id,
    label: (map.get('label') as string) ?? '',
    collapsed: (map.get('collapsed') as boolean | undefined) || undefined,
    order: typeof orderRaw === 'number' ? orderRaw : index
  };
}

function readLabel(map: Y.Map<unknown>, index: number): KanbanLabelData | null {
  const id = map.get('id');
  if (typeof id !== 'string') return null;
  const orderRaw = map.get('order');
  return {
    id,
    label: (map.get('label') as string) ?? '',
    color: map.get('color') as string | undefined,
    order: typeof orderRaw === 'number' ? orderRaw : index
  };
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
  const columns: KanbanColumnData[] = [];
  columnsArray(doc).forEach((map, i) => {
    const col = readColumn(map, i);
    if (col) columns.push(col);
  });
  const cards: KanbanCardData[] = [];
  cardsArray(doc).forEach((map, i) => {
    const card = readCard(map, i);
    if (card) cards.push(card);
  });
  const labels: KanbanLabelData[] = [];
  labelsArray(doc).forEach((map, i) => {
    const label = readLabel(map, i);
    if (label) labels.push(label);
  });
  columns.sort(byOrder);
  cards.sort(byOrder);
  labels.sort(byOrder);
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
  doc.transact(() => {
    reconcileColumns(doc, board.columns, prune);
    reconcileCards(doc, board.cards, prune);
    reconcileLabels(doc, board.labels ?? [], prune);
  }, origin);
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
  doc.transact(() => {
    const stored = indexById(arr).get(card.id);
    if (stored) setIfChanged(stored, 'column', card.column);
    else arr.push([newCard({ ...card, order: 0 })]);
    writeOrders(arr, orders);
  }, origin);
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
  doc.transact(() => writeOrders(columnsArray(doc), orders), origin);
}

/** Change the given fields of a card the board still has. */
export function updateCardInYDoc(
  doc: Y.Doc,
  id: string,
  fields: Partial<KanbanCardData>,
  origin: unknown = KANBAN_LOCAL_ORIGIN
): void {
  doc.transact(() => {
    const stored = indexById(cardsArray(doc)).get(id);
    if (!stored) return;
    for (const key of CARD_FIELDS)
      if (key in fields) setIfChanged(stored, key, fields[key]);
  }, origin);
}

/** Store the rendered descriptions of `cards`, and nothing else of them. */
export function writeDescriptionHtml(
  doc: Y.Doc,
  cards: Pick<KanbanCardData, 'id' | 'descriptionHtml'>[]
): void {
  doc.transact(() => {
    const stored = indexById(cardsArray(doc));
    for (const { id, descriptionHtml } of cards) {
      const map = stored.get(id);
      if (map) setIfChanged(map, 'descriptionHtml', descriptionHtml);
    }
  }, KANBAN_RENDER_ORIGIN);
}

/** Change the given fields of a list the board still has. */
export function updateColumnInYDoc(
  doc: Y.Doc,
  id: string,
  fields: Partial<Pick<KanbanColumnData, 'label' | 'collapsed'>>,
  origin: unknown = KANBAN_LOCAL_ORIGIN
): void {
  doc.transact(() => {
    const stored = indexById(columnsArray(doc)).get(id);
    if (!stored) return;
    for (const key of ['label', 'collapsed'] as const)
      if (key in fields) setIfChanged(stored, key, fields[key]);
  }, origin);
}

/** Remove a single card by id — the only way the live editor deletes a card. */
export function removeCardFromYDoc(
  doc: Y.Doc,
  id: string,
  origin: unknown = KANBAN_LOCAL_ORIGIN
): void {
  const arr = cardsArray(doc);
  doc.transact(() => {
    for (let i = arr.length - 1; i >= 0; i--) {
      if (arr.get(i).get('id') === id) {
        arr.delete(i, 1);
        break;
      }
    }
  }, origin);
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
  doc.transact(() => {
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
  }, origin);
}

/** Remove a board-local label definition by id. Card tag selections are left
 *  untouched; callers should only expose this for unused labels. */
export function removeLabelFromYDoc(
  doc: Y.Doc,
  id: string,
  origin: unknown = KANBAN_LOCAL_ORIGIN
): void {
  const arr = labelsArray(doc);
  doc.transact(() => {
    for (let i = arr.length - 1; i >= 0; i--) {
      if (arr.get(i).get('id') === id) {
        arr.delete(i, 1);
        break;
      }
    }
  }, origin);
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
      for (const key of CARD_FIELDS) setIfChanged(map, key, card[key]);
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

/** Seed a fresh doc with the default columns (no-op if it already has data). */
export function seedDefaultBoard(doc: Y.Doc): void {
  if (!isBoardEmpty(doc)) return;
  writeBoardToYDoc(
    doc,
    { columns: defaultColumns(), cards: [] },
    KANBAN_SEED_ORIGIN
  );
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
      origin === KANBAN_RESTORE_ORIGIN ||
      origin === KANBAN_RENDER_ORIGIN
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
