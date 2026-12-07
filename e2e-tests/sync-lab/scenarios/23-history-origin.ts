// Note history tells edits that arrived through sync from edits made here.
// a1 writes, a2 pulls: each pulled change is a remote version on a2. An edit
// a2 saves is its own, and a pull over an edit a2 has not captured yet
// leaves that window to a2.
// The same with the note open on a2: its history panel lists each pull
// without a click, and so it does for a PDF open in the viewer.
import type { Device } from '../lab.js';
import { annotate, append, createNote, importPdf } from '../helpers/data.js';
import { say } from '../helpers/log.js';
import { scenario } from '../helpers/scenario.js';
import { step, steps } from '../helpers/sync.js';
import {
  click,
  historyOrigins,
  openNote,
  typeAtEnd,
  waitInPage
} from '../helpers/ui.js';

const history = (d: Device, id: string) =>
  d
    .query<{
      action: string;
      origin: string;
    }>(
      `SELECT action, origin FROM note_versions WHERE note_id = ?
        ORDER BY created, rowid`,
      id
    )
    .map((v) => `${v.action}/${v.origin}`);

/** What the editors do once edits stop: capture the saved state as local. */
const captureHere = (d: Device, noteId: string) =>
  d.invoke('capture_current_note_version', {
    noteId,
    action: 'edited',
    origin: 'local',
    refVersionId: null
  });

await scenario(
  { devices: { a1: 'owner', a2: 'owner' } },
  async ({ d: { a1, a2 }, problems }) => {
    const check = (label: string, want: string[]) => {
      const got = history(a2, id);
      say(`${label}: ${got.join(', ')}`);
      if (got.join() !== want.join())
        problems.push(
          `${label}: want ${want.join(', ')}, got ${got.join(', ')}`
        );
    };

    const id = await createNote(a1, 'SL H', null);
    await append(a1, id, 'A1-1');
    await step(a1);
    await step(a2);
    check('pulled new note', ['created/remote']);

    await append(a1, id, 'A1-2');
    await step(a1);
    await step(a2);
    check('pulled edit', ['created/remote', 'edited/remote']);

    await append(a2, id, 'A2-1');
    await captureHere(a2, id);
    check('edit here', ['created/remote', 'edited/remote', 'edited/local']);

    await append(a2, id, 'A2-2');
    await append(a1, id, 'A1-3');
    await step(a1);
    await step(a2);
    check('pull over an edit here', [
      'created/remote',
      'edited/remote',
      'edited/local'
    ]);
    await captureHere(a2, id);
    check('that window captured', [
      'created/remote',
      'edited/remote',
      'edited/local',
      'edited/local'
    ]);

    // The panel of a note open on a2, which no one clicks to refresh.
    const open = await createNote(a1, 'SL O', null, 'markdown', 'SEED-O');
    const pdf = await importPdf(a1, 'SL pdf', null);
    await step(a1);
    await step(a2);

    /** Wait for the panel to settle on `want` as its newest, as the
     *  database has it. */
    const newest = async (label: string, noteId: string, want: string) => {
      const ok = await a2.client
        .waitUntil(
          async () =>
            (await historyOrigins(a2))[0] === want &&
            history(a2, noteId).at(-1)?.endsWith(`/${want}`),
          { timeout: 20_000 }
        )
        .then(
          () => true,
          () => false
        );
      const panel = (await historyOrigins(a2)).join(', ');
      say(`${label}: panel ${panel}; database ${history(a2, noteId)}`);
      if (!ok) problems.push(`${label}: want newest ${want}, panel ${panel}`);
    };
    /** The panel lists more than `count` versions, with no click. */
    const listsMore = (label: string, count: number) =>
      waitInPage(
        a2,
        `${label}: the panel did not list the pull by itself`,
        (n: number) =>
          Array.from(document.querySelectorAll('ul > li > button')).filter(
            (entry) => /From sync|This device/.test(entry.textContent ?? '')
          ).length > n,
        count
      );
    const editorHolds = (marker: string) =>
      waitInPage(
        a2,
        `the open editor never showed ${marker}`,
        (m: string) =>
          !!document.querySelector('.ProseMirror')?.textContent?.includes(m),
        marker
      );

    await openNote(a2, open);
    await listsMore('opened note', 0);
    let shown = (await historyOrigins(a2)).length;
    await append(a1, open, 'A1-O1');
    await step(a1);
    await step(a2);
    await editorHolds('A1-O1');
    await listsMore('open note', shown);
    await newest('open note, pulled edit', open, 'remote');

    await typeAtEnd(a2, ' A2-O1');
    await a2.client.waitUntil(
      async () =>
        (
          await a2.invoke<{ body: string }>('load_note', { id: open })
        ).body.includes('A2-O1'),
      { timeout: 30_000, timeoutMsg: 'a2 never saved its edit' }
    );
    await append(a1, open, 'A1-O2');
    await step(a1);
    await step(a2);
    await editorHolds('A1-O2');
    await click(a2, 'button[aria-label="Refresh history"]');
    await newest('open note, edits on both', open, 'local');

    await openNote(a2, pdf);
    // The panel keeps the last note's versions until the PDF's load.
    await a2.client.waitUntil(
      async () => (await historyOrigins(a2)).length === history(a2, pdf).length,
      {
        timeout: 20_000,
        timeoutMsg: "the panel never showed the PDF's history"
      }
    );
    shown = (await historyOrigins(a2)).length;
    await annotate(a1, pdf, 'A1-PDF');
    await step(a1);
    await step(a2);
    await listsMore('open PDF', shown);
    await newest('open PDF, pulled annotation', pdf, 'remote');

    await steps([a1, a2, a1]);

    return {
      notes: [
        {
          title: 'SL H',
          id,
          at: '/',
          marks: ['A1-1', 'A1-2', 'A1-3', 'A2-1', 'A2-2']
        },
        {
          title: 'SL O',
          id: open,
          at: '/',
          marks: ['SEED-O', 'A1-O1', 'A2-O1', 'A1-O2']
        },
        { title: 'SL pdf', id: pdf, at: '/', marks: ['A1-PDF'] }
      ]
    };
  }
);
