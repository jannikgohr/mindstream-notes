// Sharing a folder while a sync of the same device runs. Before each race
// a1 signs out and back in, so that sync fetches the full list of shared
// folders. The invite starts 50, 300 or 800 ms after the sync; P4 is shared
// with no sync running. Every folder must stay shared, and m sees its note.
import { accept, createFolder, seededNotes, share } from '../helpers/data.js';
import { log } from '../helpers/log.js';
import { folders } from '../helpers/read.js';
import { scenario } from '../helpers/scenario.js';
import { online, signIn, signOut, step, steps } from '../helpers/sync.js';

const delays = { P1: 50, P2: 300, P3: 800 };

await scenario(
  { devices: { a1: 'owner', m: 'member' } },
  async ({ d: { a1, m }, accounts, problems }) => {
    const ids: Record<string, string> = {};
    const folder: Record<string, string> = {};
    for (const key of ['P1', 'P2', 'P3', 'P4']) {
      folder[key] = await createFolder(a1, `SL ${key}`);
      Object.assign(ids, await seededNotes(a1, folder[key], [`${key}N`]));
    }
    await step(a1);

    for (const [key, delay] of Object.entries(delays)) {
      await signOut(a1);
      await signIn(a1, accounts.owner);
      const result = await online(a1, () =>
        a1.client.executeAsync(
          (
            id: string,
            username: string,
            ms: number,
            done: (v: unknown) => void
          ) => {
            const { invoke } = (
              window as unknown as {
                __TAURI_INTERNALS__: {
                  invoke(c: string, a: unknown): Promise<unknown>;
                };
              }
            ).__TAURI_INTERNALS__;
            const outcome = (p: Promise<unknown>) =>
              p.then(
                () => 'ok',
                (e: unknown) => `error ${JSON.stringify(e)}`
              );
            const synced = outcome(invoke('sync_now', {}));
            const invited = new Promise((r) => setTimeout(r, ms)).then(() =>
              outcome(
                invoke('invite_collection', {
                  input: {
                    collection_id: id,
                    username,
                    access_level: 'read_write'
                  }
                })
              )
            );
            Promise.all([synced, invited]).then(done);
          },
          folder[key],
          accounts.member.username,
          delay
        )
      );
      log('raced', { key, delay, result });
    }
    await share(a1, folder.P4, accounts.member.username);
    await steps([a1], 3);
    await accept(m);
    await steps([a1, m], 4);

    for (const f of folders(a1)) {
      if (!f.shared_by_me || !f.share_scope_id)
        problems.push(`a1: ${f.name} is no longer shared`);
    }
    return {
      notes: Object.keys(folder).map((key) => ({
        title: `SL ${key}N`,
        id: ids[`${key}N`],
        at: `S:/SL ${key}`,
        marks: [`SEED-${key}N`]
      })),
      folders: Object.keys(folder).map((key) => ({
        name: `SL ${key}`,
        at: `S:/SL ${key}`
      }))
    };
  }
);
