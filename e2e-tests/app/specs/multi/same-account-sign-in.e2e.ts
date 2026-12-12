/**
 * T4 — flow 6.4: signing out and back in to the same account on the same
 * server must not upload the vault a second time. A sign-out keeps the vault's
 * collection and the items it synced, so the next sign-in has nothing new to
 * push. Only browserA takes part.
 */

import { expect } from '@wdio/globals';

import {
  provisionTwoAccounts,
  vaultItemCount
} from '../../helpers/accounts.js';
import { backendUrl } from '../../helpers/backend.js';
import {
  loginClient,
  signOutClient,
  syncClient,
  waitForClientsReady
} from '../../helpers/harness.js';
import { invokeTauri } from '../../helpers/tauri.js';

declare const browserA: WebdriverIO.Browser;
declare const browserB: WebdriverIO.Browser;

describe('T4 same-account sign-in', function () {
  it('signing out and back in does not duplicate the vault (6.4)', async () => {
    await waitForClientsReady({ browserA, browserB });
    const server = backendUrl();
    const { sender: account } = await provisionTwoAccounts(server);
    const login = {
      serverUrl: server,
      username: account.username,
      password: account.password
    };

    await loginClient(browserA, login);
    const run = Date.now();
    const titles = [1, 2, 3].map((n) => `Sign in again ${n} ${run}`);
    for (const title of titles)
      await invokeTauri(browserA, 'create_note', {
        input: {
          title,
          body: title,
          parent_collection_id: null,
          note_kind: 'markdown'
        }
      });
    await syncClient(browserA);
    const pushed = await vaultItemCount(server, account);
    expect(pushed).toBeGreaterThanOrEqual(titles.length);

    await signOutClient(browserA);
    await loginClient(browserA, login);
    await syncClient(browserA);

    expect(await vaultItemCount(server, account)).toBe(pushed);
    const notes = await invokeTauri<{ title: string }[]>(
      browserA,
      'list_notes'
    );
    for (const title of titles)
      expect(notes.filter((note) => note.title === title)).toHaveLength(1);
  });
});
