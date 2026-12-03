// Two devices of the owner move one vault note into two different shared
// folders while apart, and the delete the first sync leaves in the vault
// does not read. The later move wins everywhere, whoever syncs first.
// A is shared with ma, B with mb.
//   P: a1 moves it into A, then a2 into B, later.   Expect B.
//   Q: a2 moves it into B, then a1 into A, later.   Expect A.
// a1 syncs first both times. ma sees P arrive in A and must see it leave.
// a3, another owner device, misses both moves and syncs only at the end.
import {
  accept,
  createFolder,
  moveNote,
  seededNotes,
  share
} from '../helpers/data.js';
import { row } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { later, online, step, steps } from '../helpers/sync.js';
import type { Device } from '../lab.js';

const liveUid = (d: Device, id: string) =>
  d.query<{ uid: string }>(
    "SELECT uid FROM sync_items WHERE row_id = ? AND state = 'live'",
    id
  )[0]?.uid;

await scenario(
  {
    devices: { a1: 'owner', a2: 'owner', ma: 'ma', mb: 'mb', a3: 'owner' },
    fresh: 'owner'
  },
  async ({ d: { a1, a2, ma, mb, a3 }, accounts, problems }) => {
    const a = await createFolder(a1, 'SL A');
    const b = await createFolder(a1, 'SL B');
    const ids = await seededNotes(a1, null, ['P', 'Q']);
    await step(a1);
    await share(a1, a, accounts.ma.username);
    await share(a1, b, accounts.mb.username);
    await step(a1);
    await accept(ma);
    await accept(mb);
    await steps([a2, ma, mb, a1, a3]);
    const left = { P: liveUid(a1, ids.P), Q: liveUid(a1, ids.Q) };

    await moveNote(a1, ids.P, a);
    await moveNote(a2, ids.Q, b);
    await later();
    await moveNote(a2, ids.P, b);
    await moveNote(a1, ids.Q, a);

    await step(a1);
    await step(ma);
    if (!row(ma, ids.P)?.shared_space) {
      problems.push('ma: P did not arrive in A');
    }
    // The vault deletes a1's moves left behind stop reading.
    await online(a1, async () => {
      for (const uid of [left.P, left.Q]) {
        await a1.invoke('e2e_write_unreadable', { space: null, uid });
      }
    });

    await steps([a2, a1, ma, mb], 4);
    await steps([a3], 3);

    const owners = ['a1', 'a2', 'a3'];
    return {
      notes: [
        {
          title: 'SL P',
          id: ids.P,
          at: 'S:/SL B',
          seen: [...owners, 'mb'],
          marks: ['SEED-P']
        },
        {
          title: 'SL Q',
          id: ids.Q,
          at: 'S:/SL A',
          seen: [...owners, 'ma'],
          marks: ['SEED-Q']
        }
      ],
      folders: [
        { name: 'SL A', at: 'S:/SL A', seen: [...owners, 'ma'] },
        { name: 'SL B', at: 'S:/SL B', seen: [...owners, 'mb'] }
      ]
    };
  }
);
