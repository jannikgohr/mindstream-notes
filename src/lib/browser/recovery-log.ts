import { base64ToBytes, bytesToBase64 } from '../editor/base64';
import { browserRecoveryNamespace } from './vaults';

/** Browsers rewrite a whole localStorage value to extend it, so appended
 * updates go into parts of about this many characters. */
const PART = 8 * 1024;
/** Appended characters after which a log starts over from a full copy. */
const LIMIT = 256 * 1024;

const partKey = (id: string, part: number) =>
  `${browserRecoveryNamespace().log}${id}:${part}`;

/**
 * The Yjs updates that make up one unsaved document, in localStorage. Part 0
 * is the document's full state; the parts after it hold the edits since.
 */
export class UpdateLog {
  readonly id = crypto.randomUUID();
  private part = 0;
  private text = '';
  private appended = 0;
  private limit = LIMIT;

  /** Throws when the state does not fit, leaving nothing behind. */
  constructor(state: Uint8Array) {
    localStorage.setItem(partKey(this.id, 0), bytesToBase64(state));
  }

  append(update: Uint8Array): void {
    const added = bytesToBase64(update);
    const joins = this.part > 0 && this.text.length + added.length < PART;
    const part = joins ? this.part : this.part + 1;
    const text = joins ? `${this.text},${added}` : added;
    localStorage.setItem(partKey(this.id, part), text);
    this.part = part;
    this.text = text;
    this.appended += added.length;
  }

  get full(): boolean {
    return this.appended > this.limit;
  }

  /** There was no room to start over. The log stays good as it is. */
  extend(): void {
    this.limit *= 2;
  }
}

/** The log's parts as stored, oldest first. */
export function readLog(id: string): string[] {
  const parts: string[] = [];
  for (;;) {
    const text = localStorage.getItem(partKey(id, parts.length));
    if (text === null) return parts;
    parts.push(text);
  }
}

export function logUpdates(parts: string[]): Uint8Array[] {
  return parts.flatMap((part) => part.split(',').map(base64ToBytes));
}

export function removeLog(id: string): void {
  for (let part = 0; localStorage.getItem(partKey(id, part)) !== null; part++)
    localStorage.removeItem(partKey(id, part));
}

/** Remove what a tab that died between two writes left without a draft. */
export function removeLogsExcept(ids: Set<string>): void {
  const { log } = browserRecoveryNamespace();
  for (const key of Object.keys(localStorage))
    if (key.startsWith(log) && !ids.has(key.slice(log.length).split(':')[0]))
      localStorage.removeItem(key);
}
