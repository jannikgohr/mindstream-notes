// Two devices of one account synced a vault under 0.4. Each starts 0.5 on its
// copy, which brings it over, then both sync with the same account on a fresh
// server. Each note, folder and attachment ends up once, nothing doubled.
//   E: opened in the editor under 0.4. a1 and a2 each add a line.
//   P: only ever saved as Markdown, with an image. a2 adds a line.
// Remove after 0.5.x with the old vault import.
import { mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { deflateSync } from 'node:zlib';
import * as Y from 'yjs';
import { repoRoot } from '../../app/helpers/preflight.js';
import { append } from '../helpers/data.js';
import { row, text } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { steps } from '../helpers/sync.js';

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

/** The vault both devices held, at the last 0.4 schema. */
function oldVault() {
  const file = join(
    mkdtempSync(join(tmpdir(), 'sync-lab-old-vault-')),
    'old.db'
  );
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
  const doc = new Y.Doc();
  const paragraph = new Y.XmlElement('paragraph');
  paragraph.insert(0, [new Y.XmlText('SEED-E')]);
  doc.getXmlFragment('prosemirror').insert(0, [paragraph]);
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
    Y.encodeStateAsUpdate(doc),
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
  db.prepare(
    `INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified, dirty)
     VALUES ('asset_old_p', 'note_old_p', 'image/png', ?, ?, ?, ?, 0)`
  ).run(image, image.length, at, at);
  db.exec(`INSERT INTO asset_refs VALUES ('asset_old_p', 'note_old_p')`);
  db.close();
  return file;
}

const file = oldVault();

await scenario(
  {
    devices: { a1: 'owner', a2: 'owner' },
    databases: { a1: file, a2: file },
    fresh: 'owner'
  },
  async ({ d: { a1, a2 }, problems }) => {
    await append(a1, 'note_old_e', 'A1-E');
    await append(a2, 'note_old_e', 'A2-E');
    await a2.invoke('save_note', {
      input: {
        id: 'note_old_p',
        body: 'SEED-P\n\n![x](asset:mindstream/asset_old_p)\n\nA2-P'
      }
    });
    await steps([a1, a2, a1, a2]);
    for (const d of [a1, a2]) {
      const shown = text(row(d, 'note_old_e')!);
      if (shown.split('SEED-E').length !== 2)
        problems.push(`${d.name}: SL E shows SEED-E more than once: ${shown}`);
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
          marks: ['SEED-P', 'A2-P'],
          images: ['asset_old_p'],
          imageCount: 1
        }
      ],
      folders: [{ name: 'SL F', at: '/SL F' }]
    };
  }
);
