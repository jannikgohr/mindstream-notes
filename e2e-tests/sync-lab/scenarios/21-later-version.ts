// A later version of the app writes next to this one: a field this version
// does not know on a vault folder, a vault note and a note of the shared
// folder F, and items of a kind it does not know in the vault and in F.
// Then a2 moves the folder into F and edits the vault note, m edits F's
// note, and the later version deletes its vault item.
//   Every item still carries the field, the moved folder's new item too.
//   Nobody sets anything aside, and every space remembers the kind it
//   passed over.
import {
  accept,
  append,
  createFolder,
  moveFolder,
  seededNotes,
  share
} from '../helpers/data.js';
import { scenario } from '../helpers/scenario.js';
import { online, steps } from '../helpers/sync.js';
import type { Device } from '../lab.js';

const LATER_KIND = 'ms-md-from-a-later-version';

const writeLater = (d: Device, args: Record<string, string | null>) =>
  online(d, () =>
    d.invoke<string>('e2e_write_later', {
      space: null,
      kind: null,
      rowId: null,
      colour: null,
      itemType: null,
      delete: null,
      ...args
    })
  );

await scenario(
  { devices: { a1: 'owner', a2: 'owner', m: 'member' } },
  async ({ d: { a1, a2, m }, devices, accounts, problems }) => {
    const f = await createFolder(a1, 'SL F');
    const v = await createFolder(a1, 'SL V');
    const ids = {
      ...(await seededNotes(a1, null, ['N1'])),
      ...(await seededNotes(a1, f, ['N2']))
    };
    await steps([a1]);
    await share(a1, f, accounts.member.username);
    await steps([a1]);
    await accept(m);
    await steps([m, a1, a2, m]);

    const [{ space_id: space }] = m.query<{ space_id: string }>(
      'SELECT space_id FROM collections WHERE id = ?',
      f
    );
    await writeLater(a1, { kind: 'folder', rowId: v });
    await writeLater(a1, { kind: 'note', rowId: ids.N1 });
    await writeLater(a1, { kind: 'note', rowId: ids.N2 });
    const inVault = await writeLater(a1, { itemType: LATER_KIND });
    await writeLater(a1, { space, itemType: LATER_KIND });
    await steps(devices);

    await moveFolder(a2, v, f);
    await append(a2, ids.N1, 'A2-N1');
    await append(m, ids.N2, 'M-N2');
    await writeLater(a1, { delete: inVault });
    await steps([a2, m, a1, a2, m]);

    const colours = await online(a1, async () => ({
      V: await a1.invoke<[string, string]>('e2e_later_colour', {
        kind: 'folder',
        rowId: v
      }),
      N1: await a1.invoke<[string, string]>('e2e_later_colour', {
        kind: 'note',
        rowId: ids.N1
      }),
      N2: await a1.invoke<[string, string]>('e2e_later_colour', {
        kind: 'note',
        rowId: ids.N2
      })
    }));
    for (const [row, [content, meta]] of Object.entries(colours)) {
      if (content !== 'teal' || meta !== 'teal') {
        problems.push(
          `${row}: the server has colour ${content} in its content, ${meta} in its metadata`
        );
      }
    }

    for (const d of devices) {
      const setAside = await d.invoke<unknown[]>('quarantine_list');
      if (setAside.length) {
        problems.push(`${d.name}: set aside ${JSON.stringify(setAside)}`);
      }
      const passed = d
        .query<{
          id: string;
          passed_over: string | null;
        }>('SELECT id, passed_over FROM spaces')
        .filter((s) => s.passed_over !== JSON.stringify([LATER_KIND]));
      // The vault's item went before the member ever saw the vault.
      const expected = d === m ? ['vault'] : [];
      const left = passed.map((s) => s.id);
      if (left.join() !== expected.join()) {
        problems.push(
          `${d.name}: spaces that do not remember the kind ${JSON.stringify(passed)}`
        );
      }
    }

    const owners = ['a1', 'a2'];
    return {
      notes: [
        {
          title: 'SL N1',
          id: ids.N1,
          at: '/',
          seen: owners,
          marks: ['SEED-N1', 'A2-N1']
        },
        {
          title: 'SL N2',
          id: ids.N2,
          at: 'S:/SL F',
          marks: ['SEED-N2', 'M-N2']
        }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL V', at: 'S:/SL F/SL V' }
      ]
    };
  }
);
