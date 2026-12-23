// A drawing keeps the limits on its web embeds after it leaves a shared
// folder, on the owner's other device too. The member puts an embed into D
// and E, both made in the shared folder F, E in its subfolder I. a1 moves D
// and I to the vault. O, with the same embed, was never shared.
//   Expect the record in D and E on a1 and a2, and none in O.
//   On a2, D and E show a placeholder and O loads the embed.
import type { Device } from '../lab.js';
import {
  accept,
  createFolder,
  createNote,
  drawEmbed,
  moveFolder,
  moveNote,
  share
} from '../helpers/data.js';
import { wasShared } from '../helpers/read.js';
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
    await step(a1);
    await share(a1, f, accounts.member.username);
    await step(a1);
    await accept(m);
    const inner = await createFolder(a1, 'SL I', f);
    const ids = {
      D: await createNote(a1, 'SL D', f, 'freeform'),
      E: await createNote(a1, 'SL E', inner, 'freeform'),
      O: await createNote(a1, 'SL O', null, 'freeform')
    };
    await drawEmbed(a1, ids.O, 'EMBED-O', LINK);
    await steps([a1, m, a2]);
    await drawEmbed(m, ids.D, 'EMBED-D', LINK);
    await drawEmbed(m, ids.E, 'EMBED-E', LINK);
    await steps([m, a1, a2]);
    for (const [key, id] of Object.entries(ids))
      if (wasShared(a1, id)) problems.push(`a1: ${key} has the record early`);

    await moveNote(a1, ids.D, null);
    await moveFolder(a1, inner, null);
    await steps([a1, a2, m], 3);

    for (const d of [a1, a2])
      for (const [key, id] of Object.entries(ids))
        if (wasShared(d, id) !== (key !== 'O'))
          problems.push(
            `${d.name}: ${key} ${key === 'O' ? 'has a' : 'lacks the'} record`
          );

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
    await steps([a2, a1]);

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
        { title: 'SL O', id: ids.O, at: '/', seen: owners, marks: ['EMBED-O'] }
      ],
      folders: [
        { name: 'SL F', at: 'S:/SL F' },
        { name: 'SL I', at: '/SL I', seen: owners }
      ]
    };
  }
);
