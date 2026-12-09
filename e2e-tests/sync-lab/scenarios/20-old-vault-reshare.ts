// Under 0.4 the owner shared two folders with the member: SL Shared to write
// in, SL Read to read. Each device starts 0.5 on its own 0.4 copy, so the
// member's devices hold both folders as private copies under the owner's ids.
// The owner shares them again and the member accepts. Each folder ends up
// shared once, under its ids, on every device.
//   E, P: the same on both sides.
//   Q, R: only ever saved as Markdown, newer on the owner's side. The owner's
//   text keeps the note's id and the member's becomes a conflict copy: beside
//   the note in SL Shared, at the top of the member's vault for SL Read.
//   S: in the member's copy only, never synced to the owner. Added: written
//   into the member's copy after the import. Both stay the member's own, at
//   the top of the vault.
//   T: the same on both sides, moved out of the member's copy before the
//   share. It stays where the member put it, and the member does not get the
//   owner's T, while S and Added still stay private.
// m2 imports the same copy as m1 and first syncs after the member accepted.
// Remove after 0.5.x with the old vault import.
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import * as Y from 'yjs';
import { repoRoot } from '../../app/helpers/preflight.js';
import { accept, createNote, moveNote, share } from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { steps } from '../helpers/sync.js';

/** E's editor document, the same bytes on every device. */
const seedE = (() => {
  const doc = new Y.Doc();
  const paragraph = new Y.XmlElement('paragraph');
  paragraph.insert(0, [new Y.XmlText('SEED-E')]);
  doc.getXmlFragment('prosemirror').insert(0, [paragraph]);
  return Y.encodeStateAsUpdate(doc);
})();

const older = '2026-11-01T10:00:00Z';
const newer = '2026-11-02T10:00:00Z';

const scratch = mkdtempSync(join(tmpdir(), 'sync-lab-old-vault-reshare-'));
process.once('exit', () => rmSync(scratch, { recursive: true, force: true }));

/** A 0.4 vault holding the two shared folders as `side` saw them. */
function oldVault(side: 'owner' | 'member') {
  const file = join(mkdtempSync(join(scratch, `${side}-`)), 'old.db');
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
  const folder = db.prepare(
    `INSERT INTO collections (id, name, created, modified, etebase_uid, dirty,
                              share_id, share_scope_id, shared_role, shared_owner, shared_by_me)
     VALUES (?, ?, ?, ?, ?, 0, ?, ?, ?, ?, ?)`
  );
  const mine = side === 'owner';
  for (const [id, name, share, role] of [
    ['folder_shared', 'SL Shared', 'old-share-w', 'read_write'],
    ['folder_read', 'SL Read', 'old-share-r', 'read_only']
  ]) {
    folder.run(
      id,
      name,
      older,
      older,
      `old-uid-${id}`,
      share,
      share,
      mine ? 'admin' : role,
      mine ? null : 'sl-owner',
      mine ? 1 : 0
    );
  }
  const note = db.prepare(
    `INSERT INTO notes (id, parent_collection_id, title, body, created, modified,
                        yrs_state, payload_schema, etebase_uid, dirty)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0)`
  );
  note.run(
    'note_old_e',
    'folder_shared',
    'SL E',
    'SEED-E',
    older,
    older,
    seedE,
    2,
    'old-uid-e'
  );
  const plain: Array<[string, string, string, string]> = [
    ['p', 'folder_shared', 'P-SAME', older],
    ['t', 'folder_shared', 'T-SAME', older],
    ['q', 'folder_shared', mine ? 'Q-OWNER' : 'Q-MEMBER', mine ? newer : older],
    ['r', 'folder_read', mine ? 'R-OWNER' : 'R-MEMBER', mine ? newer : older]
  ];
  if (!mine) plain.push(['s', 'folder_shared', 'S-MEMBER', older]);
  for (const [key, parent, body, modified] of plain) {
    note.run(
      `note_old_${key}`,
      parent,
      `SL ${key.toUpperCase()}`,
      body,
      older,
      modified,
      null,
      2,
      `old-uid-${key}`
    );
  }
  db.close();
  return file;
}

const member = oldVault('member');

await scenario(
  {
    devices: { o1: 'owner', m1: 'member', m2: 'member' },
    databases: { o1: oldVault('owner'), m1: member, m2: member },
    fresh: 'member'
  },
  async ({ d: { o1, m1, m2 }, accounts }) => {
    await createNote(m1, 'SL Added', 'folder_shared', 'markdown', 'ADDED');
    await moveNote(m1, 'note_old_t', null);
    await steps([o1, m1, o1, m1]);
    await share(o1, 'folder_shared', accounts.member.username, 'read_write');
    await share(o1, 'folder_read', accounts.member.username, 'read_only');
    await accept(m1);
    await steps([o1, m1, m2], 3);
    const shared = 'S:/SL Shared';
    const members = ['m1', 'm2'];
    return {
      notes: [
        { title: 'SL E', id: 'note_old_e', at: shared, marks: ['SEED-E'] },
        { title: 'SL P', id: 'note_old_p', at: shared, marks: ['P-SAME'] },
        {
          title: 'SL T',
          id: 'note_old_t',
          at: shared,
          seen: ['o1'],
          marks: ['T-SAME']
        },
        {
          title: 'SL T',
          id: 'note_old_t',
          at: '/',
          seen: members,
          marks: ['T-SAME']
        },
        {
          title: 'SL Q',
          id: 'note_old_q',
          at: shared,
          marks: ['Q-OWNER'],
          absent: ['Q-MEMBER']
        },
        {
          title: 'SL Q',
          copy: true,
          at: shared,
          marks: ['Q-MEMBER'],
          absent: ['Q-OWNER']
        },
        {
          title: 'SL R',
          id: 'note_old_r',
          at: 'S:/SL Read',
          marks: ['R-OWNER'],
          absent: ['R-MEMBER']
        },
        {
          title: 'SL R',
          copy: true,
          at: '/',
          seen: members,
          marks: ['R-MEMBER'],
          absent: ['R-OWNER']
        },
        {
          title: 'SL S',
          id: 'note_old_s',
          at: '/',
          seen: members,
          marks: ['S-MEMBER']
        },
        { title: 'SL Added', at: '/', seen: members, marks: ['ADDED'] }
      ],
      folders: [
        { name: 'SL Shared', at: shared },
        { name: 'SL Read', at: 'S:/SL Read' }
      ]
    };
  }
);
