// Reading a device's notes, folders and sync bookkeeping from its SQLite.
import * as Y from 'yjs';
import type { Device } from '../lab.js';

/** Every note and folder a scenario makes is named with this prefix. */
export const PREFIX = 'SL ';

export interface NoteRow {
  id: string;
  title: string;
  body: string;
  /** The note has changes to push. */
  unsent: number;
  /** Its item in its space, from `sync_items`. */
  etebase_uid: string | null;
  trashed_at: string | null;
  parent_collection_id: string | null;
  /** The shared folder's space the note is in; `null` for the vault. */
  shared_space: string | null;
  claim: string;
  note_kind: string;
  yrs_state: Uint8Array | null;
}

const COLUMNS = `id, title, body, rev > pushed_rev AS unsent,
  (SELECT uid FROM sync_items s
    WHERE s.kind = 'note' AND s.row_id = notes.id AND s.state = 'live') AS etebase_uid,
  trashed_at, parent_collection_id, NULLIF(space_id, 'vault') AS shared_space, claim,
  note_kind, yrs_state`;

export function notes(d: Device) {
  return d.query<NoteRow>(
    `SELECT ${COLUMNS} FROM notes WHERE title LIKE ? ORDER BY title, id`,
    `${PREFIX}%`
  );
}

export function row(d: Device, id: string): NoteRow | undefined {
  return d.query<NoteRow>(`SELECT ${COLUMNS} FROM notes WHERE id = ?`, id)[0];
}

export interface FolderRow {
  id: string;
  name: string;
  parent_collection_id: string | null;
  shared_space: string | null;
  /** Set on the top of a folder this account shares. */
  shared_by_me: number;
  unsent: number;
}

export function folders(d: Device) {
  return d.query<FolderRow>(
    `SELECT c.id, c.name, c.parent_collection_id, NULLIF(c.space_id, 'vault') AS shared_space,
            c.anchor * s.shared_by_me AS shared_by_me, c.rev > c.pushed_rev AS unsent
       FROM collections c JOIN spaces s ON s.id = c.space_id
      WHERE c.name LIKE ? ORDER BY c.name`,
    `${PREFIX}%`
  );
}

/** `S:` for a shared space, then the folder names; `/` is the vault root. */
export function path(
  d: Device,
  r: { parent_collection_id: string | null; shared_space: string | null }
) {
  const names: string[] = [];
  let current = r.parent_collection_id;
  for (let depth = 0; current && depth < 20; depth++) {
    const folder = d.query<{ name: string; parent: string | null }>(
      'SELECT name, parent_collection_id AS parent FROM collections WHERE id = ?',
      current
    )[0];
    if (!folder) {
      names.unshift(`?${current}`);
      break;
    }
    names.unshift(folder.name);
    current = folder.parent;
  }
  return `${r.shared_space ? 'S:' : ''}/${names.join('/')}`;
}

export function folderPath(d: Device, f: FolderRow) {
  const at = path(d, {
    parent_collection_id: f.id,
    shared_space: f.shared_space
  });
  return `${at}${folderTrashed(d, f.id) ? ' [trashed]' : ''}`;
}

/** Whether the folder `id` or one above it is in the trash. */
function folderTrashed(d: Device, id: string | null): boolean {
  let current = id;
  for (let depth = 0; current && depth < 20; depth++) {
    const folder = d.query<{ trashed: number; parent: string | null }>(
      'SELECT trashed_at IS NOT NULL AS trashed, parent_collection_id AS parent FROM collections WHERE id = ?',
      current
    )[0];
    if (!folder) return false;
    if (folder.trashed) return true;
    current = folder.parent;
  }
  return false;
}

/** In the trash, itself or through a folder it is in. */
export function inTrash(d: Device, r: NoteRow) {
  return !!r.trashed_at || folderTrashed(d, r.parent_collection_id);
}

/** Markdown of a ProseMirror fragment: paragraphs and image blocks. */
export function fragmentText(fragment: Y.XmlFragment): string[] {
  return fragment.toArray().flatMap((child) => {
    if (!(child instanceof Y.XmlElement)) return [];
    if (child.nodeName === 'image-block') {
      return [`![img](${child.getAttribute('src')})`];
    }
    return [
      child
        .toArray()
        .map((t) =>
          t instanceof Y.XmlText ? t.toString().replace(/<[^>]+>/g, '') : ''
        )
        .join('')
    ];
  });
}

function withDoc<T>(r: NoteRow, read: (doc: Y.Doc) => T): T {
  const doc = new Y.Doc();
  try {
    if (r.yrs_state?.length) Y.applyUpdate(doc, new Uint8Array(r.yrs_state));
    return read(doc);
  } finally {
    doc.destroy();
  }
}

function drawingFiles(doc: Y.Doc) {
  return [...doc.getMap<{ assetId: string }>('excalidraw:files').values()].map(
    (file) => String(file.assetId)
  );
}

/** Whether the drawing records that it was in a shared folder. */
export function wasShared(d: Device, id: string): boolean {
  const drawing = row(d, id);
  if (!drawing) throw new Error(`${d.name}: no note ${id}`);
  return withDoc(
    drawing,
    (doc) => doc.getArray('excalidraw:shared').length > 0
  );
}

/** What the note's editor shows, as text. */
export function text(r: NoteRow): string {
  switch (r.note_kind) {
    case 'kanban':
      return withDoc(r, (doc) =>
        doc
          .getArray<Y.Map<unknown>>('kanban:cards')
          .toArray()
          .map((card) => String(card.get('label')))
          .join('\n')
      );
    case 'freeform':
      return withDoc(r, (doc) =>
        [
          ...doc.getMap('excalidraw:elements').keys(),
          ...drawingFiles(doc).map((asset) => `file:${asset}`)
        ].join('\n')
      );
    case 'pdf':
      return withDoc(r, (doc) =>
        [...doc.getMap<{ body: string }>('pdf_annotations').values()]
          .map((annotation) => annotation.body)
          .join('\n')
      );
    case 'markdown':
      if (r.yrs_state?.length) {
        const shown = withDoc(r, (doc) => {
          const fragment = doc.getXmlFragment('prosemirror');
          return fragment.length ? fragmentText(fragment).join('\n\n') : null;
        });
        if (shown !== null) return shown;
      }
      return r.body;
    default:
      return r.body;
  }
}

/** Ids of the images the note shows. */
export function imagesOf(r: NoteRow): string[] {
  if (r.note_kind === 'freeform') return withDoc(r, drawingFiles);
  const found = `${r.body}\n${text(r)}`.matchAll(
    /asset:mindstream\/([A-Za-z0-9_-]+)/g
  );
  return [...new Set([...found].map((m) => m[1]))];
}

/** The attachment `id` as the note `noteId` shows it: in the note's space. */
export function assetRow(d: Device, noteId: string, id: string) {
  return d.query<{ owner: string | null; size: number; len: number }>(
    `SELECT owning_note_id AS owner, size, length(bytes) AS len FROM assets
      WHERE id = ? AND space_id = (SELECT space_id FROM notes WHERE id = ?)`,
    id,
    noteId
  )[0];
}

/** Where a row is, as expectations name it: path plus `[trashed]`. */
export function where(d: Device, r: NoteRow) {
  return `${path(d, r)}${inTrash(d, r) ? ' [trashed]' : ''}`;
}

/** One line per note and folder, for a failure report. */
export function describe(d: Device) {
  const lines = notes(d).map((r) => {
    const markers = text(r)
      .split('\n')
      .filter((line) => /^[A-Z0-9]+-|^file:/.test(line))
      .join(' ');
    const flags = [
      r.unsent ? 'unsent' : '',
      r.claim !== 'home' ? r.claim : '',
      r.etebase_uid ? '' : 'unpushed'
    ].filter(Boolean);
    return `  ${r.id.slice(0, 13)} ${r.title} @${where(d, r)}${flags.length ? ` (${flags.join(', ')})` : ''} | ${markers}`;
  });
  for (const f of folders(d)) {
    lines.push(
      `  folder ${f.name} @${folderPath(d, f)}${f.unsent ? ' (unsent)' : ''}`
    );
  }
  return lines;
}
