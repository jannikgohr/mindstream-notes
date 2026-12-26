// Two devices type into one Markdown note while offline, in the same
// paragraph. After they sync, each device's body holds both edits, so search
// finds both words on both devices, and further syncs change nothing.
import type { Device } from '../lab.js';
import { append, createNote } from '../helpers/data.js';
import { say } from '../helpers/log.js';
import { scenario } from '../helpers/scenario.js';
import { steps } from '../helpers/sync.js';
import { openNote, typeAtEnd } from '../helpers/ui.js';

const WORDS = ['alphaoneword', 'betatwoword'];

await scenario(
  { devices: { a1: 'owner', a2: 'owner' } },
  async ({ d: { a1, a2 }, problems }) => {
    const row = (d: Device) =>
      d.query<{ body: string; unsent: number }>(
        'SELECT body, rev > pushed_rev AS unsent FROM notes WHERE id = ?',
        id
      )[0];
    // The command answers with how many hits it sent to the channel.
    const found = async (d: Device, word: string) =>
      (await d.invoke<number>('search_notes', {
        query: word,
        onHits: '__CHANNEL__:0'
      })) === 1;
    const saved = (d: Device, word: string) =>
      d.client.waitUntil(async () => row(d).body.includes(word), {
        timeout: 20_000,
        timeoutMsg: `${d.name}: the editor did not save ${word}`
      });

    const id = await createNote(a1, 'SL Body', null);
    await append(a1, id, 'SEED');
    await steps([a1, a2]);

    // Both type at the end of the same paragraph, each offline.
    for (const [d, word] of [
      [a1, WORDS[0]],
      [a2, WORDS[1]]
    ] as const) {
      await openNote(d, id);
      await typeAtEnd(d, ` ${word}`);
      await saved(d, word);
    }

    await steps([a1, a2, a1]);
    const bodies: string[] = [];
    for (const d of [a1, a2]) {
      const { body, unsent } = row(d);
      say(`${d.name}: ${JSON.stringify(body)}, unsent ${unsent}`);
      bodies.push(body);
      for (const word of WORDS) {
        if (!body.includes(word))
          problems.push(`${d.name}: body lacks ${word}`);
        if (!(await found(d, word)))
          problems.push(`${d.name}: search misses ${word}`);
      }
    }
    if (bodies[0] !== bodies[1])
      problems.push(`the bodies differ: ${JSON.stringify(bodies)}`);

    // Settled: more syncs push nothing and leave each body as it is.
    await steps([a1, a2], 2);
    for (const [i, d] of [a1, a2].entries()) {
      const { body, unsent } = row(d);
      if (body !== bodies[i])
        problems.push(`${d.name}: the body changed again`);
      if (unsent) problems.push(`${d.name}: still has something to push`);
    }

    return {
      notes: [{ title: 'SL Body', id, at: '/', marks: ['SEED', ...WORDS] }],
      folders: []
    };
  }
);
