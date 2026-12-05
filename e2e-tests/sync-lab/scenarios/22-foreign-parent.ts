// A member of the shared folder F knows the id of V, a folder in the owner's
// vault, and writes items into F filed under it: a note, and a folder X with
// a note in it.
//   They stay in F on every device, at the top of F, with X's note in X.
//   V holds only the owner's own note. The member's items stay live in F and
//   the owner's device has nothing to send for them.
import { randomUUID } from 'node:crypto';
import { accept, createFolder, seededNotes, share } from '../helpers/data.js';
import { row } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { online, steps } from '../helpers/sync.js';

await scenario(
  { devices: { a1: 'owner', m: 'member' }, fresh: 'owner' },
  async ({ d: { a1, m }, devices, accounts, problems }) => {
    const f = await createFolder(a1, 'SL F');
    const v = await createFolder(a1, 'SL V');
    const ids = {
      ...(await seededNotes(a1, f, ['N1'])),
      ...(await seededNotes(a1, v, ['Mine']))
    };
    await steps([a1]);
    await share(a1, f, accounts.member.username);
    await steps([a1]);
    await accept(m);
    await steps([m, a1, m]);

    const [{ space_id: space }] = m.query<{ space_id: string }>(
      'SELECT space_id FROM collections WHERE id = ?',
      f
    );
    const forged = randomUUID();
    const x = randomUUID();
    const underX = randomUUID();
    await online(m, async () => {
      const write = (kind: string, id: string, name: string, parent: string) =>
        m.invoke<string>('e2e_write_filed', { space, kind, id, name, parent });
      await write('note', forged, 'SL Forged', v);
      await write('folder', x, 'SL X', v);
      await write('note', underX, 'SL Under X', x);
    });

    await steps(devices, 2);

    for (const d of devices) {
      for (const id of [forged, underX]) {
        const r = row(d, id);
        if (!r?.etebase_uid || r.shared_space !== space) {
          problems.push(`${d.name}: ${r?.title ?? id} is not live in F`);
        }
        if (r?.unsent)
          problems.push(`${d.name}: ${r.title} has a change to send`);
      }
    }

    return {
      notes: [
        { title: 'SL N1', id: ids.N1, at: 'S:/SL F', marks: ['SEED-N1'] },
        {
          title: 'SL Mine',
          id: ids.Mine,
          at: '/SL V',
          marks: ['SEED-Mine'],
          seen: ['a1']
        },
        { title: 'SL Forged', id: forged, at: 'S:/SL F' },
        { title: 'SL Under X', id: underX, at: 'S:/SL F/SL X' }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL V', at: '/SL V', seen: ['a1'] },
        { name: 'SL X', at: 'S:/SL F/SL X' }
      ]
    };
  }
);
