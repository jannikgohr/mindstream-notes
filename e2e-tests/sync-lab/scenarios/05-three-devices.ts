// Three devices of one account move the same rows to three places; a3 syncs
// only after a1 and a2 have settled. Each row ends where its latest move put
// it. a1 moves to A, a2 to B, a3 to the vault.
//   abc … cba: six notes in `source`, one per order of the three moves.
//     A move is followed one step: in cab a3's edit waits for a1's item,
//     which a2 moved on to B, so a3 keeps it as a copy at the vault's top.
//   XS{XN} in source: a1 → A, a2 → B, a3 → vault root last.     Expect vault.
//   chain: a1 source → A, both sync, a2 A → B, both sync; a3, which saw
//          neither, moves it source → vault last.               Expect vault.
//   vault: a1 moves it into vault folder left, a2 into right and renames it.
//          Then a1 trashes it and restores it.                  Expect right.
import {
  append,
  createFolder,
  moveFolder,
  moveNote,
  seededNotes,
  share,
  trash
} from '../helpers/data.js';
import { row } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { later, steps } from '../helpers/sync.js';

const orders = ['abc', 'acb', 'bac', 'bca', 'cab', 'cba'] as const;

await scenario(
  {
    devices: { a1: 'owner', a2: 'owner', a3: 'owner' },
    accounts: ['member'],
    fresh: 'owner'
  },
  async ({ d: { a1, a2, a3 }, devices, accounts, problems }) => {
    const source = await createFolder(a1, 'SL source');
    const targetA = await createFolder(a1, 'SL A');
    const targetB = await createFolder(a1, 'SL B');
    const left = await createFolder(a1, 'SL left');
    const right = await createFolder(a1, 'SL right');
    const xs = await createFolder(a1, 'SL XS', source);
    for (const folder of [source, targetA, targetB]) {
      await share(a1, folder, accounts.member.username);
    }
    const ids = {
      ...(await seededNotes(a1, source, [...orders, 'chain'])),
      ...(await seededNotes(a1, xs, ['XN'])),
      ...(await seededNotes(a1, null, ['vault']))
    };
    await steps(devices);

    await moveNote(a1, ids.chain, targetA);
    await append(a1, ids.chain, 'A1-chain');
    await steps([a1, a2]);
    await moveNote(a2, ids.chain, targetB);
    await append(a2, ids.chain, 'A2-chain');
    await steps([a2, a1]);
    await later();

    const by = {
      a: { d: a1, folder: targetA, at: 'S:/SL A' },
      b: { d: a2, folder: targetB, at: 'S:/SL B' },
      c: { d: a3, folder: null, at: '/' }
    };
    for (let index = 0; index < 3; index++) {
      for (const order of orders) {
        const key = order[index] as keyof typeof by;
        const { d, folder } = by[key];
        await moveNote(d, ids[order], folder);
        await append(d, ids[order], `EDIT-${key}`);
      }
      const mover = Object.values(by)[index];
      await moveFolder(mover.d, xs, mover.folder);
      await append(mover.d, ids.XN, `EDIT-${'abc'[index]}`);
      if (index === 0) {
        await moveNote(a1, ids.vault, left);
        await append(a1, ids.vault, 'A1-vault');
      } else if (index === 1) {
        await moveNote(a2, ids.vault, right);
        await append(a2, ids.vault, 'A2-vault');
        await a2.invoke('save_note', {
          input: { id: ids.vault, title: 'SL vault renamed' }
        });
      } else {
        await moveNote(a3, ids.chain, null);
        await append(a3, ids.chain, 'A3-chain');
      }
      if (index < 2) await later();
    }

    await steps([a1, a2], 4);
    await steps([a3, a1, a2], 7);
    await trash(a1, ids.vault);
    await steps(devices, 2);
    for (const d of devices) {
      if (!row(d, ids.vault)?.trashed_at)
        problems.push(`${d.name}: vault note not in the trash`);
    }
    await a1.invoke('restore_many', {
      items: [{ kind: 'note', id: ids.vault }]
    });
    await steps(devices, 3);

    const edits = ['SEED', 'EDIT-a', 'EDIT-b', 'EDIT-c'];
    return {
      notes: [
        ...orders.map((order) => ({
          title: `SL ${order}`,
          id: ids[order],
          at: by[order[2] as keyof typeof by].at,
          marks: order === 'cab' ? edits.slice(0, 3) : edits,
          absent: order === 'cab' ? ['EDIT-c'] : []
        })),
        {
          title: 'SL cab',
          copy: true,
          notId: ids.cab,
          at: '/',
          marks: ['EDIT-c']
        },
        { title: 'SL XN', id: ids.XN, at: '/SL XS', marks: edits },
        {
          title: 'SL chain',
          id: ids.chain,
          at: '/',
          marks: ['SEED-chain', 'A1-chain', 'A2-chain', 'A3-chain']
        },
        {
          title: 'SL vault renamed',
          id: ids.vault,
          at: '/SL right',
          marks: ['SEED-vault', 'A1-vault', 'A2-vault']
        }
      ],
      folders: [
        { name: 'SL source', at: 'S:/SL source' },
        { name: 'SL A', at: 'S:/SL A' },
        { name: 'SL B', at: 'S:/SL B' },
        { name: 'SL left', at: '/SL left' },
        { name: 'SL right', at: '/SL right' },
        { name: 'SL XS', at: '/SL XS' }
      ]
    };
  }
);
