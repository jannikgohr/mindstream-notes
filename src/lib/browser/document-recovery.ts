import * as Y from 'yjs';
import type { BrowserStorageClient } from './client';
import {
  journals,
  recoveryEnabled,
  writeDraft,
  type DraftText,
  type Journal
} from './recovery';
import { removeLog, UpdateLog } from './recovery-log';
import { recoveryStatus } from './recovery-status.svelte';

/** Folio's document. Its updates are Yjs updates too. */
interface FolioDoc {
  on(event: 'update', listener: (update: Uint8Array) => void): void;
  encodeUpdate(): Uint8Array;
}
export type RecordedDoc = Y.Doc | FolioDoc;

const encodeDoc = (doc: RecordedDoc) =>
  doc instanceof Y.Doc ? Y.encodeStateAsUpdate(doc) : doc.encodeUpdate();

const watched = new WeakMap<RecordedDoc, string>();

/** From here on, add each update of `doc` to its note's draft as it happens. */
function watch(doc: RecordedDoc, id: string): void {
  const known = watched.has(doc);
  watched.set(doc, id);
  if (known) return;
  const record = (update: Uint8Array) => {
    const id = watched.get(doc)!;
    const journal = journals.get(id);
    if (!journal?.docs.has(doc)) return;
    try {
      journal.log.append(update);
    } catch {
      // The log lacks this edit, so nothing after it may be added. The next
      // checkpoint tries a full copy.
      journals.delete(id);
      recoveryStatus.unavailable = true;
    }
  };
  if (doc instanceof Y.Doc) doc.on('update', record);
  else doc.on('update', record);
}

/**
 * Record an edit of `doc`, the document an editor has open for note `id`,
 * before it is saved. The first after a save copies the whole document. Until
 * the next save, each update goes behind that copy on its own: copying a large
 * note for each key would hold up typing.
 */
export function checkpointBrowserDocument(
  id: string,
  doc: RecordedDoc,
  text?: DraftText
): void {
  if (!recoveryEnabled()) return;
  watch(doc, id);
  let started: Journal | undefined;
  /** The journal the stored draft names while `started` replaces it. */
  let full: Journal | undefined;
  try {
    writeDraft(id, (stored) => {
      let journal = journals.get(id);
      if (!journal || journal.log.id !== stored || !sameKind(journal, doc)) {
        journals.delete(id);
        journal = started = start([doc]);
        journals.set(id, journal);
      } else if (!journal.docs.has(doc)) {
        journal.log.append(encodeDoc(doc));
        journal.docs.add(doc);
      }
      journal.edits += 1;
      if (journal.log.full) {
        try {
          started = start([...journal.docs]);
          started.edits = journal.edits;
          full = journal;
          journal = started;
          journals.set(id, journal);
        } catch {
          journal.log.extend();
        }
      }
      return { log: journal.log.id, text };
    });
  } catch (error) {
    if (started) {
      removeLog(started.log.id);
      full?.log.extend();
      if (full) journals.set(id, full);
      else journals.delete(id);
    }
    throw error;
  }
}

/** Whether `doc` is of the editor `journal` records. After a conversion the
 * other editor's document starts a log of its own: replayed together, the
 * two would make a document neither editor shows all of. */
function sameKind(journal: Journal, doc: RecordedDoc): boolean {
  const classic = doc instanceof Y.Doc;
  return [...journal.docs].every((other) => other instanceof Y.Doc === classic);
}

function start(docs: RecordedDoc[]): Journal {
  const [first, ...others] = docs.map(encodeDoc);
  const log = new UpdateLog(first);
  try {
    for (const state of others) log.append(state);
  } catch (error) {
    removeLog(log.id);
    throw error;
  }
  return { log, docs: new Set(docs), edits: 0 };
}

type Content = {
  body?: string;
  yrs_state: number[];
  payload_schema?: number;
};

/** The document a log's `updates` make, as a save would send it. */
export async function replayUpdates(
  updates: Uint8Array[],
  text: DraftText | undefined,
  connection: Pick<BrowserStorageClient, 'request'>
): Promise<{
  content: Content;
  /** Whether a stored state has all of these updates already. */
  containedIn: (state: number[]) => boolean;
  /** The same with what a stored state has besides. A merge can have been
   * saved that the log never got. */
  mergedInto: (state: number[]) => Promise<Content>;
}> {
  if (updates.length === 0) throw new Error('A browser note draft is empty');
  const read = async (all: Uint8Array[]): Promise<Content> => {
    const doc = new Y.Doc();
    try {
      for (const update of all) Y.applyUpdate(doc, update);
      const yrs_state = Array.from(Y.encodeStateAsUpdate(doc));
      let body: string | undefined;
      let payload_schema: number | undefined;
      if (text === 'markdown')
        body =
          ((await connection.request('invoke', {
            command: 'render_markdown_state',
            args: { state: yrs_state }
          })) as string | null) ?? undefined;
      else if (text === 'kanban') {
        const {
          BOARD_VERSION,
          boardToPlainText,
          isConverted,
          readBoardFromYDoc
        } = await import('$lib/kanban/kanban-yjs');
        body = boardToPlainText(readBoardFromYDoc(doc));
        if (isConverted(doc)) payload_schema = BOARD_VERSION;
      }
      return {
        ...(body === undefined ? {} : { body }),
        ...(payload_schema === undefined ? {} : { payload_schema }),
        yrs_state
      };
    } finally {
      doc.destroy();
    }
  };
  return {
    content: await read(updates),
    containedIn: (state) => contains(state, updates),
    mergedInto: (state) =>
      read(state.length ? [new Uint8Array(state), ...updates] : updates)
  };
}

function contains(state: number[], updates: Uint8Array[]): boolean {
  const doc = new Y.Doc();
  try {
    if (state.length > 0) Y.applyUpdate(doc, new Uint8Array(state));
    const before = Y.snapshot(doc);
    for (const update of updates) Y.applyUpdate(doc, update);
    return Y.equalSnapshots(before, Y.snapshot(doc));
  } finally {
    doc.destroy();
  }
}
