import { createBatchHost } from './mock-batch.js';
// The host interfaces, implemented in JavaScript for testing a plugin in Node.
//
// This mirrors what the app's Rust host does (src-tauri/plugin-runtime): the
// same permission checks, the same storage path rules and size limit, the
// same date tokens and frontmatter output. It does not enforce time or memory
// limits; run the plugin in the app or the conformance runner for those.

import { randomBytes as nodeRandomBytes, randomUUID } from 'node:crypto';

export const MAX_STORAGE_FILE_BYTES = 4 * 1024 * 1024;
export const MAX_RANDOM_BYTES = 65536;

/** A WIT `err` value, thrown the way transpiled components expect. */
function refuse(tag, val) {
  // A plain object with `payload`: the bindings turn it into the `err` case.
  throw { payload: { tag, val } };
}

const MONTHS = {
  en: [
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
  ],
  de: [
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
  ]
};
const MONTHS_SHORT = {
  en: [
    'Jan',
    'Feb',
    'Mar',
    'Apr',
    'May',
    'Jun',
    'Jul',
    'Aug',
    'Sep',
    'Oct',
    'Nov',
    'Dec'
  ],
  de: [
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
  ]
};
const WEEKDAYS = {
  en: [
    'Sunday',
    'Monday',
    'Tuesday',
    'Wednesday',
    'Thursday',
    'Friday',
    'Saturday'
  ],
  de: [
    'Sonntag',
    'Montag',
    'Dienstag',
    'Mittwoch',
    'Donnerstag',
    'Freitag',
    'Samstag'
  ]
};
const WEEKDAYS_SHORT = {
  en: ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'],
  de: ['So', 'Mo', 'Di', 'Mi', 'Do', 'Fr', 'Sa']
};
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

const pad = (n, width = 2) => String(n).padStart(width, '0');

/** Calendar fields of `date` in the zone the host is pretending to be in. */
function fields(date, utc) {
  return utc
    ? {
        y: date.getUTCFullYear(),
        mo: date.getUTCMonth(),
        d: date.getUTCDate(),
        wd: date.getUTCDay(),
        h: date.getUTCHours(),
        mi: date.getUTCMinutes(),
        s: date.getUTCSeconds()
      }
    : {
        y: date.getFullYear(),
        mo: date.getMonth(),
        d: date.getDate(),
        wd: date.getDay(),
        h: date.getHours(),
        mi: date.getMinutes(),
        s: date.getSeconds()
      };
}

/** The host's moment-style formatter (`dates::format` in the runtime). */
export function formatDate(date, pattern, locale, utc) {
  const lang = (locale ?? 'en').startsWith('de') ? 'de' : 'en';
  const f = fields(date, utc);
  const h12 = f.h % 12 === 0 ? 12 : f.h % 12;
  const values = {
    YYYY: String(f.y),
    YY: pad(((f.y % 100) + 100) % 100),
    MMMM: MONTHS[lang][f.mo],
    MMM: MONTHS_SHORT[lang][f.mo],
    MM: pad(f.mo + 1),
    M: String(f.mo + 1),
    DD: pad(f.d),
    D: String(f.d),
    dddd: WEEKDAYS[lang][f.wd],
    ddd: WEEKDAYS_SHORT[lang][f.wd],
    HH: pad(f.h),
    H: String(f.h),
    hh: pad(h12),
    h: String(h12),
    mm: pad(f.mi),
    m: String(f.mi),
    ss: pad(f.s),
    s: String(f.s),
    A: f.h < 12 ? 'AM' : 'PM',
    a: f.h < 12 ? 'am' : 'pm'
  };
  const chars = [...pattern];
  let out = '';
  let i = 0;
  outer: while (i < chars.length) {
    if (chars[i] === '[') {
      let j = i + 1;
      while (j < chars.length && chars[j] !== ']') out += chars[j++];
      i = j < chars.length ? j + 1 : j;
      continue;
    }
    for (const token of TOKENS) {
      if (chars.slice(i, i + token.length).join('') === token) {
        out += values[token];
        i += token.length;
        continue outer;
      }
    }
    out += chars[i++];
  }
  return out;
}

/** RFC 3339 with the offset of the zone the host is pretending to be in. */
export function rfc3339(date, utc) {
  const offset = utc ? 0 : -date.getTimezoneOffset();
  const local = new Date(date.getTime() + offset * 60000);
  const sign = offset >= 0 ? '+' : '-';
  const abs = Math.abs(offset);
  const iso = local.toISOString().replace(/\.\d{3}Z$/, '');
  return `${iso}${sign}${pad(Math.floor(abs / 60))}:${pad(abs % 60)}`;
}

const RFC3339 =
  /^(\d{4}-\d{2}-\d{2})[Tt ](?:[01]\d|2[0-3]):\d{2}:\d{2}(?:\.(\d+))?(?:[Zz]|[+-]\d{2}:\d{2})$/;

/** A `YYYY-MM-DD` that names a day, not one `Date` would roll over. */
function isRealDay(text) {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text);
  if (!m) return false;
  const [year, month, day] = m.slice(1).map(Number);
  const date = new Date(0);
  date.setUTCFullYear(year, month - 1, day);
  return date.getUTCMonth() === month - 1 && date.getUTCDate() === day;
}

function parseTimestamp(timestamp) {
  const m = RFC3339.exec(timestamp);
  const date = m && isRealDay(m[1]) ? new Date(timestamp) : null;
  if (!date || Number.isNaN(date.getTime())) {
    refuse('invalid', 'date input must be an RFC3339 string or epoch seconds');
  }
  return date;
}

/** The nanoseconds past the millisecond, which a `Date` drops. */
function subMillis(timestamp) {
  const fraction = RFC3339.exec(timestamp)?.[2] ?? '';
  return Number(fraction.padEnd(9, '0').slice(3, 9));
}

const LONE_SURROGATE = /\p{Surrogate}/u;

/**
 * JSON as the app reads it: a number past the largest double and an escaped
 * lone surrogate, which `JSON.parse` takes, are errors.
 */
function parseJson(text) {
  return JSON.parse(text, (key, value) => {
    if (
      value === Infinity ||
      value === -Infinity ||
      LONE_SURROGATE.test(key) ||
      (typeof value === 'string' && LONE_SURROGATE.test(value))
    )
      throw new SyntaxError('not JSON to the app');
    return value;
  });
}

const UNIT_MS = {
  second: 1000,
  minute: 60000,
  hour: 3600000,
  day: 86400000,
  week: 604800000
};

/** The host's calendar arithmetic (`dates::add`). */
export function addToDate(date, amount, unit, utc) {
  const out =
    unit in UNIT_MS
      ? // Exact durations, as the host adds them: across a DST change a day is
        // still 24 hours, so the wall-clock time moves.
        new Date(date.getTime() + amount * UNIT_MS[unit])
      : addMonths(date, unit === 'year' ? amount * 12 : amount, utc);
  if (Number.isNaN(out.getTime()))
    refuse('invalid', 'date shift is out of range');
  return out;
}

function addMonths(date, months, utc) {
  const f = fields(date, utc);
  const total = f.y * 12 + f.mo + months;
  const year = Math.floor(total / 12);
  const month = total - year * 12;
  const lastDay = new Date(Date.UTC(year, month + 1, 0)).getUTCDate();
  const day = Math.min(f.d, lastDay);
  if (utc) return new Date(Date.UTC(year, month, day, f.h, f.mi, f.s));
  const out = new Date(year, month, day, f.h, f.mi, f.s);
  // A local time a DST change skips has no answer: the host keeps the original.
  const skipped = out.getHours() !== f.h || out.getMinutes() !== f.mi;
  return skipped && !Number.isNaN(out.getTime()) ? date : out;
}

function yamlScalar(value) {
  if (typeof value === 'string') {
    return `"${value.replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/\n/g, '\\n')}"`;
  }
  if (value === null) return '';
  if (typeof value === 'boolean' || typeof value === 'number')
    return String(value);
  return JSON.stringify(sortKeys(value));
}

function sortKeys(value) {
  if (Array.isArray(value)) return value.map(sortKeys);
  if (value && typeof value === 'object') {
    return Object.fromEntries(
      Object.keys(value)
        .sort()
        .map((k) => [k, sortKeys(value[k])])
    );
  }
  return value;
}

/** The host's frontmatter writer (`markdown::frontmatter`). */
export function frontmatter(fieldsJson) {
  let parsed;
  try {
    parsed = parseJson(fieldsJson);
  } catch (error) {
    refuse('invalid', `frontmatter: invalid JSON: ${error.message}`);
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    refuse('invalid', 'frontmatter expects an object');
  }
  let out = '---\n';
  for (const key of Object.keys(parsed).sort()) {
    const value = parsed[key];
    if (Array.isArray(value)) {
      out += `${key}:\n`;
      for (const item of value) out += `  - ${yamlScalar(item)}\n`;
    } else {
      out += `${key}: ${yamlScalar(value)}\n`;
    }
  }
  return out + '---\n';
}

/** The host's storage path rules (`paths::split_rel_path`). */
export function storageSegments(path, allowEmpty) {
  if (path.startsWith('/') || path.includes('\\')) {
    refuse('invalid', `unsafe plugin storage path '${path}'`);
  }
  const trimmed = path.replace(/^\/+|\/+$/g, '');
  if (trimmed === '') {
    if (allowEmpty) return [];
    refuse('invalid', 'plugin storage path is empty');
  }
  const segments = trimmed.split('/').filter((s) => s !== '');
  for (const segment of segments) {
    if (segment === '.' || segment === '..') {
      refuse('invalid', `unsafe plugin storage path '${path}'`);
    }
    if (!/^[A-Za-z0-9._-]+$/.test(segment)) {
      refuse('invalid', `unsafe plugin storage path segment '${segment}'`);
    }
  }
  return segments;
}

/**
 * Build the import object for a transpiled plugin component.
 *
 * @param {import('./testing.js').HostOptions} options
 */
export function createMockHost(options = {}) {
  const granted = new Set(options.permissions ?? []);
  const utc = options.timeZone === 'UTC';
  const queryDay = (s) => {
    if (!isRealDay(s))
      refuse('invalid', `notes.query: '${s}' is not a YYYY-MM-DD day`);
    return s;
  };
  const localDay = (ts) => {
    try {
      return formatDate(parseTimestamp(ts), 'YYYY-MM-DD', 'en', utc);
    } catch {
      return '';
    }
  };
  const fixedNow =
    options.now === undefined ? undefined : new Date(options.now).getTime();
  const nowMs = () => fixedNow ?? Date.now();
  const files = options.storage ?? new Map();
  const notes = options.notes ?? [];
  const tools = options.tools ?? {};
  const logs = [];

  const need = (permission) => {
    if (!granted.has(permission)) refuse('denied', permission);
  };
  const storageNeed = (permission) => {
    need(permission);
    if (options.dataDirectory === false) {
      refuse('unavailable', 'this plugin has no data directory');
    }
  };
  const key = (path, allowEmpty = false) =>
    storageSegments(path, allowEmpty).join('/');
  const toNote = (n) => ({
    id: n.id,
    title: n.title,
    tags: n.tags ?? [],
    kind: n.kind ?? 'markdown',
    folderId: n.folderId ?? undefined,
    folderPath: n.folderPath ?? '',
    created: n.created ?? '2026-01-01T00:00:00Z',
    modified: n.modified ?? n.created ?? '2026-01-01T00:00:00Z'
  });

  const imports = {
    'mindstream:plugin/types@0.1.0': {},
    'mindstream:plugin/runtime@0.1.0': {
      log(level, message) {
        logs.push({ level, message });
      },
      uuid: () => randomUUID(),
      randomBytes(len) {
        if (len > MAX_RANDOM_BYTES) {
          throw new Error(
            `random-bytes: at most ${MAX_RANDOM_BYTES} bytes per call`
          );
        }
        return new Uint8Array(nodeRandomBytes(len));
      },
      hasPermission: (permission) => granted.has(permission)
    },
    'mindstream:plugin/clock@0.1.0': {
      nowMillis: () => BigInt(nowMs()),
      now: () => rfc3339(new Date(nowMs()), utc),
      format: (timestamp, pattern, locale) =>
        formatDate(parseTimestamp(timestamp), pattern, locale ?? 'en', utc),
      add: (timestamp, amount, unit) =>
        rfc3339(
          addToDate(parseTimestamp(timestamp), Number(amount), unit, utc),
          utc
        )
    },
    'mindstream:plugin/markdown@0.1.0': { frontmatter },
    'mindstream:plugin/notes@0.1.0': {
      all() {
        need('notes.read');
        return notes.map(toNote);
      },
      get(id) {
        need('notes.read');
        const note = notes.find((n) => n.id === id);
        return note ? toNote(note) : undefined;
      },
      query({ folder, days, titles, limit }) {
        need('notes.read');
        const range = days ? [queryDay(days.first), queryDay(days.last)] : null;
        const inside = (d) => d !== '' && range[0] <= d && d <= range[1];
        const matches = notes.map(toNote).flatMap((note) => {
          if (titles && !titles.includes(note.title)) return [];
          if (folder?.tag === 'root' && note.folderId !== undefined) return [];
          if (folder?.tag === 'folder' && note.folderId !== folder.val)
            return [];
          const createdDay = localDay(note.created);
          const modifiedDay = localDay(note.modified);
          if (range && !inside(createdDay) && !inside(modifiedDay)) return [];
          return [{ note, createdDay, modifiedDay }];
        });
        // Newest edit first; unparseable times last.
        const time = (d) => {
          try {
            return parseTimestamp(d.note.modified).getTime();
          } catch {
            return -Infinity;
          }
        };
        const sub = (d) => subMillis(d.note.modified);
        matches.sort((a, b) => time(b) - time(a) || sub(b) - sub(a));
        return limit === undefined || limit === null
          ? matches
          : matches.slice(0, limit);
      },
      countByDay({ first, last }) {
        need('notes.read');
        const range = [queryDay(first), queryDay(last)];
        const inside = (d) => d !== '' && range[0] <= d && d <= range[1];
        const counts = new Map();
        for (const note of notes.map(toNote)) {
          const created = localDay(note.created);
          const modified = localDay(note.modified);
          for (const day of new Set([created, modified]))
            if (inside(day)) counts.set(day, (counts.get(day) ?? 0) + 1);
        }
        return [...counts]
          .sort(([a], [b]) => (a < b ? -1 : 1))
          .map(([day, count]) => ({ day, notes: count }));
      }
    },
    'mindstream:plugin/storage@0.1.0': {
      read(path) {
        storageNeed('pluginStorage.read');
        const contents = files.get(key(path));
        if (
          contents !== undefined &&
          Buffer.byteLength(contents) > MAX_STORAGE_FILE_BYTES
        ) {
          refuse(
            'invalid',
            `storage.read: '${path}' is larger than ${MAX_STORAGE_FILE_BYTES} bytes`
          );
        }
        return contents;
      },
      list(path) {
        storageNeed('pluginStorage.read');
        const dir = key(path, true);
        const prefix = dir === '' ? '' : `${dir}/`;
        const entries = new Map();
        for (const [name, contents] of files) {
          if (!name.startsWith(prefix)) continue;
          const rest = name.slice(prefix.length).split('/');
          if (rest.length === 1) {
            entries.set(rest[0], {
              name: rest[0],
              isDir: false,
              sizeBytes: BigInt(Buffer.byteLength(contents))
            });
          } else if (!entries.has(rest[0])) {
            entries.set(rest[0], { name: rest[0], isDir: true, sizeBytes: 0n });
          }
        }
        return [...entries.values()].sort((a, b) =>
          a.name < b.name ? -1 : a.name > b.name ? 1 : 0
        );
      },
      write(path, contents) {
        storageNeed('pluginStorage.write');
        if (Buffer.byteLength(contents) > MAX_STORAGE_FILE_BYTES) {
          refuse(
            'invalid',
            `storage.write: '${path}' exceeds ${MAX_STORAGE_FILE_BYTES} bytes`
          );
        }
        files.set(key(path), contents);
      },
      delete(path) {
        storageNeed('pluginStorage.write');
        const target = key(path);
        for (const name of [...files.keys()]) {
          if (name === target || name.startsWith(`${target}/`))
            files.delete(name);
        }
      }
    },
    'mindstream:plugin/native-tools@0.1.0': {
      available(toolId) {
        need('nativeTools.runDeclared');
        return typeof tools[toolId] === 'function';
      },
      run(toolId, runOptions) {
        need('nativeTools.runDeclared');
        if (!(toolId in tools)) {
          refuse('invalid', `tool '${toolId}' is not declared in the manifest`);
        }
        const tool = tools[toolId];
        if (typeof tool !== 'function') {
          refuse('unavailable', `tool '${toolId}' is not available`);
        }
        const result = tool({
          args: runOptions.args,
          stdin: runOptions.stdin ?? undefined,
          timeoutMs: runOptions.timeoutMs ?? undefined
        });
        const stdout =
          typeof result.stdout === 'string'
            ? Buffer.from(result.stdout)
            : Buffer.from(result.stdout ?? []);
        return {
          statusCode: result.statusCode ?? 0,
          stdout: runOptions.outputBase64 ? '' : stdout.toString('utf8'),
          stdoutBase64: runOptions.outputBase64
            ? stdout.toString('base64')
            : undefined,
          stderr: result.stderr ?? '',
          timedOut: result.timedOut ?? false
        };
      }
    }
  };

  // `jobs` and `ink` collect what a call asks for, as the app's hosts do:
  // the app stores queued jobs and text only after the export returns.
  const effects = { jobs: [], texts: [] };
  const ink = options.ink;
  const inkNote = (note) => {
    need('ink.read');
    if (!ink || ink.noteId !== note)
      refuse('invalid', 'ink calls reach only the note this call is about');
    return ink;
  };
  imports['mindstream:plugin/jobs@0.1.0'] = {
    queue(job) {
      if (job.payload.length > 16 * 1024)
        refuse('invalid', 'jobs.queue: the payload is more than 16384 bytes');
      let payload;
      try {
        payload = parseJson(job.payload);
      } catch {
        refuse('invalid', 'jobs.queue: the payload is not JSON');
      }
      effects.jobs.push({
        dedupeKey: job.dedupeKey,
        payload,
        prepare: job.prepare,
        continuation: job.continuation,
        note: job.note ?? undefined,
        page: job.page ?? undefined
      });
    }
  };
  imports['mindstream:plugin/ink@0.1.0'] = {
    pages(note) {
      const subject = inkNote(note);
      return {
        editable: subject.editable ?? true,
        pages: subject.pages.map((p) => ({
          id: p.id,
          signature: p.signature,
          hasStrokes: p.hasStrokes ?? true,
          recognized: p.recognized ?? undefined
        }))
      };
    },
    renderPage(note, page) {
      const subject = inkNote(note);
      if (subject.pageId !== page)
        refuse(
          'invalid',
          "ink.render-page: only the job's own page can be rendered"
        );
      const p = subject.pages.find((candidate) => candidate.id === page);
      if (!p || p.hasStrokes === false) return undefined;
      return { png: subject.png ?? new Uint8Array(), signature: p.signature };
    },
    setRecognizedText(note, page, signature, text) {
      const fail = (tag, val) => {
        throw Object.assign(new Error(tag), {
          payload: val === undefined ? { tag } : { tag, val }
        });
      };
      if (!granted.has('ink.writeRecognizedText'))
        fail('denied', 'ink.writeRecognizedText');
      if (!ink || ink.noteId !== note)
        fail('invalid', 'ink calls reach only the note this call is about');
      if (!ink.activeRecognizer) fail('not-active-recognizer');
      if (ink.editable === false) fail('read-only');
      const p = ink.pages.find((candidate) => candidate.id === page);
      if (!p || p.hasStrokes === false || p.signature !== signature)
        fail('stale');
      effects.texts.push({ note, page, signature, text });
    },
    isActiveRecognizer: () => ink?.activeRecognizer ?? false
  };
  // The app stores note data once the export returns without an error; here
  // each write lands in `noteData.entries` as it is made.
  const subject = options.noteData;
  const noteData = subject?.entries ?? new Map();
  const dataNote = (permission, note) => {
    need(permission);
    if (!subject || subject.noteId !== note)
      refuse(
        'invalid',
        'note data calls reach only the note this call is about'
      );
  };
  const writeData = (call, note, key, value) => {
    dataNote('noteData.write', note);
    const bytes = (text) => new TextEncoder().encode(text).length;
    if (key === '' || bytes(key) > 512)
      refuse('invalid', `${call}: a key must be 1 to 512 bytes`);
    if (value !== undefined) {
      try {
        parseJson(value);
      } catch {
        refuse('invalid', `${call}: the value is not JSON`);
      }
    } else if (!noteData.has(key)) return;
    if (subject.editable === false)
      refuse(
        'unavailable',
        `${note} is in a shared folder this account may not edit`
      );
    const size = (entries) => {
      let sum = 0;
      for (const [k, v] of entries) sum += bytes(k) + bytes(v);
      return sum;
    };
    const next = new Map(noteData);
    if (value === undefined) next.delete(key);
    else next.set(key, value);
    const after = size(next);
    // Data a merge took past the cap may still shrink.
    if (after > 64 * 1024 && after > size(noteData))
      refuse(
        'invalid',
        `${call}: the plugin's data on this note would be ${after} bytes, more than the 65536 allowed`
      );
    if (value === undefined) noteData.delete(key);
    else noteData.set(key, value);
  };
  imports['mindstream:plugin/note-data@0.1.0'] = {
    get(note, key) {
      dataNote('noteData.read', note);
      return noteData.get(key);
    },
    keys(note) {
      dataNote('noteData.read', note);
      return [...noteData.keys()].sort();
    },
    set: (note, key, value) => writeData('note-data.set', note, key, value),
    delete: (note, key) => writeData('note-data.delete', note, key, undefined),
    find(key, first, last) {
      need('noteData.read');
      const bytes = (text) => new TextEncoder().encode(text);
      const findable = (json) => {
        let value;
        try {
          value = parseJson(json);
        } catch {
          return undefined;
        }
        if (typeof value === 'number') return value;
        if (typeof value === 'string' && bytes(value).length <= 255)
          return value;
        return undefined;
      };
      // Numbers first, then strings by their UTF-8 bytes, as the app orders.
      const compare = (a, b) => {
        if (typeof a !== typeof b) return typeof a === 'number' ? -1 : 1;
        if (typeof a === 'number') return a - b;
        const [x, y] = [bytes(a), bytes(b)];
        for (let i = 0; i < Math.min(x.length, y.length); i++)
          if (x[i] !== y[i]) return x[i] - y[i];
        return x.length - y.length;
      };
      const bound = (json, name) => {
        const value = findable(json);
        if (value === undefined)
          refuse(
            'invalid',
            `note-data.find: ${name} must be a JSON number or a string of at most 255 bytes`
          );
        return value;
      };
      const low = bound(first, 'first');
      const high = bound(last, 'last');
      return (options.noteIndex ?? [])
        .map((entry) => ({ ...entry, parsed: findable(entry.value) }))
        .filter(
          (entry) =>
            entry.key === key &&
            entry.parsed !== undefined &&
            compare(low, entry.parsed) <= 0 &&
            compare(entry.parsed, high) <= 0
        )
        .sort(
          (a, b) =>
            compare(a.parsed, b.parsed) ||
            (a.note < b.note ? -1 : a.note > b.note ? 1 : 0)
        )
        .map(({ note, value }) => ({ note, value }));
    }
  };
  imports['mindstream:plugin/batch@0.1.0'] = createBatchHost(imports);

  // Transpiled bindings look interfaces up without their version; the
  // versioned names are kept too, for readers of a WIT world.
  for (const name of Object.keys(imports)) {
    imports[name.replace(/@[^@]+$/, '')] = imports[name];
  }
  return { imports, logs, storage: files, effects, noteData };
}
