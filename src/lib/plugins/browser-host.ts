/**
 * The plugin host interfaces for builds without the Rust backend.
 *
 * The app runs plugin components in Wasmtime against the host in
 * `src-tauri/plugin-runtime`. The browser runs the same component bytes,
 * transpiled by jco (`scripts/browser/plugin-components.mjs`), against these
 * imports. They answer as the Rust host does: `clock` follows `dates.rs`,
 * `markdown` follows `markdown.rs`, and permissions, refusals and their
 * messages follow `host.rs`. Storage works on a copy of the plugin's files
 * (`browser-storage.ts`), and `batch` runs commands through these same
 * imports (`browser-batch.ts`). The only native tool is the one the browser
 * stands in for, Typst's compiler (`browser-tools.ts`).
 */

import { executeBatch, type BatchCommand } from './browser-batch';
import { MAX_STORAGE_FILE_BYTES, type PluginFiles } from './browser-storage';
import type { ToolRunner, ToolRunOptions } from './browser-tools';

/** `types.note-meta`, as jco lifts and lowers it. */
export interface HostNote {
  id: string;
  title: string;
  tags: string[];
  kind: string;
  folderId: string | undefined;
  folderPath: string;
  created: string;
  modified: string;
}

/** `notes.note-query`, as jco lifts it. */
export interface HostNoteQuery {
  folder?: { tag: 'root' } | { tag: 'folder'; val: string };
  days?: { first: string; last: string };
  titles?: string[];
  limit?: number;
}

/** A page of the ink note a call is about, as `ink.pages` returns it. */
export interface HostInkPage {
  id: string;
  signature: string;
  hasStrokes: boolean;
  recognized?: { text: string; signature: string; plugin: string };
}

/**
 * The ink note a call is about: a note event's note, or a job's note and
 * page. `note` is absent when it is not an ink note outside the trash.
 */
export interface HostInkSubject {
  noteId: string;
  pageId?: string;
  note?: {
    editable: boolean;
    pages: HostInkPage[];
    rendered?: { png: Uint8Array; signature: string };
  };
}

/**
 * The calling plugin's data on the note a call is about. `note` is absent
 * when it is not a note outside the trash.
 */
export interface HostNoteDataSubject {
  noteId: string;
  note?: {
    editable: boolean;
    /** Key to JSON text. */
    entries: Record<string, string>;
  };
}

/** What one call may reach, decided before the plugin starts. */
export interface HostCall {
  pluginId: string;
  granted: readonly string[];
  /** The snapshot behind `notes.*`. Empty unless `notes.read` was granted. */
  notes: HostNote[];
  /** Ids under the manifest's `contributes.nativeTools`. */
  nativeTools: readonly string[];
  /**
   * The declared tools the browser stands in for, by id, with the binary
   * name it provides them as. Only for a call granted `nativeTools.runDeclared`.
   */
  browserTools?: Record<string, string>;
  /** The snapshot behind `ink.*`, for a call about an ink note. */
  ink?: HostInkSubject;
  /** Whether the plugin is this device's active recognizer. */
  activeRecognizer?: boolean;
  /** The snapshot behind `note-data.*`, for a call about one note. */
  noteData?: HostNoteDataSubject;
  /**
   * The snapshot behind `note-data.find`, ordered by key, value and note.
   * Empty unless `noteData.read` was granted.
   */
  noteIndex?: { noteId: string; key: string; json: string }[];
  /**
   * The OPFS directory of the vault, whose `plugin-data/<plugin id>` holds the
   * plugin's files. Absent where there is none, and storage is unavailable.
   */
  dataDirectory?: string;
}

/** `jobs.job` as the host stores it once the call returns. */
export interface HostQueuedJob {
  dedupeKey: string;
  payload: string;
  prepare: string;
  continuation: string;
  noteId?: string;
  pageId?: string;
}

/** What a call asked for, applied by the host after it returns. */
export interface HostEffects {
  jobs: HostQueuedJob[];
  texts: { noteId: string; pageId: string; signature: string; text: string }[];
  /** In the order they were made; a null value deletes the key. */
  noteData?: { noteId: string; key: string; value: string | null }[];
}

/** `MAX_JOB_PAYLOAD_BYTES`, `MAX_JOBS_PER_CALL` and the text cap in host.rs. */
const MAX_JOB_PAYLOAD_BYTES = 16 * 1024;
const MAX_JOBS_PER_CALL = 1000;
const MAX_RECOGNIZED_TEXT_BYTES = 64 * 1024;
const OTHER_NOTE = 'ink calls reach only the note this call is about';
/** `MAX_NOTE_DATA_BYTES` and `MAX_NOTE_DATA_KEY_BYTES` in host.rs. */
const MAX_NOTE_DATA_BYTES = 64 * 1024;
const MAX_NOTE_DATA_KEY_BYTES = 512;
/** `MAX_FINDABLE_STRING_BYTES` in host.rs. */
const MAX_FINDABLE_STRING_BYTES = 255;

const LONE_SURROGATE = /\p{Surrogate}/u;

/**
 * JSON as serde_json reads it: a number past the largest double and an escaped
 * lone surrogate, which `JSON.parse` takes, are errors.
 */
function parseJson(text: string): unknown {
  return JSON.parse(text, (key, value: unknown) => {
    if (
      value === Infinity ||
      value === -Infinity ||
      LONE_SURROGATE.test(key) ||
      (typeof value === 'string' && LONE_SURROGATE.test(value))
    )
      throw new SyntaxError('not JSON to the Rust host');
    return value;
  });
}

/** A value `note-data.find` can find, or undefined. */
function findable(json: string): number | string | undefined {
  let value: unknown;
  try {
    value = parseJson(json);
  } catch {
    return undefined;
  }
  if (typeof value === 'number') return value;
  if (
    typeof value === 'string' &&
    utf8Length(value) <= MAX_FINDABLE_STRING_BYTES
  )
    return value;
  return undefined;
}

/** `Findable`'s order in host.rs: numbers first, strings by UTF-8 bytes. */
function compareFindable(a: number | string, b: number | string): number {
  if (typeof a === 'number' || typeof b === 'number') {
    if (typeof a !== typeof b) return typeof a === 'number' ? -1 : 1;
    return (a as number) - (b as number);
  }
  const x = new TextEncoder().encode(a);
  const y = new TextEncoder().encode(b);
  for (let i = 0; i < Math.min(x.length, y.length); i++)
    if (x[i] !== y[i]) return x[i] - y[i];
  return x.length - y.length;
}
const OTHER_NOTE_DATA =
  'note data calls reach only the note this call is about';

type ErrorTag = 'denied' | 'invalid' | 'unavailable' | 'failed';
type TimeUnit =
  | 'second'
  | 'minute'
  | 'hour'
  | 'day'
  | 'week'
  | 'month'
  | 'year';
type LogLevel = 'debug' | 'info' | 'warn' | 'error';

const MAX_RANDOM_BYTES = 64 * 1024;
const INVALID_DATE = 'date input must be an RFC3339 string or epoch seconds';
const OUT_OF_RANGE = 'date shift is out of range';
const NO_DATA_DIRECTORY = 'this plugin has no data directory';

/** A WIT `error` value. jco lowers a thrown object's `payload` into `err`. */
function refuse(tag: ErrorTag, val: string): never {
  throw Object.assign(new Error(val), { payload: { tag, val } });
}

const RFC3339 =
  /^(\d{4})-(\d{2})-(\d{2})[Tt ](\d{2}):(\d{2}):(\d{2})(?:\.(\d+))?(?:([Zz])|([+-])(\d{2}):(\d{2}))$/;

function daysInMonth(year: number, month: number): number {
  if ([1, 3, 5, 7, 8, 10, 12].includes(month)) return 31;
  if ([4, 6, 9, 11].includes(month)) return 30;
  if (month !== 2) return 30;
  return (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0 ? 29 : 28;
}

const isRealDay = (year: number, month: number, day: number) =>
  month >= 1 && month <= 12 && day >= 1 && day <= daysInMonth(year, month);

/** chrono's `parse_from_rfc3339`, which refuses what `Date` would roll over. */
export function parseRfc3339(input: string): Date {
  const m = RFC3339.exec(input);
  if (!m) refuse('invalid', INVALID_DATE);
  const [year, month, day, hour, minute, second] = m.slice(1, 7).map(Number);
  const offsetHours = Number(m[10] ?? 0);
  const offsetMinutes = Number(m[11] ?? 0);
  if (
    !isRealDay(year, month, day) ||
    hour > 23 ||
    minute > 59 ||
    second > 59 ||
    offsetHours > 23 ||
    offsetMinutes > 59
  )
    refuse('invalid', INVALID_DATE);
  const ms = Number((m[7] ?? '').padEnd(3, '0').slice(0, 3));
  const date = new Date(0);
  date.setUTCFullYear(year, month - 1, day);
  date.setUTCHours(hour, minute, second, ms);
  const offset = (offsetHours * 60 + offsetMinutes) * (m[9] === '-' ? -1 : 1);
  return new Date(date.getTime() - offset * 60_000);
}

const pad2 = (value: number) => String(value).padStart(2, '0');

/** chrono's `to_rfc3339` for a local time: always an offset, never `Z`. */
export function toRfc3339(date: Date): string {
  const offset = -date.getTimezoneOffset();
  const abs = Math.abs(offset);
  const ms = date.getMilliseconds();
  return (
    `${String(date.getFullYear()).padStart(4, '0')}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())}` +
    `T${pad2(date.getHours())}:${pad2(date.getMinutes())}:${pad2(date.getSeconds())}` +
    (ms === 0 ? '' : `.${String(ms).padStart(3, '0')}`) +
    `${offset < 0 ? '-' : '+'}${pad2(Math.floor(abs / 60))}:${pad2(abs % 60)}`
  );
}

function addMonths(date: Date, months: number): Date {
  const total = date.getFullYear() * 12 + date.getMonth() + months;
  const year = Math.floor(total / 12);
  const month0 = total - year * 12;
  const day = Math.min(date.getDate(), daysInMonth(year, month0 + 1));
  const [hours, minutes, seconds] = [
    date.getHours(),
    date.getMinutes(),
    date.getSeconds()
  ];
  // `setFullYear` rather than the constructor, which maps years 0-99 to 19xx.
  const out = new Date(2000, 0, 1, hours, minutes, seconds);
  out.setFullYear(year, month0, day);
  out.setHours(hours, minutes, seconds, 0);
  if (Number.isNaN(out.getTime())) refuse('invalid', OUT_OF_RANGE);
  // A local time skipped by a DST change has no single answer. The host keeps
  // the original time rather than guessing.
  if (
    out.getFullYear() !== year ||
    out.getMonth() !== month0 ||
    out.getDate() !== day ||
    out.getHours() !== hours ||
    out.getMinutes() !== minutes
  )
    return date;
  return out;
}

const UNIT_MS: Record<Exclude<TimeUnit, 'month' | 'year'>, number> = {
  week: 7 * 86_400_000,
  day: 86_400_000,
  hour: 3_600_000,
  minute: 60_000,
  second: 1_000
};

/** `dates::add`: months and years clamp the day to the target month's length. */
export function clockAdd(date: Date, amount: number, unit: TimeUnit): Date {
  if (unit === 'month' || unit === 'year')
    return addMonths(date, unit === 'year' ? amount * 12 : amount);
  const out = new Date(date.getTime() + amount * UNIT_MS[unit]);
  if (!Number.isFinite(amount) || Number.isNaN(out.getTime()))
    refuse('invalid', OUT_OF_RANGE);
  return out;
}

// English month and weekday names, moment's default locale.
const MONTHS = [
  'January',
  'February',
  'March',
  'April',
  'May',
  'June',
  'July',
  'August',
  'September',
  'October',
  'November',
  'December'
];
const MONTHS_SHORT = MONTHS.map((month) => month.slice(0, 3));
const WEEKDAYS = [
  'Sunday',
  'Monday',
  'Tuesday',
  'Wednesday',
  'Thursday',
  'Friday',
  'Saturday'
];
const WEEKDAYS_SHORT = WEEKDAYS.map((day) => day.slice(0, 3));

// The app ships only `en` and `de`, so a locale that starts with "de" selects
// these and anything else falls back to English.
const MONTHS_DE = [
  'Januar',
  'Februar',
  'März',
  'April',
  'Mai',
  'Juni',
  'Juli',
  'August',
  'September',
  'Oktober',
  'November',
  'Dezember'
];
const MONTHS_SHORT_DE = [
  'Jan',
  'Feb',
  'Mär',
  'Apr',
  'Mai',
  'Jun',
  'Jul',
  'Aug',
  'Sep',
  'Okt',
  'Nov',
  'Dez'
];
const WEEKDAYS_DE = [
  'Sonntag',
  'Montag',
  'Dienstag',
  'Mittwoch',
  'Donnerstag',
  'Freitag',
  'Samstag'
];
const WEEKDAYS_SHORT_DE = ['So', 'Mo', 'Di', 'Mi', 'Do', 'Fr', 'Sa'];

// Tried longest first at each position.
const TOKENS = [
  'YYYY',
  'YY',
  'MMMM',
  'MMM',
  'MM',
  'M',
  'DD',
  'D',
  'dddd',
  'ddd',
  'HH',
  'H',
  'hh',
  'h',
  'mm',
  'm',
  'ss',
  's',
  'A',
  'a'
];

/** `dates::format`: moment-style tokens and `[escaped]` literals, local time. */
export function clockFormat(
  date: Date,
  pattern: string,
  locale = 'en'
): string {
  const german = locale.startsWith('de');
  const months = german ? MONTHS_DE : MONTHS;
  const monthsShort = german ? MONTHS_SHORT_DE : MONTHS_SHORT;
  const weekdays = german ? WEEKDAYS_DE : WEEKDAYS;
  const weekdaysShort = german ? WEEKDAYS_SHORT_DE : WEEKDAYS_SHORT;
  const month0 = date.getMonth();
  const h24 = date.getHours();
  const h12 = h24 % 12 === 0 ? 12 : h24 % 12;
  const value = (token: string): string => {
    switch (token) {
      case 'YYYY':
        return String(date.getFullYear());
      case 'YY':
        return pad2(((date.getFullYear() % 100) + 100) % 100);
      case 'MMMM':
        return months[month0];
      case 'MMM':
        return monthsShort[month0];
      case 'MM':
        return pad2(month0 + 1);
      case 'M':
        return String(month0 + 1);
      case 'DD':
        return pad2(date.getDate());
      case 'D':
        return String(date.getDate());
      case 'dddd':
        return weekdays[date.getDay()];
      case 'ddd':
        return weekdaysShort[date.getDay()];
      case 'HH':
        return pad2(h24);
      case 'H':
        return String(h24);
      case 'hh':
        return pad2(h12);
      case 'h':
        return String(h12);
      case 'mm':
        return pad2(date.getMinutes());
      case 'm':
        return String(date.getMinutes());
      case 'ss':
        return pad2(date.getSeconds());
      case 's':
        return String(date.getSeconds());
      case 'A':
        return h24 < 12 ? 'AM' : 'PM';
      default:
        return h24 < 12 ? 'am' : 'pm';
    }
  };
  const chars = Array.from(pattern);
  let out = '';
  let i = 0;
  outer: while (i < chars.length) {
    // `[literal]` is copied up to the next `]`.
    if (chars[i] === '[') {
      let j = i + 1;
      while (j < chars.length && chars[j] !== ']') out += chars[j++];
      i = j < chars.length ? j + 1 : j;
      continue;
    }
    for (const token of TOKENS) {
      if (chars.slice(i, i + token.length).join('') === token) {
        out += value(token);
        i += token.length;
        continue outer;
      }
    }
    out += chars[i++];
  }
  return out;
}

/** Rust's `str` order: by code point (UTF-8 bytes), where JS `<` uses UTF-16 units. */
function compareCodePoints(a: string, b: string): number {
  const left = Array.from(a);
  const right = Array.from(b);
  for (let i = 0; i < Math.min(left.length, right.length); i++) {
    const diff = left[i].codePointAt(0)! - right[i].codePointAt(0)!;
    if (diff !== 0) return diff;
  }
  return left.length - right.length;
}

/** serde_json's compact output, whose objects are key-sorted maps. */
function sortedJson(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(sortedJson).join(',')}]`;
  if (value && typeof value === 'object') {
    const record = value as Record<string, unknown>;
    return `{${Object.keys(record)
      .sort(compareCodePoints)
      .map((key) => `${JSON.stringify(key)}:${sortedJson(record[key])}`)
      .join(',')}}`;
  }
  return JSON.stringify(value);
}

function yamlScalar(value: unknown): string {
  if (typeof value === 'string')
    return `"${value.replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/\n/g, '\\n')}"`;
  if (value === null) return '';
  if (typeof value === 'boolean' || typeof value === 'number')
    return String(value);
  return sortedJson(value);
}

/** `markdown::frontmatter`. */
export function frontmatter(fieldsJson: string): string {
  let fields: unknown;
  try {
    fields = parseJson(fieldsJson);
  } catch (error) {
    refuse(
      'invalid',
      `frontmatter: invalid JSON: ${error instanceof Error ? error.message : String(error)}`
    );
  }
  if (!fields || typeof fields !== 'object' || Array.isArray(fields))
    refuse('invalid', 'frontmatter expects an object');
  const record = fields as Record<string, unknown>;
  let out = '---\n';
  for (const key of Object.keys(record).sort(compareCodePoints)) {
    const value = record[key];
    if (Array.isArray(value)) {
      out += `${key}:\n`;
      for (const item of value) out += `  - ${yamlScalar(item)}\n`;
    } else {
      out += `${key}: ${yamlScalar(value)}\n`;
    }
  }
  return `${out}---\n`;
}

/** `runtime.uuid`. `randomUUID` needs a secure context, which plain HTTP lacks. */
export function newUuid(): string {
  // Typed as always present, but missing outside secure contexts.
  if (typeof crypto.randomUUID === 'function') return crypto.randomUUID();
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join(
    ''
  );
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

const DAY = /^(\d{4})-(\d{2})-(\d{2})$/;

/** A `YYYY-MM-DD` that names a real day, refused as `notes_query` refuses it. */
function queryDay(value: string): string {
  const m = DAY.exec(value);
  if (!m || !isRealDay(+m[1], +m[2], +m[3]))
    refuse('invalid', `notes.query: '${value}' is not a YYYY-MM-DD day`);
  return value;
}

/** A timestamp's local `YYYY-MM-DD`, or empty when it doesn't parse. */
function localDay(timestamp: string): string {
  let date: Date;
  try {
    date = parseRfc3339(timestamp);
  } catch {
    return '';
  }
  return `${String(date.getFullYear()).padStart(4, '0')}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())}`;
}

/** The time a timestamp names, or `-Infinity` when it doesn't parse. */
function instant(timestamp: string): number {
  try {
    return parseRfc3339(timestamp).getTime();
  } catch {
    return -Infinity;
  }
}

/** The nanoseconds past the millisecond, which a `Date` drops. */
function subMillis(timestamp: string): number {
  const fraction = RFC3339.exec(timestamp)?.[7] ?? '';
  return Number(fraction.padEnd(9, '0').slice(3, 9));
}

/** `notes_query`: every filter given must match, newest edit first. */
export function queryNotes(notes: readonly HostNote[], query: HostNoteQuery) {
  // Padded days compare in calendar order as strings.
  const range = query.days && {
    first: queryDay(query.days.first),
    last: queryDay(query.days.last)
  };
  const titles = query.titles && new Set(query.titles);
  const folder = query.folder;
  const inRange = (day: string) =>
    day !== '' && day >= range!.first && day <= range!.last;
  const matches = notes.flatMap((note) => {
    if (titles && !titles.has(note.title)) return [];
    if (folder?.tag === 'root' && note.folderId !== undefined) return [];
    if (folder?.tag === 'folder' && note.folderId !== folder.val) return [];
    const createdDay = localDay(note.created);
    const modifiedDay = localDay(note.modified);
    if (range && !inRange(createdDay) && !inRange(modifiedDay)) return [];
    const { modified } = note;
    return [
      {
        note,
        createdDay,
        modifiedDay,
        at: instant(modified),
        sub: subMillis(modified)
      }
    ];
  });
  // Two unparseable times subtract to NaN, which falls through.
  matches.sort((a, b) => b.at - a.at || b.sub - a.sub);
  return matches
    .slice(0, query.limit ?? matches.length)
    .map(({ note, createdDay, modifiedDay }) => ({
      note,
      createdDay,
      modifiedDay
    }));
}

/** `notes_count_by_day`: a note counts once on each day it was created or edited. */
export function countNotesByDay(
  notes: readonly HostNote[],
  days: { first: string; last: string }
) {
  const first = queryDay(days.first);
  const last = queryDay(days.last);
  const counts = new Map<string, number>();
  for (const note of notes) {
    for (const day of new Set([
      localDay(note.created),
      localDay(note.modified)
    ]))
      if (day !== '' && day >= first && day <= last)
        counts.set(day, (counts.get(day) ?? 0) + 1);
  }
  return [...counts.keys()]
    .sort()
    .map((day) => ({ day, notes: counts.get(day)! }));
}

const utf8Length = (text: string) => new TextEncoder().encode(text).length;

/** A WIT `ink.write-error` value. */
function refuseWrite(tag: string, val?: string): never {
  throw Object.assign(new Error(val ?? tag), {
    payload: val === undefined ? { tag } : { tag, val }
  });
}

/** The import object for one call, keyed the way jco's bindings look it up. */
export function browserHostImports(
  call: HostCall,
  effects: HostEffects = { jobs: [], texts: [] },
  files?: PluginFiles,
  tools: ReadonlyMap<string, ToolRunner> = new Map()
): Record<string, Record<string, unknown>> {
  const granted = new Set(call.granted);
  const inkNote = (note: string) => {
    need('ink.read');
    if (call.ink?.noteId !== note) refuse('invalid', OTHER_NOTE);
    if (!call.ink.note) refuse('unavailable', `${note} is not an ink note`);
    return call.ink.note;
  };
  const need = (permission: string) => {
    if (!granted.has(permission)) refuse('denied', permission);
  };
  // This call's view: the snapshot with its own writes applied.
  const dataNote = call.noteData?.note
    ? {
        ...call.noteData.note,
        entries: new Map(Object.entries(call.noteData.note.entries))
      }
    : undefined;
  const noteData = (permission: string, note: string) => {
    need(permission);
    if (call.noteData?.noteId !== note) refuse('invalid', OTHER_NOTE_DATA);
    if (!dataNote)
      refuse('unavailable', `${note} is not a note outside the trash`);
    return dataNote;
  };
  const writeNoteData = (note: string, key: string, value: string | null) => {
    const name = value === null ? 'note-data.delete' : 'note-data.set';
    const data = noteData('noteData.write', note);
    if (key === '' || utf8Length(key) > MAX_NOTE_DATA_KEY_BYTES)
      refuse(
        'invalid',
        `${name}: a key must be 1 to ${MAX_NOTE_DATA_KEY_BYTES} bytes`
      );
    if (value !== null) {
      try {
        parseJson(value);
      } catch {
        refuse('invalid', `${name}: the value is not JSON`);
      }
    } else if (!data.entries.has(key)) return;
    if (!data.editable)
      refuse(
        'unavailable',
        `${note} is in a shared folder this account may not edit`
      );
    const sizeOf = (entries: Map<string, string>) =>
      [...entries].reduce(
        (sum, [k, v]) => sum + utf8Length(k) + utf8Length(v),
        0
      );
    const entries = new Map(data.entries);
    if (value === null) entries.delete(key);
    else entries.set(key, value);
    const size = sizeOf(entries);
    // Data a merge took past the cap may still shrink.
    if (size > MAX_NOTE_DATA_BYTES && size > sizeOf(data.entries))
      refuse(
        'invalid',
        `${name}: the plugin's data on this note would be ${size} bytes, more than the ${MAX_NOTE_DATA_BYTES} allowed`
      );
    data.entries = entries;
    (effects.noteData ??= []).push({ noteId: note, key, value });
  };
  const storage = (permission: string) => {
    need(permission);
    if (!files) refuse('unavailable', NO_DATA_DIRECTORY);
    return files;
  };
  const imports: Record<string, Record<string, unknown>> = {
    'mindstream:plugin/types': {},
    'mindstream:plugin/runtime': {
      log(level: LogLevel, message: string) {
        console[level](`[plugin ${call.pluginId}] ${message}`);
      },
      uuid: newUuid,
      randomBytes(len: number) {
        // A trap here, as in the app, and an execution failure in a batch.
        if (len > MAX_RANDOM_BYTES)
          refuse(
            'invalid',
            `random-bytes: at most ${MAX_RANDOM_BYTES} bytes per call`
          );
        return crypto.getRandomValues(new Uint8Array(len));
      },
      hasPermission: (permission: string) => granted.has(permission)
    },
    'mindstream:plugin/clock': {
      nowMillis: () => BigInt(Date.now()),
      now: () => toRfc3339(new Date()),
      format: (timestamp: string, pattern: string, locale?: string) =>
        clockFormat(parseRfc3339(timestamp), pattern, locale ?? 'en'),
      add: (timestamp: string, amount: bigint, unit: TimeUnit) =>
        toRfc3339(clockAdd(parseRfc3339(timestamp), Number(amount), unit))
    },
    'mindstream:plugin/markdown': { frontmatter },
    'mindstream:plugin/notes': {
      all() {
        need('notes.read');
        return call.notes;
      },
      get(id: string) {
        need('notes.read');
        return call.notes.find((note) => note.id === id);
      },
      query(filter: HostNoteQuery) {
        need('notes.read');
        return queryNotes(call.notes, filter);
      },
      countByDay(days: { first: string; last: string }) {
        need('notes.read');
        return countNotesByDay(call.notes, days);
      }
    },
    'mindstream:plugin/storage': {
      read: (path: string) => storage('pluginStorage.read').read(path),
      list: (path: string) => storage('pluginStorage.read').list(path),
      write(path: string, contents: string) {
        need('pluginStorage.write');
        if (utf8Length(contents) > MAX_STORAGE_FILE_BYTES)
          refuse(
            'invalid',
            `storage.write: '${path}' exceeds ${MAX_STORAGE_FILE_BYTES} bytes`
          );
        storage('pluginStorage.write').write(path, contents);
      },
      delete: (path: string) => storage('pluginStorage.write').delete(path)
    },
    'mindstream:plugin/jobs': {
      queue(job: {
        dedupeKey: string;
        payload: string;
        prepare: string;
        continuation: string;
        note?: string;
        page?: string;
      }) {
        const bytes = utf8Length(job.payload);
        if (bytes > MAX_JOB_PAYLOAD_BYTES)
          refuse(
            'invalid',
            `jobs.queue: the payload is ${bytes} bytes, more than the ${MAX_JOB_PAYLOAD_BYTES} allowed`
          );
        try {
          parseJson(job.payload);
        } catch {
          refuse('invalid', 'jobs.queue: the payload is not JSON');
        }
        if (job.dedupeKey === '' || utf8Length(job.dedupeKey) > 512)
          refuse(
            'invalid',
            'jobs.queue: the dedupe key must be 1 to 512 bytes'
          );
        if (job.prepare === '' || job.continuation === '')
          refuse(
            'invalid',
            'jobs.queue: a job needs a prepare and a continuation export'
          );
        if (job.page !== undefined && job.note === undefined)
          refuse('invalid', 'jobs.queue: a page needs its note');
        if (effects.jobs.length >= MAX_JOBS_PER_CALL)
          refuse(
            'invalid',
            `jobs.queue: at most ${MAX_JOBS_PER_CALL} jobs per call`
          );
        effects.jobs.push({
          dedupeKey: job.dedupeKey,
          payload: job.payload,
          prepare: job.prepare,
          continuation: job.continuation,
          noteId: job.note,
          pageId: job.page
        });
      }
    },
    'mindstream:plugin/ink': {
      pages(note: string) {
        const ink = inkNote(note);
        return { editable: ink.editable, pages: ink.pages };
      },
      renderPage(note: string, page: string) {
        const ink = inkNote(note);
        if (call.ink?.pageId !== page)
          refuse(
            'invalid',
            "ink.render-page: only the job's own page can be rendered"
          );
        return ink.rendered;
      },
      setRecognizedText(
        note: string,
        page: string,
        signature: string,
        text: string
      ) {
        if (!granted.has('ink.writeRecognizedText'))
          refuseWrite('denied', 'ink.writeRecognizedText');
        let ink;
        try {
          ink = inkNote(note);
        } catch (error) {
          const payload = (error as { payload?: { tag: string; val: string } })
            .payload;
          if (payload?.tag === 'denied') refuseWrite('denied', payload.val);
          refuseWrite('invalid', payload?.val ?? String(error));
        }
        const bytes = utf8Length(text);
        if (bytes > MAX_RECOGNIZED_TEXT_BYTES)
          refuseWrite(
            'invalid',
            `ink.set-recognized-text: the text is ${bytes} bytes, more than the ${MAX_RECOGNIZED_TEXT_BYTES} allowed`
          );
        if (!call.activeRecognizer) refuseWrite('not-active-recognizer');
        if (!ink.editable) refuseWrite('read-only');
        if (
          !ink.pages.some(
            (p) => p.id === page && p.hasStrokes && p.signature === signature
          )
        )
          refuseWrite('stale');
        effects.texts = effects.texts.filter(
          (w) => !(w.noteId === note && w.pageId === page)
        );
        effects.texts.push({ noteId: note, pageId: page, signature, text });
      },
      isActiveRecognizer: () => call.activeRecognizer ?? false
    },
    'mindstream:plugin/note-data': {
      get(note: string, key: string) {
        return noteData('noteData.read', note).entries.get(key);
      },
      keys: (note: string) =>
        [...noteData('noteData.read', note).entries.keys()].sort(),
      set: (note: string, key: string, value: string) =>
        writeNoteData(note, key, value),
      delete: (note: string, key: string) => writeNoteData(note, key, null),
      find(key: string, first: string, last: string) {
        need('noteData.read');
        const bound = (json: string, name: string) =>
          findable(json) ??
          refuse(
            'invalid',
            `note-data.find: ${name} must be a JSON number or a string of at most ${MAX_FINDABLE_STRING_BYTES} bytes`
          );
        const low = bound(first, 'first');
        const high = bound(last, 'last');
        return (call.noteIndex ?? [])
          .filter((entry) => {
            if (entry.key !== key) return false;
            const value = findable(entry.json);
            return (
              value !== undefined &&
              compareFindable(low, value) <= 0 &&
              compareFindable(value, high) <= 0
            );
          })
          .map((entry) => ({ note: entry.noteId, value: entry.json }));
      }
    },
    'mindstream:plugin/native-tools': {
      available(toolId: string) {
        need('nativeTools.runDeclared');
        return tools.has(toolId);
      },
      run(toolId: string, options: ToolRunOptions) {
        need('nativeTools.runDeclared');
        if (!call.nativeTools.includes(toolId))
          refuse('invalid', `tool '${toolId}' is not declared in the manifest`);
        const tool = tools.get(toolId);
        if (!tool) refuse('unavailable', `tool '${toolId}' is not available`);
        return tool(options);
      }
    }
  };
  imports['mindstream:plugin/batch'] = {
    execute: (commands: BatchCommand[]) =>
      executeBatch(imports as never, commands)
  };
  return imports;
}
