// Two devices of one account synced a vault under 0.4. Each starts 0.5 on its
// copy, which brings it over, then both sync with the same account on a fresh
// server. Each note, folder and attachment ends up once, nothing doubled.
//   E: opened in the editor under 0.4. a1 and a2 each add a line.
//   P: only ever saved as Markdown, with an image. Same text on both.
//   Q, R: only ever saved as Markdown, with different text on each device, as
//   after an edit that had not synced. Q is newer on a1, which syncs first, R
//   on a2, which syncs second. The newer text keeps the note's id and the
//   older one becomes a conflict copy, on every device.
// It runs twice: the devices' first syncs one after the other, then both at
// once. Either way each row is one server item, which both devices link, and
// a third device's first pull brings one item per row.
// Remove after 0.5.x with the old vault import.
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { deflateSync } from 'node:zlib';
import * as Y from 'yjs';
import { repoRoot } from '../../app/helpers/preflight.js';
import { append } from '../helpers/data.js';
import { row, text } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import type { Device } from '../lab.js';
import { log } from '../helpers/log.js';
import { step, steps } from '../helpers/sync.js';

const crcTable = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
function crc(bytes: Buffer) {
  let c = 0xffffffff;
  for (const b of bytes) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

/** A 4x4 PNG of one colour. */
function png() {
  const chunk = (type: string, data: Buffer) => {
    const body = Buffer.concat([Buffer.from(type), data]);
    const out = Buffer.alloc(4 + body.length + 4);
    out.writeUInt32BE(data.length, 0);
    body.copy(out, 4);
    out.writeUInt32BE(crc(body), 4 + body.length);
    return out;
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(4, 0);
  header.writeUInt32BE(4, 4);
  header.set([8, 2, 0, 0, 0], 8);
  const rows = Buffer.concat(
    Array.from({ length: 4 }, () =>
      Buffer.from([0, ...Array.from({ length: 4 }, () => [40, 73, 114]).flat()])
    )
  );
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(rows)),
    chunk('IEND', Buffer.alloc(0))
  ]);
}

/** E's editor document, the same bytes on both devices. */
const seedE = (() => {
  const doc = new Y.Doc();
  const paragraph = new Y.XmlElement('paragraph');
  paragraph.insert(0, [new Y.XmlText('SEED-E')]);
  doc.getXmlFragment('prosemirror').insert(0, [paragraph]);
  return Y.encodeStateAsUpdate(doc);
})();

const scratch = mkdtempSync(join(tmpdir(), 'sync-lab-old-vault-'));
process.once('exit', () => rmSync(scratch, { recursive: true, force: true }));

/** The vault both devices held, at the last 0.4 schema, with `texts` as the
 *  bodies and times of Q and R. */
function oldVault(texts: Record<'q' | 'r', [string, string]>) {
  const file = join(mkdtempSync(join(scratch, 'vault-')), 'old.db');
  const db = new DatabaseSync(file);
  const schema = readFileSync(
    join(repoRoot, 'src-tauri/storage-core/src/old_vault/old_schema.sql'),
    'utf8'
  );
  for (const block of schema.split('\n-- migration ').slice(1)) {
    const newline = block.indexOf('\n');
    db.exec(block.slice(newline + 1));
    db.exec(`PRAGMA user_version = ${Number(block.slice(0, newline))}`);
  }
  const at = '2026-11-01T10:00:00Z';
  const image = png();
  db.prepare(
    `INSERT INTO collections (id, name, created, modified, etebase_uid, dirty)
     VALUES ('folder_old', 'SL F', ?, ?, 'old-uid-f', 0)`
  ).run(at, at);
  const note = db.prepare(
    `INSERT INTO notes (id, parent_collection_id, title, body, created, modified,
                        yrs_state, payload_schema, etebase_uid, dirty)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0)`
  );
  note.run(
    'note_old_e',
    'folder_old',
    'SL E',
    'SEED-E',
    at,
    at,
    seedE,
    2,
    'old-uid-e'
  );
  note.run(
    'note_old_p',
    null,
    'SL P',
    'SEED-P\n\n![x](asset:mindstream/asset_old_p)',
    at,
    at,
    null,
    1,
    'old-uid-p'
  );
  for (const [key, [body, modified]] of Object.entries(texts)) {
    note.run(
      `note_old_${key}`,
      null,
      `SL ${key.toUpperCase()}`,
      body,
      at,
      modified,
      null,
      2,
      `old-uid-${key}`
    );
  }
  db.prepare(
    `INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified, dirty)
     VALUES ('asset_old_p', 'note_old_p', 'image/png', ?, ?, ?, ?, 0)`
  ).run(image, image.length, at, at);
  db.exec(`INSERT INTO asset_refs VALUES ('asset_old_p', 'note_old_p')`);
  db.close();
  return file;
}

const older = '2026-11-01T10:00:00Z';
const newer = '2026-11-02T10:00:00Z';
const files = {
  a1: oldVault({ q: ['Q-NEW', newer], r: ['R-OLD', older] }),
  a2: oldVault({ q: ['Q-OLD', older], r: ['R-NEW', newer] })
};

for (const together of [false, true]) {
  await scenario(
    {
      devices: together
        ? { a1: 'owner', a2: 'owner', a3: 'owner' }
        : { a1: 'owner', a2: 'owner' },
      databases: files,
      fresh: 'owner',
      variant: together ? 'both at once' : 'one after the other'
    },
    async ({ d: { a1, a2, a3 }, problems }) => {
      await append(a1, 'note_old_e', 'A1-E');
      await append(a2, 'note_old_e', 'A2-E');
      if (together) {
        const first = await Promise.all([step(a1), step(a2)]);
        // Only proof of the overlap when neither pull found anything.
        log('first syncs', {
          overlapped: first.every((r) => !r.notes_pulled && !r.folders_pulled)
        });
      }
      await steps([a1, a2, a1, a2]);
      const links = (d: typeof a1) =>
        JSON.stringify(
          d.query(
            `SELECT kind, row_id, uid FROM sync_items WHERE state = 'live'
            ORDER BY kind, row_id`
          )
        );
      if (together) {
        const ids = (d: Device) =>
          new Set(
            d
              .query<{ id: string }>(
                `SELECT id FROM notes UNION ALL SELECT id FROM collections
                 UNION ALL SELECT id FROM assets`
              )
              .map((r) => r.id)
          );
        // a3 has pulled nothing yet, so this step brings every item there
        // is: one per row it does not have, if no row has two.
        const [early] = a3.query<{ items: number }>(
          'SELECT count(*) AS items FROM sync_items'
        );
        if (early.items)
          problems.push(`a3 synced before its step: ${early.items} items`);
        const here = ids(a3);
        const want = [...ids(a1)].filter((id) => !here.has(id)).length;
        const pulled = await step(a3);
        const items =
          Number(pulled.notes_pulled) +
          Number(pulled.folders_pulled) +
          Number(pulled.assets_pulled);
        if (items !== want)
          problems.push(`a3 pulled ${items} items, want ${want}`);
        await steps([a1, a2]);
      }
      if (links(a1) !== links(a2))
        problems.push(`the devices link rows to different items:
a1 ${links(a1)}
a2 ${links(a2)}`);
      const copies = (d: typeof a1) =>
        d
          .query<{ id: string }>(
            "SELECT id FROM notes WHERE title LIKE '% (conflict, %' ORDER BY id"
          )
          .map((r) => r.id)
          .join(' ');
      if (copies(a1) !== copies(a2))
        problems.push(`copies differ: a1 ${copies(a1)}, a2 ${copies(a2)}`);
      for (const d of [a1, a2]) {
        const shown = text(row(d, 'note_old_e')!);
        if (shown.split('SEED-E').length !== 2)
          problems.push(
            `${d.name}: SL E shows SEED-E more than once: ${shown}`
          );
      }
      return {
        notes: [
          {
            title: 'SL E',
            id: 'note_old_e',
            at: '/SL F',
            marks: ['SEED-E', 'A1-E', 'A2-E']
          },
          {
            title: 'SL P',
            id: 'note_old_p',
            at: '/',
            marks: ['SEED-P'],
            images: ['asset_old_p'],
            imageCount: 1
          },
          {
            title: 'SL Q',
            id: 'note_old_q',
            at: '/',
            marks: ['Q-NEW'],
            absent: ['Q-OLD']
          },
          {
            title: 'SL Q',
            copy: true,
            at: '/',
            marks: ['Q-OLD'],
            absent: ['Q-NEW']
          },
          {
            title: 'SL R',
            id: 'note_old_r',
            at: '/',
            marks: ['R-NEW'],
            absent: ['R-OLD']
          },
          {
            title: 'SL R',
            copy: true,
            at: '/',
            marks: ['R-OLD'],
            absent: ['R-NEW']
          }
        ],
        folders: [{ name: 'SL F', at: '/SL F' }]
      };
    }
  );
}
