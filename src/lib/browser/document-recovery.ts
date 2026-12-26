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

const watched = new WeakMap<Y.Doc, string>();

/** From here on, add each update of `doc` to its note's draft as it happens. */
function watch(doc: Y.Doc, id: string): void {
  const known = watched.has(doc);
  watched.set(doc, id);
  if (known) return;
  doc.on('update', (update: Uint8Array) => {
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
  });
}

/**
 * Record an edit of `doc`, the document an editor has open for note `id`,
 * before it is saved. The first after a save copies the whole document. Until
 * the next save, each update goes behind that copy on its own: copying a large
 * note for each key would hold up typing.
 */
export function checkpointBrowserDocument(
  id: string,
  doc: Y.Doc,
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
      if (!journal || journal.log.id !== stored) {
        journals.delete(id);
        journal = started = start([doc]);
        journals.set(id, journal);
      } else if (!journal.docs.has(doc)) {
        journal.log.append(Y.encodeStateAsUpdate(doc));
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

function start(docs: Y.Doc[]): Journal {
  const [first, ...others] = docs.map((doc) => Y.encodeStateAsUpdate(doc));
  const log = new UpdateLog(first);
  try {
    for (const state of others) log.append(state);
  } catch (error) {
    removeLog(log.id);
    throw error;
  }
  return { log, docs: new Set(docs), edits: 0 };
}

type Content = { body?: string; yrs_state: number[] };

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
      if (text === 'markdown')
        body =
          ((await connection.request('invoke', {
            command: 'render_markdown_state',
            args: { state: yrs_state }
          })) as string | null) ?? undefined;
      else if (text === 'kanban') {
        const { boardToPlainText, readBoardFromYDoc } =
          await import('$lib/kanban/kanban-yjs');
        body = boardToPlainText(readBoardFromYDoc(doc));
      }
      return { ...(body === undefined ? {} : { body }), yrs_state };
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
