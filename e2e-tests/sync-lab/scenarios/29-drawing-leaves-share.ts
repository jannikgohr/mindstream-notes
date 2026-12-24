// A drawing keeps the limits on its web embeds after it leaves a shared
// folder, on the owner's other device too. The member puts an embed into D
// and E, both made in the shared folder F, E in its subfolder I. a1 moves D
// and I to the vault. O, with the same embed, was never shared.
//   Expect the record in D and E on a1 and a2, and none in O.
//   On a2, D and E show a placeholder and O loads the embed.
// L is in the shared folder G. a1 removes m from G and then stops sharing it,
// while m and a2 each hold a rename of L that they have not sent.
// C is in G too, and nobody has a change of it. a1 renames it once G is no
// longer shared.
//   Expect the record in L and C on a1 and a2, and C under its new name.
//   Expect it too in the "(unsynced, from …)" copy of L that m keeps, which
//   shows a placeholder.
import type { Device } from '../lab.js';
import {
  accept,
  createFolder,
  createNote,
  drawEmbed,
  moveFolder,
  moveNote,
  removeMember,
  rename,
  share,
  stopSharing
} from '../helpers/data.js';
import { notes, wasShared } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { step, steps } from '../helpers/sync.js';
import { openNote, reload, waitInPage } from '../helpers/ui.js';

// A name that never resolves: the frame is there, but nothing is fetched.
const LINK = 'https://embed.invalid/';

/** What the open drawing shows for its embed. */
const shownEmbed = (d: Device) =>
  waitInPage(d, 'the drawing shows no embed', () => {
    if (document.querySelector('.freeform-embed-placeholder'))
      return 'placeholder';
    return (
      document.querySelector('.excalidraw iframe[src*="embed.invalid"]') &&
      'frame'
    );
  });

const expand = (d: Device, folder: string) =>
  waitInPage(
    d,
    `no folder ${folder} to open`,
    (name: string) => {
      const row = Array.from(
        document.querySelectorAll<HTMLElement>('button[data-file-tree-node]')
      ).find((button) => button.textContent?.trim() === name);
      if (row?.ariaExpanded === 'false') row.click();
      return !!row;
    },
    folder
  );

await scenario(
  { devices: { a1: 'owner', a2: 'owner', m: 'member' }, fresh: 'owner' },
  async ({ d: { a1, a2, m }, accounts, problems }) => {
    const f = await createFolder(a1, 'SL F');
    const g = await createFolder(a1, 'SL G');
    await step(a1);
    for (const folder of [f, g])
      await share(a1, folder, accounts.member.username);
    await step(a1);
    await accept(m);
    const inner = await createFolder(a1, 'SL I', f);
    const ids = {
      D: await createNote(a1, 'SL D', f, 'freeform'),
      E: await createNote(a1, 'SL E', inner, 'freeform'),
      O: await createNote(a1, 'SL O', null, 'freeform'),
      L: await createNote(a1, 'SL L', g, 'freeform'),
      C: await createNote(a1, 'SL C', g, 'freeform')
    };
    for (const key of ['O', 'L', 'C'] as const)
      await drawEmbed(a1, ids[key], `EMBED-${key}`, LINK);
    await steps([a1, m, a2]);
    await drawEmbed(m, ids.D, 'EMBED-D', LINK);
    await drawEmbed(m, ids.E, 'EMBED-E', LINK);
    await steps([m, a1, a2]);
    for (const [key, id] of Object.entries(ids))
      if (wasShared(a1, id)) problems.push(`a1: ${key} has the record early`);

    await moveNote(a1, ids.D, null);
    await moveFolder(a1, inner, null);
    await rename(m, ids.L, 'SL L of m');
    await rename(a2, ids.L, 'SL L of a2');
    await removeMember(a1, g, accounts.member.username);
    await step(m);
    await stopSharing(a1, g);
    await rename(a1, ids.C, 'SL C of a1');
    await steps([a1, a2, m], 3);

    for (const d of [a1, a2])
      for (const [key, id] of Object.entries(ids))
        if (wasShared(d, id) !== (key !== 'O'))
          problems.push(
            `${d.name}: ${key} ${key === 'O' ? 'has a' : 'lacks the'} record`
          );

    const kept = notes(m).find((n) => n.title.startsWith('SL L of m ('));
    if (!kept) problems.push('m: kept no copy of L');
    else {
      if (!wasShared(m, kept.id)) problems.push('m: L lacks the record');
      await reload(m);
      await openNote(m, kept.id);
      const shown = await shownEmbed(m);
      if (shown !== 'placeholder') problems.push(`m: L shows a ${shown}`);
    }

    await reload(a2);
    for (const [key, want] of [
      ['O', 'frame'],
      ['D', 'placeholder'],
      ['E', 'placeholder']
    ] as const) {
      if (key === 'E') await expand(a2, 'SL I');
      await openNote(a2, ids[key]);
      const shown = await shownEmbed(a2);
      if (shown !== want)
        problems.push(`a2: ${key} shows a ${shown}, want a ${want}`);
      // The next drawing must not be judged by this one's embed.
      await reload(a2);
    }

    // Excalidraw fills in the fields the planted elements lack.
    await steps([a2, a1, m]);

    const owners = ['a1', 'a2'];
    return {
      notes: [
        { title: 'SL D', id: ids.D, at: '/', seen: owners, marks: ['EMBED-D'] },
        {
          title: 'SL E',
          id: ids.E,
          at: '/SL I',
          seen: owners,
          marks: ['EMBED-E']
        },
        { title: 'SL O', id: ids.O, at: '/', seen: owners, marks: ['EMBED-O'] },
        {
          title: 'SL L of a2',
          id: ids.L,
          at: '/SL G',
          seen: owners,
          marks: ['EMBED-L']
        },
        {
          title: 'SL C of a1',
          id: ids.C,
          at: '/SL G',
          seen: owners,
          marks: ['EMBED-C']
        },
        {
          title: 'SL L of m (unsynced, from SL G)',
          notId: ids.L,
          at: '/',
          seen: ['m'],
          marks: ['EMBED-L']
        }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL G', at: '/SL G', seen: owners },
        { name: 'SL I', at: '/SL I', seen: owners }
      ]
    };
  }
);
