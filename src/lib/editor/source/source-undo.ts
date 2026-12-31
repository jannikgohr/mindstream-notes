/**
 * CodeMirror's undo history as JSON, so it outlives the editor (see
 * `$lib/editor/retained-undo`). CodeMirror writes its history field out and
 * reads it back, so only what the text went through meanwhile is done here.
 */

import {
  history,
  historyField,
  redo,
  redoDepth,
  undo,
  undoDepth
} from '@codemirror/commands';
import {
  EditorState,
  type Text,
  Transaction,
  type Extension,
  type StateCommand
} from '@codemirror/state';
import { stepsLeft, type UnitChange } from '../undo-overlap';
import { editorText, lineChanges, unit } from './text-changes';

export interface SourceUndoJSON {
  doc: string;
  history: { done: unknown[]; undone: unknown[] };
}

const fields = { history: historyField };

/** The editor's undo and redo history, or null when both are empty. */
export function captureSourceUndo(state: EditorState): SourceUndoJSON | null {
  if (undoDepth(state) + redoDepth(state) === 0) return null;
  const { doc, history } = state.toJSON(fields) as SourceUndoJSON;
  return { doc, history };
}

/** What each `undo` from `state` on does to the lines, or each `redo`. */
function* stepsBack(state: EditorState, command: StateCommand) {
  for (;;) {
    let step: Transaction | undefined;
    command({ state, dispatch: (tr) => (step = tr) });
    if (!step) return;
    const { doc: before } = state;
    const { newDoc: after, changes } = step;
    let from = before.length;
    let to = 0;
    // Lines added at the end would come before what is put there.
    let atEnd = 0;
    changes.iterChanges((start, end) => {
      from = Math.min(from, start);
      to = Math.max(to, end);
      if (start === before.length) atEnd = 1;
    }, true);
    const lines = (doc: Text, start: number, end: number) =>
      doc.sliceString(doc.lineAt(start).from, doc.lineAt(end).to).split('\n');
    const start = before.lineAt(from).number - 1;
    const change: UnitChange = {
      start,
      end: before.lineAt(to).number + atEnd,
      removed: lines(before, from, to).map(unit),
      added: lines(after, from, changes.mapPos(to, 1)).map(unit)
    };
    yield [change];
    state = step.state;
  }
}

/**
 * The history extension for an editor with the text `now`, holding what is
 * left of the kept steps. What the text went through meanwhile is not
 * undoable.
 */
export function restoreSourceUndo(
  saved: SourceUndoJSON,
  now: string
): Extension {
  try {
    const open = ({ done, undone }: SourceUndoJSON['history']) =>
      EditorState.fromJSON(
        {
          doc: saved.doc,
          selection: { ranges: [{ anchor: 0, head: 0 }], main: 0 },
          history: { done, undone }
        },
        { extensions: history() },
        fields
      );
    const { changes, units } = lineChanges(saved.doc, editorText(now));
    const before = open(saved.history);
    const { done, undone } = saved.history;
    const undos = stepsLeft(units, stepsBack(before, undo));
    const redos = stepsLeft(units, stepsBack(before, redo));
    const { state } = open({
      done: undos < undoDepth(before) ? done.slice(done.length - undos) : done,
      undone: undone.slice(Math.max(undone.length - redos, 0))
    }).update({
      changes,
      annotations: Transaction.addToHistory.of(false)
    });
    const left = state.field(historyField);
    return [history(), historyField.init(() => left)];
  } catch (err) {
    console.warn('[undo] retained history unreadable', err);
    return history();
  }
}
