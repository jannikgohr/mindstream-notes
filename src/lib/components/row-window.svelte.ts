/**
 * Draws the rows of a long list that are in view, one screen above and below
 * them, and an empty box for every run of rows left out. The scroll height
 * stays what it would be with every row drawn.
 *
 * Every row has to have the height of the first one, which is always drawn
 * and measured. Rows carry their key in `data-row`. In a grid the same goes
 * for its lines of `columns` rows each; a list is a grid of one column.
 */

import { tick, untrack } from 'svelte';
import type { TreeNode } from '$lib/api';
import { nodeKey, type SelectionKey } from './file-explorer-helpers';

/** The rows a list shows, in order, a folder's contents right after it. */
export interface RowList<Key extends string = SelectionKey> {
  keys: Key[];
  /** For each row, the index after the last row inside it. */
  ends: number[];
  indexOf: Map<string, number>;
}

export interface RowGap {
  kind: 'gap';
  id: string;
  height: number;
}

export function rowList(
  nodes: readonly TreeNode[],
  open: Readonly<Record<string, boolean>> = {}
): RowList {
  const list: RowList = { keys: [], ends: [], indexOf: new Map() };
  const walk = (level: readonly TreeNode[]) => {
    for (const node of level) {
      const index = list.keys.length;
      const key = nodeKey(node) as SelectionKey;
      list.keys.push(key);
      list.indexOf.set(key, index);
      if (node.kind === 'folder' && open[node.id]) walk(node.children);
      list.ends[index] = list.keys.length;
    }
  };
  walk(nodes);
  return list;
}

export const drawnKey = (item: TreeNode | RowGap) =>
  item.kind === 'gap' ? `gap:${item.id}` : nodeKey(item);

/** The window moves this many lines at a time. */
const STEP = 8;

/** Where a list was scrolled to. */
export interface ListPlace {
  view: string;
  scrollTop: number;
  /** The rows in view. None at the very top, above the first row. */
  keys: string[];
  /** How much of the first line in view was above the edge. */
  offset: number;
}

interface Options {
  scroller: () => HTMLElement | null;
  rows: () => RowList<string>;
  /** What the list shows and in which order. While it stays the same, rows
   *  that come and go above the view do not move what is in view. */
  view: () => string;
  /** Rows to draw wherever they are: removing one would lose its focus, its
   *  input or its drag. */
  keep?: () => (string | null | undefined)[];
  /** Opens each list at the place kept for it, or at its top. */
  places?: {
    kept: Map<string, ListPlace>;
    /** The list shown, as its key in `kept`. */
    list: () => string;
    /** A row that may have moved on its own, so its place says nothing. */
    ignore?: () => string | null;
  };
}

export function rowWindow({ scroller, rows, view, keep, places }: Options) {
  let columns = $state(1);
  // From the top of one line to the top of the next.
  let pitch = $state(28);
  let lineGap = $state(0);
  let inView = $state(Math.ceil(window.innerHeight / 28));
  let focused = $state<string | null>(null);
  const lineOf = (index: number) => Math.floor(index / columns);
  // The line at the top edge, as last measured, and its first row. No key: at
  // the very top.
  let edge = $state.raw<{
    line: number;
    key?: string;
    view: string;
    scrollTop: number;
  }>({ line: 0, view: '', scrollTop: 0 });

  // The list at its place. Another one is shown until it is brought there.
  let placed: string | null = null;

  const top = $derived.by(() => {
    if (edge.key === undefined || edge.view !== view()) return edge.line;
    const index = rows().indexOf.get(edge.key);
    return index === undefined ? edge.line : lineOf(index);
  });
  // A list that got shorter is scrolled past its end until the browser says so.
  const first = $derived(
    Math.min(top, lineOf(rows().keys.length - 1) + 1 - inView)
  );
  const from = $derived(Math.floor((first - inView) / STEP) * STEP);
  const to = $derived(Math.ceil((first + 2 * inView) / STEP) * STEP);

  // Tab enters the list at its first or last row and leaves a row for the
  // ones next to it.
  const kept = $derived.by(() => {
    const { keys, indexOf } = rows();
    const out = [0, keys.length - 1];
    for (const key of keep?.() ?? []) {
      const index = key ? indexOf.get(key) : undefined;
      if (index !== undefined) out.push(index);
    }
    const focus = focused ? indexOf.get(focused) : undefined;
    if (focus !== undefined) out.push(focus - 1, focus, focus + 1);
    return out.map(lineOf);
  });

  function measure() {
    const el = scroller();
    const row = el?.querySelector('[data-row]');
    const box = row?.getBoundingClientRect();
    // A hidden list has no heights and does not scroll. It settles once it
    // shows again.
    if (!el || !row || !box?.height) return;
    const style = getComputedStyle(row.parentElement!);
    const grid = style.display === 'grid';
    columns = grid ? style.gridTemplateColumns.split(' ').length : 1;
    lineGap = grid ? parseFloat(style.rowGap) || 0 : 0;
    pitch = box.height + lineGap;
    inView = Math.ceil(el.clientHeight / pitch);
    const past = el.getBoundingClientRect().top - box.top;
    const line = Math.max(0, Math.floor(past / pitch));
    edge = {
      line,
      key: past > 0 ? rows().keys[line * columns] : undefined,
      view: view(),
      scrollTop: el.scrollTop
    };
    if (!places || placed !== places.list()) return;
    const start = line * columns;
    places.kept.set(placed, {
      view: edge.view,
      scrollTop: edge.scrollTop,
      keys: past > 0 ? rows().keys.slice(start, start + inView * columns) : [],
      offset: past - line * pitch
    });
  }

  /** Brings the list just opened to the place kept for it. */
  function open(list: string, place: ListPlace | undefined) {
    const el = scroller();
    const row = el?.querySelector('[data-row]')?.getBoundingClientRect();
    if (!el || !row?.height || placed === list || places?.list() !== list)
      return;
    placed = list;
    let scrollTop = 0;
    if (place?.view === view()) {
      scrollTop = place.scrollTop;
      const { indexOf } = rows();
      const ignored = places.ignore?.();
      const at = place.keys.findIndex(
        (key) => key !== ignored && indexOf.has(key)
      );
      if (at !== -1) {
        const lines = lineOf(indexOf.get(place.keys[at])!) - lineOf(at);
        const firstRow =
          row.top - el.getBoundingClientRect().top + el.scrollTop;
        scrollTop = firstRow + lines * pitch + place.offset;
      }
    }
    el.scrollTop = scrollTop;
    measure();
  }

  /** Keeps the rows in view in view after some above them came or went. */
  function settle() {
    const el = scroller();
    if (!el) return;
    const list = places?.list();
    if (list !== undefined && list !== placed) {
      const place = places?.kept.get(list);
      placed = null;
      measure();
      // The gaps get their height from what was just measured.
      void tick().then(() => open(list, place));
      return;
    }
    // Chromium moves the scroll position itself and WebKit does not, so this
    // sets where it ends up and not by how much it moves.
    if (top !== edge.line)
      el.scrollTop = edge.scrollTop + (top - edge.line) * pitch;
    measure();
  }

  $effect(() => {
    const el = scroller();
    if (!el) return;
    const onFocus = (e: FocusEvent) => {
      const row = (e.target as Element).closest<HTMLElement>('[data-row]');
      if (row) focused = row.dataset.row ?? null;
    };
    const resized = new ResizeObserver(settle);
    resized.observe(el);
    el.addEventListener('scroll', measure, { passive: true });
    el.addEventListener('focusin', onFocus);
    return () => {
      resized.disconnect();
      el.removeEventListener('scroll', measure);
      el.removeEventListener('focusin', onFocus);
    };
  });

  $effect(() => {
    rows();
    view();
    untrack(settle);
  });

  return {
    /** What to draw of `nodes`, the rows of the folder `parent` or the top
     *  ones. */
    drawn<Row extends { id: string }>(
      nodes: Row[],
      parent?: string
    ): (Row | RowGap)[] {
      const { ends, indexOf } = rows();
      let index = 0;
      if (parent) {
        const at = indexOf.get(parent);
        if (at === undefined) return [];
        index = at + 1;
      }
      const out: (Row | RowGap)[] = [];
      let last = '';
      let skipped = 0;
      const closeGap = () => {
        if (skipped === 0) return;
        const height = Math.ceil(skipped / columns) * pitch - lineGap;
        out.push({ kind: 'gap', id: last, height });
        skipped = 0;
      };
      for (const node of nodes) {
        const end = ends[index];
        const line = lineOf(index);
        const lastLine = lineOf(end - 1);
        if (
          (line < to && lastLine >= from) ||
          kept.some((at) => at >= line && at <= lastLine)
        ) {
          closeGap();
          out.push(node);
          last = node.id;
        } else {
          skipped += end - index;
        }
        index = end;
      }
      closeGap();
      return out;
    }
  };
}
