/**
 * ProseMirror's undo history as JSON, so it outlives the webview when the
 * worker unloads a hidden window (see `$lib/editor/retained-undo`).
 *
 * prosemirror-history exports none of its classes, so this reads its state
 * the way its source lays it out, and takes the constructors from live
 * instances. A restore hands the result back through the plugin's own
 * transaction meta, which is how `undo` installs a new history.
 */

import { Node as ProseNode, Slice } from '@milkdown/kit/prose/model';
import {
  AllSelection,
  type Command,
  EditorState,
  Plugin,
  type SelectionBookmark,
  TextSelection,
  type Transaction
} from '@milkdown/kit/prose/state';
import { redo, undo } from '@milkdown/kit/prose/history';
import { keydownHandler } from '@milkdown/kit/prose/keymap';
import {
  ReplaceStep,
  Step,
  StepMap,
  Transform
} from '@milkdown/kit/prose/transform';
import { ySyncPluginKey } from 'y-prosemirror';
import { hunks } from '$lib/notes/remote-change';
import { stepsLeft, type UnitChange } from './undo-overlap';

interface Item {
  map: StepMap;
  step?: Step;
  selection?: SelectionBookmark;
  mirrorOffset?: number;
}

interface Branch {
  items: {
    length: number;
    forEach(f: (item: Item) => void): void;
    append(items: Item[]): Branch['items'];
    slice(from: number): Branch['items'];
  };
  eventCount: number;
  addMaps(maps: readonly StepMap[]): Branch;
  addTransform(
    transform: Transform,
    selection: SelectionBookmark | undefined,
    options: { depth: number },
    preserveItems: boolean
  ): Branch;
}

interface BranchClass {
  new (items: Branch['items'], eventCount: number): Branch;
  empty: Branch;
}

interface HistoryState {
  done: Branch;
  undone: Branch;
}

type HistoryClass = new (
  done: Branch,
  undone: Branch,
  prevRanges: null,
  prevTime: number,
  prevComposition: number
) => HistoryState;

type Bookmark = { anchor: number; head: number } | 'all';

interface ItemJSON {
  map: number[];
  inverted: boolean;
  step?: unknown;
  selection?: Bookmark;
  mirrorOffset?: number;
}

interface BranchJSON {
  items: ItemJSON[];
  eventCount: number;
}

export interface ProseMirrorUndoJSON {
  doc: unknown;
  done: BranchJSON;
  undone: BranchJSON;
}

function historyPlugin(state: EditorState): Plugin | undefined {
  return state.plugins.find(
    (plugin) => (plugin as unknown as { key: string }).key === 'history$'
  );
}

function bookmarkJSON(bookmark: SelectionBookmark): Bookmark {
  const { anchor, head } = bookmark as unknown as {
    anchor?: number;
    head?: number;
  };
  if (anchor === undefined) return 'all';
  // A node selection comes back as a cursor at the node.
  return { anchor, head: head ?? anchor };
}

function branchJSON(branch: Branch): BranchJSON {
  const items: ItemJSON[] = [];
  branch.items.forEach((item) => {
    const map = item.map as unknown as { ranges: number[]; inverted: boolean };
    items.push({
      map: [...map.ranges],
      inverted: map.inverted,
      step: item.step?.toJSON(),
      selection: item.selection && bookmarkJSON(item.selection),
      mirrorOffset: item.mirrorOffset
    });
  });
  return { items, eventCount: branch.eventCount };
}

/** The editor's undo and redo history, or null when both are empty. */
export function captureProseMirrorUndo(
  state: EditorState
): ProseMirrorUndoJSON | null {
  const plugin = historyPlugin(state);
  const history = plugin?.getState(state) as HistoryState | undefined;
  if (!history || history.done.eventCount + history.undone.eventCount === 0)
    return null;
  return {
    doc: state.doc.toJSON(),
    done: branchJSON(history.done),
    undone: branchJSON(history.undone)
  };
}

/** Has `tr` leave nothing to undo or redo. */
export function endUndo(state: EditorState, tr: Transaction): Transaction {
  const plugin = historyPlugin(state);
  const history = plugin?.getState(state) as HistoryState | undefined;
  if (!plugin || !history) return tr;
  const { empty } = history.done.constructor as BranchClass;
  const History = history.constructor as HistoryClass;
  return tr.setMeta(plugin, {
    redo: false,
    historyState: new History(empty, empty, null, 0, -1)
  });
}

/**
 * Empties the history when an edit from elsewhere reaches an open editor.
 * y-prosemirror replaces the whole document then. The steps before that undo
 * nothing any more, or everything, with the text that came in.
 */
export const undoEndsAtRemoteEdit = () =>
  new Plugin({
    appendTransaction(transactions, _, state) {
      if (transactions.some((tr) => tr.getMeta(ySyncPluginKey)?.isChangeOrigin))
        return endUndo(state, state.tr);
    }
  });

/**
 * Claims the undo keys, also when there is nothing to undo. Unclaimed, they
 * reach a second history that Milkdown's collaboration plugin keeps, which
 * still has the steps that were dropped here.
 */
export const onlyOwnUndo = () => {
  const claim =
    (command: Command): Command =>
    (state, dispatch) => {
      command(state, dispatch);
      return true;
    };
  return new Plugin({
    props: {
      handleKeyDown: keydownHandler({
        'Mod-z': claim(undo),
        'Mod-y': claim(redo),
        'Mod-Shift-z': claim(redo)
      })
    }
  });
};

/** What a top-level block reads like, in any format. Empty for an empty
 *  paragraph. */
const unit = (block: ProseNode) =>
  block.textContent.trim() ||
  (block.isTextblock && block.content.size === 0 ? '' : JSON.stringify(block));

/** The top-level blocks that `step` changed. */
function blocksChanged(
  step: Step,
  before: ProseNode,
  after: ProseNode
): UnitChange {
  let from = Infinity;
  let to = 0;
  step.getMap().forEach((start, end) => {
    from = Math.min(from, start);
    to = Math.max(to, end);
  });
  // Marks and attributes move nothing, so their map is empty.
  if (from > to) {
    const at = step as { from?: number; to?: number; pos?: number };
    from = at.from ?? at.pos ?? 0;
    to = at.to ?? (at.pos === undefined ? before.content.size : at.pos + 1);
  }
  const start = before.resolve(from).index(0);
  const end = before.resolve(to).indexAfter(0);
  const grown = after.childCount - before.childCount;
  return {
    start,
    end,
    removed: before.children.slice(start, end).map(unit),
    added: after.children.slice(start, end + grown).map(unit)
  };
}

/** What each `undo` from `state` on does, or each `redo`. */
function* stepsBack(state: EditorState, command: Command) {
  for (;;) {
    let tr: Transaction | undefined;
    command(state, (it) => (tr = it));
    if (!tr) return;
    const docs = [...tr.docs, tr.doc];
    yield tr.steps.map((step, i) => blocksChanged(step, docs[i], docs[i + 1]));
    state = state.apply(tr);
  }
}

/** What turned `current` into `next`, in whole top-level blocks. */
function blockChanges(current: ProseNode, next: ProseNode) {
  const exact = (doc: ProseNode) =>
    doc.children.map((block) => JSON.stringify(block));
  const found = hunks(exact(current), exact(next));
  const size = (blocks: readonly ProseNode[]) =>
    blocks.reduce((sum, { nodeSize }) => sum + nodeSize, 0);
  const ranges: number[] = [];
  let grown = 0;
  const changes = found.map(({ start, end, lines }): UnitChange => {
    const removed = current.children.slice(start, end);
    const added = next.children.slice(start + grown).slice(0, lines.length);
    ranges.push(
      size(current.children.slice(0, start)),
      size(removed),
      size(added)
    );
    grown += lines.length - (end - start);
    return { start, end, removed: removed.map(unit), added: added.map(unit) };
  });
  return { map: new StepMap(ranges), changes };
}

/** The last `steps` steps of a branch, taken through a change outside it. */
function lastSteps(branch: Branch, steps: number, change: StepMap): Branch {
  const items: Item[] = [];
  branch.items.forEach((item) => void items.push(item));
  let first = items.length;
  for (let left = steps; left > 0 && first > 0; )
    if (items[--first].selection) left--;
  const Branch = branch.constructor as BranchClass;
  return new Branch(branch.items.slice(first), steps).addMaps([change]);
}

/**
 * A transaction that gives this editor the captured history, or null when
 * it cannot take it. If the document changed since the capture, the history
 * goes through that change.
 */
export function restoreProseMirrorUndo(
  state: EditorState,
  saved: ProseMirrorUndoJSON
): Transaction | null {
  const plugin = historyPlugin(state);
  const current = plugin?.getState(state) as HistoryState | undefined;
  if (!plugin || !current) return null;
  const { schema } = state;
  let savedDoc: ProseNode;
  try {
    savedDoc = ProseNode.fromJSON(schema, saved.doc);
  } catch {
    return null;
  }

  // Constructors from live instances: an empty branch holds no item, so one
  // is made from a step that changes nothing.
  const Branch = current.done.constructor as BranchClass;
  const probe = Branch.empty.addTransform(
    new Transform(savedDoc).step(new ReplaceStep(0, 0, Slice.empty)),
    undefined,
    { depth: 1 },
    false
  );
  let ItemClass: (new (...args: unknown[]) => Item) | undefined;
  probe.items.forEach((item) => {
    ItemClass = item.constructor as typeof ItemClass;
  });
  const TextBookmark = TextSelection.atStart(savedDoc).getBookmark()
    .constructor as new (anchor: number, head: number) => SelectionBookmark;
  const allBookmark = new AllSelection(savedDoc).getBookmark();
  const History = current.constructor as HistoryClass;
  if (!ItemClass) return null;
  const Item = ItemClass;

  const branch = (json: BranchJSON) =>
    new Branch(
      Branch.empty.items.append(
        json.items.map(
          (item) =>
            new Item(
              new StepMap(item.map, item.inverted),
              item.step === undefined
                ? undefined
                : Step.fromJSON(schema, item.step),
              item.selection === undefined
                ? undefined
                : item.selection === 'all'
                  ? allBookmark
                  : new TextBookmark(
                      item.selection.anchor,
                      item.selection.head
                    ),
              item.mirrorOffset
            )
        )
      ),
      json.eventCount
    );
  let done: Branch;
  let undone: Branch;
  try {
    done = branch(saved.done);
    undone = branch(saved.undone);
  } catch {
    return null;
  }

  const install = (tr: Transaction) =>
    tr.setMeta(plugin, {
      redo: false,
      historyState: new History(done, undone, null, 0, -1)
    });
  if (!savedDoc.eq(state.doc)) {
    const { map, changes } = blockChanges(savedDoc, state.doc);
    const empty = EditorState.create({ doc: savedDoc, plugins: [plugin] });
    const before = empty.apply(install(empty.tr));
    const undos = stepsLeft(changes, stepsBack(before, undo));
    const redos = stepsLeft(changes, stepsBack(before, redo));
    done = lastSteps(done, undos, map);
    undone = lastSteps(undone, redos, map);
  }
  return install(state.tr);
}
