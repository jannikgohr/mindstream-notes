/**
 * T3: another program works with the vault the app has open, over the local
 * API, with a token made in the settings. What the API answers is tested in
 * Rust; here it is the whole way from the settings to the open note.
 */

import { createServer, type AddressInfo } from 'node:net';
import { expect } from '@wdio/globals';
import {
  byName,
  clickElement,
  clickName,
  closeSettings,
  setElementValue,
  treeItem,
  waitForShell
} from '../../helpers/harness.js';
import { invokeTauri } from '../../helpers/tauri.js';

/** Suites run side by side, so the default port may be another app's. */
function freePort(): Promise<number> {
  return new Promise((resolve) => {
    const server = createServer().listen(0, '127.0.0.1', () => {
      const { port } = server.address() as AddressInfo;
      server.close(() => resolve(port));
    });
  });
}

describe('T3 local API', function () {
  it('lets a program with a token write into the open vault', async () => {
    await waitForShell();
    const port = await freePort();
    const { active } = await invokeTauri<{ active: string }>(
      browser,
      'list_profiles'
    );
    await invokeTauri(browser, 'patch_ui_setting', {
      expectedVaultId: active,
      id: 'api.port',
      value: port,
      remove: false
    });
    await clickName('Open settings');
    await clickName('Local API');
    await clickElement($('[role="switch"]'));
    await $('[data-testid="api-address"][data-answers="true"]').waitForExist({
      timeout: 30_000
    });
    await clickName('New token');
    const tokens = $('[data-testid="api-tokens"]');
    await setElementValue(tokens.$('input[maxlength]'), 'Assistant');
    await clickElement(tokens.$('button[aria-haspopup="listbox"]'));
    await clickElement(
      tokens.$('.//button[@role="option"][contains(., "Work")]')
    );
    await clickElement(tokens.$('button[type="submit"]'));
    const reveal = $('[data-testid="secret-reveal-text"]');
    await reveal.waitForDisplayed();
    const token = (await reveal.getText()).trim();
    const mcpUrl = await $('[data-testid="api-mcp-url"]').getText();
    await clickElement($('[data-testid="secret-reveal-stored"]'));
    await clickElement($('[data-testid="secret-reveal-done"]'));
    await closeSettings();

    async function call(method: string, path: string, body?: unknown) {
      const answer = await fetch(`http://127.0.0.1:${port}/v1${path}`, {
        method,
        headers: { Authorization: `Bearer ${token}` },
        body: body === undefined ? undefined : JSON.stringify(body)
      });
      return { status: answer.status, body: await answer.json() };
    }
    const made = await call('POST', '/notes', {
      title: 'From outside',
      content: 'The first line.'
    });
    expect(made.status).toBe(201);
    await clickElement(treeItem('Work'));
    await clickElement(treeItem('From outside'));
    await expect(byName('The first line.')).toBeDisplayed();

    const edited = await call('PATCH', `/notes/${made.body.id}`, {
      append: 'A line added later.'
    });
    expect(edited.status).toBe(200);
    await expect(byName('A line added later.')).toBeDisplayed();

    // An AI agent's program, with the address the settings show.
    const answer = await fetch(mcpUrl, {
      method: 'POST',
      headers: { Authorization: `Bearer ${token}` },
      body: JSON.stringify({
        jsonrpc: '2.0',
        id: 1,
        method: 'tools/call',
        params: {
          name: 'append_to_note',
          arguments: { id: made.body.id, content: 'From an agent.' }
        }
      })
    });
    expect((await answer.json()).result.isError).toBe(false);
    await expect(byName('From an agent.')).toBeDisplayed();
  });
});
