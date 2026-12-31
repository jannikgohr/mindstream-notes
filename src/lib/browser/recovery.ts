import { browserStorageEnabled } from './commands';
import { browserTestVaultId } from './testing';
import { browserRecoveryNamespace } from './vaults';
import { vaultNamespace } from './namespace';
import { recoveryStatus } from './recovery-status.svelte';
import type { BrowserStorageClient } from './client';
import type { RecordedDoc, replayUpdates } from './document-recovery';
import type { UpdateNoteInput, Note } from '../api/notes';
import { base64ToBytes, bytesToBase64 } from '../editor/base64';
import {
  logUpdates,
  readLog,
  removeLog,
  removeLogsExcept,
  type UpdateLog
} from './recovery-log';

type Draft = Pick<
  UpdateNoteInput,
  'id' | 'body' | 'yrs_state' | 'payload_schema'
>;
/** Which body recovery makes from the state, for the kinds that store one. */
export type DraftText = 'markdown' | 'kanban';
type DraftContent = {
  body?: string;
  state?: string;
  /** The `UpdateLog` that holds the state instead. */
  log?: string;
  text?: DraftText;
};
type DraftRecord = DraftContent & {
  id: string;
  base: string;
  parents?: string[];
};
/** A draft kept as a log of updates, while this page writes it. */
export interface Journal {
  log: UpdateLog;
  /** Two editors can hold the same note, each with its own document. */
  docs: Set<RecordedDoc>;
  /** Counts the edits, so a save knows whether another came after it. */
  edits: number;
}
export const journals = new Map<string, Journal>();
const revisions = new Map<string, string>();
const inFlight = new Map<string, { base: string; token: string }>();
const captures = new Map<string, { id: string; base: string | undefined }>();
// A draft whose quarantine failed may be its only surviving copy.
const protectedDrafts = new Set<string>();
export type RecoveryAcknowledgement = (() => void) & { token?: string };

export function recoveryEnabled(): boolean {
  return (
    typeof window !== 'undefined' &&
    !('__TAURI_INTERNALS__' in window) &&
    browserStorageEnabled()
  );
}

// A content fingerprint, independent of metadata and modification timestamps.
// It is a concurrency check, not a cryptographic integrity or security boundary.
function revision(note: {
  body: string;
  yrs_state: ArrayLike<number>;
}): string {
  let a = 0x811c9dc5,
    b = 0x9e3779b9;
  const add = (value: number) => {
    a = Math.imul(a ^ value, 0x01000193);
    b = Math.imul(b ^ value, 0x85ebca6b);
  };
  for (let i = 0; i < note.body.length; i++) add(note.body.charCodeAt(i));
  add(0x10000);
  for (let i = 0; i < note.yrs_state.length; i++) add(note.yrs_state[i]);
  return `${a >>> 0}:${b >>> 0}`;
}

/** Remember the content actually read or committed by SQLite. `sent` is the
 * state of the save this answers, which an answer without one says is stored. */
export function rememberBrowserNote(
  value: unknown,
  sent?: UpdateNoteInput['yrs_state']
): void {
  if (!value || typeof value !== 'object') return;
  const note = value as Note;
  const yrs_state = note.yrs_state ?? sent;
  if (
    typeof note.id === 'string' &&
    typeof note.body === 'string' &&
    yrs_state
  ) {
    revisions.set(note.id, revision({ body: note.body, yrs_state }));
  }
}

function encode(bytes: number[] | Uint8Array): string {
  return bytesToBase64(bytes);
}
function decode(state: string): number[] {
  return Array.from(base64ToBytes(state));
}
function parseRecord(raw: string, key: string): DraftRecord {
  const { draft: PREFIX } = browserRecoveryNamespace();
  const draft = JSON.parse(raw) as DraftRecord;
  if (
    !draft ||
    typeof draft.id !== 'string' ||
    key !== PREFIX + draft.id ||
    typeof draft.base !== 'string' ||
    (draft.body !== undefined && typeof draft.body !== 'string') ||
    (draft.state !== undefined && typeof draft.state !== 'string') ||
    (draft.log !== undefined && typeof draft.log !== 'string') ||
    (draft.text !== undefined &&
      draft.text !== 'markdown' &&
      draft.text !== 'kanban') ||
    (draft.parents !== undefined &&
      (!Array.isArray(draft.parents) ||
        draft.parents.length > 16 ||
        !draft.parents.every((parent) => typeof parent === 'string'))) ||
    (draft.body === undefined &&
      draft.state === undefined &&
      draft.log === undefined)
  )
    throw new Error('Invalid browser note recovery data');
  return {
    id: draft.id,
    body: draft.body,
    state: draft.state,
    log: draft.log,
    text: draft.text,
    base: draft.base,
    parents: draft.parents
  };
}

/** Remove a draft that is saved, or kept elsewhere. */
function discard(key: string, record: DraftRecord): void {
  localStorage.removeItem(key);
  if (!record.log) return;
  removeLog(record.log);
  if (journals.get(record.id)?.log.id === record.log)
    journals.delete(record.id);
}

/** Record edits synchronously before the editor's save debounce can lose
 * them. It cannot wait for an unload handler: Firefox stops the page's script
 * when a reload starts, so one may die halfway. An editor over a Yjs document
 * uses `checkpointBrowserDocument`, which does not copy it for each edit. */
export function checkpointBrowserNote(snapshot: () => Draft | null): void {
  if (!recoveryEnabled()) return;
  const draft = snapshot();
  if (!draft) return;
  writeDraft(draft.id, () => ({
    body: draft.body,
    state: draft.yrs_state === undefined ? undefined : encode(draft.yrs_state)
  }));
}

/** Store a note's draft on the revision its editor made it from. `content`
 * gets the id of the log the draft before it has. */
export function writeDraft(
  id: string,
  content: (log: string | undefined) => DraftContent
): void {
  const key = browserRecoveryNamespace().draft + id;
  const base = revisions.get(id);
  if (!base)
    throw new Error(
      'Cannot checkpoint a note before reading its saved content'
    );
  try {
    const previous = localStorage.getItem(key);
    if (previous === null) protectedDrafts.delete(key);
    if (previous !== null && protectedDrafts.has(key))
      throw new Error(
        'A retained browser note recovery copy must be preserved'
      );
    const prior = previous ? parseRecord(previous, key) : null;
    const active = inFlight.get(id);
    const parents = prior?.base === base ? (prior.parents ?? []) : [];
    const record: DraftRecord = {
      id,
      ...content(prior?.log),
      base,
      parents: [
        ...new Set([
          ...parents,
          ...(active?.base === base ? [active.token] : [])
        ])
      ].slice(-16)
    };
    const next = JSON.stringify(record);
    if (next !== previous) localStorage.setItem(key, next);
    if (prior?.log && prior.log !== record.log) removeLog(prior.log);
  } catch (error) {
    recoveryStatus.unavailable = true;
    throw error;
  }
}

/** Issue a receipt only for a captured editor save. Other content writes must
 * invalidate earlier receipts, even if they write identical content. */
export function beginBrowserWrite(
  id: string,
  token?: string
): { token?: string; finish: () => void } {
  const { draft: PREFIX } = browserRecoveryNamespace();
  const capture = token ? captures.get(token) : undefined;
  if (!recoveryEnabled() || !token || capture?.id !== id)
    return { finish: () => {} };
  const base = revisions.get(id);
  if (!base) return { finish: () => {} };
  capture.base = base;
  const active = { base, token };
  inFlight.set(id, active);
  try {
    const raw = localStorage.getItem(PREFIX + id);
    if (raw) {
      const record = parseRecord(raw, PREFIX + id);
      if (record.base === base) {
        record.parents = [...new Set([...(record.parents ?? []), token])].slice(
          -16
        );
        localStorage.setItem(PREFIX + id, JSON.stringify(record));
      }
    }
  } catch {
    recoveryStatus.unavailable = true;
  }
  return {
    token,
    finish: () => {
      captures.delete(token);
      if (inFlight.get(id) === active) inFlight.delete(id);
    }
  };
}

/** Capture before awaiting a save. An older acknowledgement leaves newer edits.
 * Rebase those edits onto this successful save, so replay recognizes their parent. */
export function captureBrowserAcknowledgement(
  id: string
): RecoveryAcknowledgement {
  if (!recoveryEnabled()) return () => {};
  const { draft: PREFIX } = browserRecoveryNamespace();
  const capture = { id, base: revisions.get(id) };
  let raw: string | null;
  try {
    raw = localStorage.getItem(PREFIX + id);
  } catch {
    return () => {};
  }
  const edits = journals.get(id)?.edits;
  const token = crypto.randomUUID();
  captures.set(token, capture);
  const acknowledge = () => {
    captures.delete(token);
    if (protectedDrafts.has(PREFIX + id)) return;
    const current = localStorage.getItem(PREFIX + id);
    if (!current) return;
    const captured = raw ? parseRecord(raw, PREFIX + id) : null;
    const newer = parseRecord(current, PREFIX + id);
    // Parent bookkeeping does not represent a newer edit. Compare content too.
    if (
      captured &&
      newer.body === captured.body &&
      newer.state === captured.state &&
      newer.log === captured.log &&
      journals.get(id)?.edits === edits
    ) {
      discard(PREFIX + id, newer);
      return;
    }
    const base = revisions.get(id);
    if (base && newer.base === capture.base)
      localStorage.setItem(PREFIX + id, JSON.stringify({ ...newer, base }));
  };
  return Object.assign(acknowledge, { token });
}

/** Keep `raw` for the user to download. `clear` removes the draft it is of. */
function retain(
  key: string,
  raw: string,
  reason: string,
  clear: () => void
): void {
  const { draft, source, archive: ARCHIVE } = browserRecoveryNamespace();
  const PREFIX = key.startsWith(source) ? source : draft;
  let archiveKey: string | undefined;
  const addCopy = (copyKey: string) => {
    const existing = recoveryStatus.copies.find((copy) => copy.key === copyKey);
    if (existing) Object.assign(existing, { raw, reason });
    else recoveryStatus.copies.push({ key: copyKey, raw, reason });
  };
  try {
    // Move to quarantine when there is room. Otherwise preserve the original
    // key and still open the vault; the downloadable copy also remains in memory.
    const priorArchive = Object.keys(localStorage).find(
      (candidate) =>
        candidate.startsWith(ARCHIVE) && localStorage.getItem(candidate) === raw
    );
    archiveKey =
      priorArchive ??
      ARCHIVE + key.slice(PREFIX.length) + ':' + crypto.randomUUID();
    if (!priorArchive) localStorage.setItem(archiveKey, raw);
    addCopy(archiveKey);
    clear();
  } catch {
    /* Keep the original copy when storage is full or blocked. */
    addCopy(key);
    protectedDrafts.add(key);
    // An editor still open on the note must not add to its log.
    journals.delete(key.slice(PREFIX.length));
  }
}

/** Run only after acquiring the exclusive vault lock, before its first read.
 * Unusable/conflicting copies remain downloadable; one bad note cannot hide all
 * other notes. A dead worker still rejects opening and can reconnect next time. */
export async function recoverBrowserNotes(
  connection: Pick<BrowserStorageClient, 'request'>
): Promise<void> {
  const {
    draft: PREFIX,
    source: SOURCE,
    archive: ARCHIVE
  } = browserRecoveryNamespace();
  let keys: string[];
  try {
    keys = Object.keys(localStorage);
    for (const key of keys.filter((key) => key.startsWith(ARCHIVE))) {
      const raw = localStorage.getItem(key);
      if (
        raw !== null &&
        !recoveryStatus.copies.some((copy) => copy.key === key)
      )
        recoveryStatus.copies.push({ key, raw, reason: 'retained' });
    }
  } catch {
    recoveryStatus.unavailable = true;
    return;
  }
  for (const key of keys.filter((key) => key.startsWith(PREFIX))) {
    let raw: string | null;
    try {
      raw = localStorage.getItem(key);
    } catch {
      recoveryStatus.unavailable = true;
      continue;
    }
    if (raw === null) continue;
    let record: DraftRecord | undefined;
    let parts: string[] = [];
    // The draft as one text, for a copy to download.
    let copy = raw;
    // The editor can checkpoint while a request below is in flight. Never act
    // on a stale snapshot; a later recovery pass can process the new one.
    const unchanged = () =>
      localStorage.getItem(key) === raw &&
      (!record?.log || readLog(record.log).join() === parts.join());
    const clear = () => {
      if (!unchanged()) return;
      if (record) discard(key, record);
      else localStorage.removeItem(key);
      protectedDrafts.delete(key);
    };
    try {
      record = parseRecord(raw, key);
      let draft: Draft = {
        id: record.id,
        body: record.body,
        yrs_state: record.state === undefined ? undefined : decode(record.state)
      };
      let replayed: Awaited<ReturnType<typeof replayUpdates>> | undefined;
      if (record.log) {
        parts = readLog(record.log);
        copy = JSON.stringify({ ...record, updates: parts });
        const replay = await import('./document-recovery').catch(() => null);
        if (!replay) {
          // Offline without this file. The next start gets another chance.
          protectedDrafts.add(key);
          recoveryStatus.unavailable = true;
          continue;
        }
        replayed = await replay.replayUpdates(
          logUpdates(parts),
          record.text,
          connection
        );
        draft = { id: record.id, ...replayed.content };
        copy = JSON.stringify({
          id: record.id,
          body: draft.body,
          state: encode(replayed.content.yrs_state),
          base: record.base,
          parents: record.parents
        });
      }
      let note: Note;
      try {
        note = (await connection.request('invoke', {
          command: 'load_note',
          args: { id: draft.id }
        })) as Note;
      } catch (error) {
        if ((error as { code?: string })?.code !== 'notFound') throw error;
        retain(key, copy, 'deleted', clear);
        continue;
      }
      if (!unchanged()) continue;
      const alreadySaved = replayed
        ? replayed.containedIn(note.yrs_state)
        : (draft.body === undefined || draft.body === note.body) &&
          (draft.yrs_state === undefined ||
            JSON.stringify(draft.yrs_state) === JSON.stringify(note.yrs_state));
      if (!alreadySaved) {
        const savedRevision = revision(note);
        const receipt =
          record.base !== savedRevision && record.parents?.length
            ? await connection.request('receipt', { id: draft.id })
            : null;
        if (!unchanged()) continue;
        if (
          note.trashed ||
          (record.base !== savedRevision &&
            (!receipt || !record.parents?.includes(receipt)))
        ) {
          retain(key, copy, note.trashed ? 'trashed' : 'conflict', clear);
          continue;
        }
        if (replayed) {
          draft = {
            id: record.id,
            ...(await replayed.mergedInto(note.yrs_state))
          };
          if (!unchanged()) continue;
        }
        // Persist this replay's token before issuing it, too. The SQL trigger
        // commits the receipt atomically with all backend normalization.
        const token = crypto.randomUUID();
        raw = JSON.stringify({
          ...record,
          base: savedRevision,
          parents: [...(record.parents ?? []), token].slice(-16)
        });
        localStorage.setItem(key, raw);
        rememberBrowserNote(note);
        const active = { base: savedRevision, token };
        inFlight.set(draft.id, active);
        try {
          const saved = await connection.request('invoke', {
            command: 'save_note',
            args: { input: draft },
            recoveryToken: token
          });
          rememberBrowserNote(saved, draft.yrs_state);
        } finally {
          if (inFlight.get(draft.id) === active) inFlight.delete(draft.id);
        }
      }
      clear();
    } catch (error) {
      const code = (error as { code?: string })?.code;
      if (code === 'worker' || code === 'timeout' || code === 'closed')
        throw error;
      retain(key, copy, code ?? 'invalid', clear);
    }
  }
  removeStrayLogs();
  await drainSourceCopies(connection, SOURCE, keys);
}

function removeStrayLogs(): void {
  const { draft: PREFIX } = browserRecoveryNamespace();
  try {
    const used = new Set<string>();
    for (const key of Object.keys(localStorage)) {
      if (!key.startsWith(PREFIX)) continue;
      const { log } = parseRecord(localStorage.getItem(key)!, key);
      if (log) used.add(log);
    }
    removeLogsExcept(used);
  } catch {
    /* A draft nobody could read may still need its log. */
  }
}

/**
 * Up to 0.5.0, Markdown notes had a Source view whose typing the debounce had
 * not applied yet was kept under its own key. Markdown notes have no Source
 * view since, so each such copy becomes a history version of its note. Remove
 * this once no supported version can have left one behind.
 */
async function drainSourceCopies(
  connection: Pick<BrowserStorageClient, 'request'>,
  SOURCE: string,
  keys: string[]
): Promise<void> {
  for (const key of keys.filter((key) => key.startsWith(SOURCE))) {
    let raw: string | null;
    try {
      raw = localStorage.getItem(key);
    } catch {
      recoveryStatus.unavailable = true;
      continue;
    }
    if (raw === null) continue;
    try {
      const record = JSON.parse(raw) as { id?: unknown; typed?: unknown };
      if (
        typeof record?.id !== 'string' ||
        key !== SOURCE + record.id ||
        typeof record.typed !== 'string'
      )
        throw new Error('Invalid browser source copy');
      await connection.request('invoke', {
        command: 'capture_note_version',
        args: {
          noteId: record.id,
          noteKind: 'markdown',
          action: 'edited',
          refVersionId: null,
          markdown: record.typed
        }
      });
      if (localStorage.getItem(key) === raw) localStorage.removeItem(key);
    } catch (error) {
      const code = (error as { code?: string })?.code;
      if (code === 'worker' || code === 'timeout' || code === 'closed')
        throw error;
      retain(key, raw, code ?? 'invalid', () => {
        if (localStorage.getItem(key) === raw) localStorage.removeItem(key);
      });
    }
  }
}

/** No editor holds content that has not reached SQLite. False when the
 * journal can't be read, because pending edits are then invisible here. */
export function browserEditsSettled(): boolean {
  if (!recoveryEnabled()) return true;
  if (recoveryStatus.unavailable || inFlight.size > 0) return false;
  const { draft: PREFIX } = browserRecoveryNamespace();
  try {
    return !Object.keys(localStorage).some((key) => key.startsWith(PREFIX));
  } catch {
    return false;
  }
}

/** Only an explicitly selected test vault may discard its recovery data. */
export function clearBrowserTestRecovery(id: string): void {
  if (browserTestVaultId() !== id)
    throw new Error('Only the active browser test vault can be reset');
  const names = vaultNamespace(id);
  for (const key of Object.keys(localStorage)) {
    if (
      key.startsWith(names.draft) ||
      key.startsWith(names.log) ||
      key.startsWith(names.source) ||
      key.startsWith(names.archive)
    )
      localStorage.removeItem(key);
  }
  revisions.clear();
  inFlight.clear();
  captures.clear();
  journals.clear();
  recoveryStatus.copies = [];
  recoveryStatus.unavailable = false;
}
