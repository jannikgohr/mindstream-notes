// The end state every scenario is checked against.
import type { Device } from '../lab.js';
import { log } from './log.js';
import {
  assetRow,
  folderPath,
  folders,
  imagesOf,
  inTrash,
  notes,
  placements,
  syncedPlacements,
  text,
  where,
  type NoteRow
} from './read.js';

export interface ExpectedNote {
  /** Exact title. */
  title: string;
  /** Match a conflict copy of the note titled `title` instead. */
  copy?: boolean;
  /** The row has this id. */
  id?: string;
  /** The row does not have this id: an edit that came back as a new note. */
  notId?: string;
  /** `path`, then ` [trashed]` for a note in the trash, itself or through a
   *  folder. */
  at: string;
  /** Devices that hold it. Default: every device. */
  seen?: string[];
  marks?: string[];
  absent?: string[];
  /** Image ids it shows; every image it shows must load either way. */
  images?: string[];
  imageCount?: number;
}

export interface ExpectedFolder {
  name: string;
  /** The folder's own path, including its name, then ` [trashed]` for one
   *  in the trash. */
  at: string;
  seen?: string[];
}

export interface Expected {
  notes: ExpectedNote[];
  folders?: ExpectedFolder[];
}

function matches(e: ExpectedNote, r: NoteRow) {
  const title = e.copy
    ? r.title.startsWith(`${e.title} (conflict,`)
    : r.title === e.title;
  return title && (!e.id || r.id === e.id) && (!e.notId || r.id !== e.notId);
}

const label = (e: ExpectedNote) =>
  `${e.copy ? 'copy of ' : ''}${e.title}${e.notId ? ' (new id)' : ''}`;

async function decodes(d: Device, id: string) {
  try {
    const { bytes } = await d.invoke<{ bytes: number[] }>(
      'fetch_drawing_asset',
      { id }
    );
    return await d.client.executeAsync(
      (data: number[], done: (ok: boolean) => void) => {
        const image = new Image();
        image.onload = () => done(image.naturalWidth === 4);
        image.onerror = () => done(false);
        image.src = `data:image/png;base64,${btoa(String.fromCharCode(...data))}`;
      },
      bytes
    );
  } catch (error) {
    log('image error', { device: d.name, id, error: String(error) });
    return false;
  }
}

async function checkNotes(d: Device, expected: ExpectedNote[]) {
  const problems: string[] = [];
  const left = notes(d);
  const reported = new Set<string>();
  for (const e of expected) {
    if (e.seen && !e.seen.includes(d.name)) continue;
    const i = left.findIndex((r) => matches(e, r) && where(d, r) === e.at);
    if (i < 0) {
      const misplaced = left.filter((r) => matches(e, r));
      for (const r of misplaced) reported.add(r.id);
      const elsewhere = misplaced.map((r) => where(d, r));
      problems.push(
        `${d.name}: no ${label(e)} at ${e.at}${elsewhere.length ? `; it is at ${elsewhere.join(', ')}` : ''}`
      );
      continue;
    }
    const [r] = left.splice(i, 1);
    const shown = text(r);
    const name = `${label(e)} @${e.at}`;
    for (const mark of e.marks ?? []) {
      if (!shown.includes(mark))
        problems.push(`${d.name}: ${name} lacks ${mark}`);
    }
    for (const mark of e.absent ?? []) {
      if (shown.includes(mark)) problems.push(`${d.name}: ${name} has ${mark}`);
    }
    const images = imagesOf(r);
    for (const id of e.images ?? []) {
      if (!images.includes(id))
        problems.push(`${d.name}: ${name} lacks image ${id}`);
    }
    if (e.imageCount !== undefined && images.length !== e.imageCount) {
      problems.push(
        `${d.name}: ${name} shows ${images.length} images, want ${e.imageCount}`
      );
    }
    for (const id of images) {
      const asset = assetRow(d, id);
      if (asset?.owner !== r.id) {
        problems.push(
          `${d.name}: ${name} image ${id} is owned by ${asset?.owner ?? 'nobody'}`
        );
      }
      if (!(await decodes(d, id)))
        problems.push(`${d.name}: ${name} image ${id} does not load`);
    }
    if (!r.etebase_uid && !inTrash(d, r))
      problems.push(`${d.name}: ${name} never went up`);
  }
  for (const r of left) {
    if (inTrash(d, r) || reported.has(r.id)) continue;
    problems.push(
      `${d.name}: unexpected ${r.title} (${r.id.slice(0, 13)}) @${where(d, r)}`
    );
  }
  return problems;
}

function checkFolders(d: Device, expected: ExpectedFolder[]) {
  const problems: string[] = [];
  const left = folders(d).map((f) => ({ name: f.name, at: folderPath(d, f) }));
  for (const e of expected) {
    if (e.seen && !e.seen.includes(d.name)) continue;
    const i = left.findIndex((f) => f.name === e.name && f.at === e.at);
    if (i < 0) {
      const elsewhere = left.filter((f) => f.name === e.name).map((f) => f.at);
      problems.push(
        `${d.name}: no folder ${e.name} at ${e.at}${elsewhere.length ? `; it is at ${elsewhere.join(', ')}` : ''}`
      );
    } else {
      left.splice(i, 1);
    }
  }
  for (const f of left) {
    if (f.at.endsWith(' [trashed]')) continue;
    problems.push(`${d.name}: unexpected folder ${f.name} @${f.at}`);
  }
  return problems;
}

/** Rows that must not be left once every device has synced. */
function checkQuiet(d: Device) {
  const problems: string[] = [];
  const count = (sql: string) => d.query<{ n: number }>(sql)[0].n;
  const pending = d.query<{ kind: string }>(
    "SELECT kind FROM sync_state WHERE kind GLOB 'held:*' OR kind GLOB 'replay:*'"
  );
  if (pending.length)
    problems.push(
      `${d.name}: sync_state ${pending.map((s) => s.kind).join(', ')}`
    );
  const tombstones = count('SELECT count(*) AS n FROM tombstones');
  if (tombstones) problems.push(`${d.name}: ${tombstones} tombstones`);
  const dirty = {
    notes: count('SELECT count(*) AS n FROM notes WHERE dirty != 0'),
    folders: count('SELECT count(*) AS n FROM collections WHERE dirty != 0'),
    assets: count('SELECT count(*) AS n FROM assets WHERE dirty != 0'),
    placements: count(
      'SELECT count(*) AS n FROM placements WHERE dirty != 0 OR etebase_uid IS NULL'
    )
  };
  for (const [table, n] of Object.entries(dirty)) {
    if (n) problems.push(`${d.name}: ${n} dirty or unpushed ${table}`);
  }
  const released = count('SELECT count(*) AS n FROM notes WHERE released != 0');
  if (released) problems.push(`${d.name}: ${released} released notes`);
  const taken = count(
    "SELECT count(*) AS n FROM placements WHERE taken_from != '[]'"
  );
  if (taken) problems.push(`${d.name}: ${taken} placements still taking a row`);
  return problems;
}

/** Devices of one account hold the same move records. */
export function samePlacements(devices: Device[]) {
  const problems: string[] = [];
  const first = new Map<string, Device>();
  for (const d of devices) {
    const key = d.account?.username;
    if (!key) continue;
    const other = first.get(key);
    if (!other) first.set(key, d);
    else if (syncedPlacements(d) !== syncedPlacements(other)) {
      problems.push(`${d.name}: move records differ from ${other.name}'s`);
    }
  }
  return problems;
}

/** Every check above, on every device. */
export async function audit(devices: Device[], expected: Expected) {
  const problems: string[] = [];
  for (const d of devices) {
    problems.push(
      ...(await checkNotes(d, expected.notes)),
      ...checkFolders(d, expected.folders ?? []),
      ...checkQuiet(d)
    );
    log('placements', { device: d.name, rows: placements(d) });
  }
  problems.push(...samePlacements(devices));
  return problems;
}
