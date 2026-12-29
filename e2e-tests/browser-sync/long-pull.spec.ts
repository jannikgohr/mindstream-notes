/**
 * The vault's worker answers the page while it writes a long pull. A row of
 * deletes needs no request to the server, so the worker lets others in after
 * each commit: what they do there has to outlast the rest of the pull.
 */
import { expect, test, type Page } from '@playwright/test';
import {
  fileTree,
  NativeDevice,
  newUsername,
  noteTitles,
  observeStorage,
  openAccount,
  openApp,
  savedBody,
  signIn,
  syncNow
} from './helpers';

const DELETED = 'Note ';

/** What the vault's worker says of itself, in order with its answers. */
type Said = { server?: 'asked' | 'answered'; gap?: true };

/** Has the worker tell the page of its requests to the server and of the
 *  gaps in a pull, which `hold` keeps open until `release`. */
async function watchPulls(page: Page) {
  await page.route(/\/sqlite\.worker[^/]*\.js$/, async (route) => {
    const response = await route.fetch();
    await route.fulfill({
      response,
      body: `const send = self.fetch;
        self.fetch = async (...args) => {
          self.postMessage({ server: 'asked' });
          try {
            return await send(...args);
          } finally {
            self.postMessage({ server: 'answered' });
          }
        };
        let gate, open;
        const gates = new BroadcastChannel('pull-gate');
        gates.onmessage = ({ data }) => {
          if (data === 'hold') gate = new Promise((resolve) => (open = resolve));
          else open?.();
        };
        const Channel = self.MessageChannel;
        self.MessageChannel = class extends Channel {
          constructor() {
            super();
            const post = this.port2.postMessage.bind(this.port2);
            this.port2.postMessage = (message) => {
              self.postMessage({ gap: true });
              Promise.resolve(gate).then(() => post(message));
            };
          }
        };
        ${await response.text()}`
    });
  });
  await observeStorage(page);
}

const gate = (page: Page, message: 'hold' | 'release') =>
  page.evaluate((message) => {
    const gates = new BroadcastChannel('pull-gate');
    gates.postMessage(message);
    gates.close();
  }, message);

/** Starts a sync and stops it in the first gap of its pull. */
async function syncIntoGap(page: Page) {
  await gate(page, 'hold');
  const reached = await page.evaluateHandle(() => {
    const worker = (window as unknown as { vaultWorker: Worker }).vaultWorker;
    const gap = new Promise<void>((resolve) =>
      worker.addEventListener('message', ({ data }) => {
        if (data.gap) resolve();
      })
    );
    return { gap };
  });
  await page.getByRole('button', { name: 'Sync now' }).click();
  await reached.evaluate(({ gap }) => gap);
}

/** A browser with the notes of a device that then deletes `count` of them. */
async function browserBehind(page: Page, native: NativeDevice, count: number) {
  native.signup();
  native.note('Kept', 'As it was');
  native.note('Dropped', 'To the trash');
  native.notes(count);
  native.sync();
  await watchPulls(page);
  await openApp(page);
  const settings = await signIn(page, native.username);
  await syncNow(settings, new RegExp(`Notes pulled: ${count + 2}`));
  native.purge(DELETED);
  native.sync();
  return settings;
}

const deleted = (titles: string[]) =>
  titles.filter((title) => title.startsWith(DELETED));

test('the vault answers while a long row of deletes is written', async ({
  page,
  baseURL
}) => {
  const native = new NativeDevice(`${baseURL}/`, newUsername('deletes'));
  const settings = await browserBehind(page, native, 100);

  // Asks again and again until the sync is over, and counts the answers
  // between two requests to the server.
  const asked = await page.evaluateHandle(() => {
    const worker = (window as unknown as { vaultWorker: Worker }).vaultWorker;
    const post = worker.postMessage.bind(worker);
    let id = 1_000_000;
    let sync: number | undefined;
    let waiting = 0;
    let answers = 0;
    let most = 0;
    const ask = () =>
      post({
        id: ++id,
        method: 'invoke',
        args: { command: 'list_notes', args: {} }
      });
    worker.postMessage = (message: {
      id: number;
      args?: { command?: string };
    }) => {
      if (message.args?.command === 'sync') sync = message.id;
      post(message);
    };
    const over = new Promise<number>((resolve) => {
      worker.addEventListener('message', function listen({ data }) {
        const { server } = data as Said;
        if (server) {
          waiting += server === 'asked' ? 1 : -1;
          answers = 0;
        } else if (data.id === sync) {
          worker.removeEventListener('message', listen);
          resolve(most);
        } else if (data.id === id) {
          if (sync !== undefined && !waiting) most = Math.max(most, ++answers);
          ask();
        }
      });
      ask();
    });
    return { over };
  });
  await settings.getByRole('button', { name: 'Sync now' }).click();
  // 20 deletes go in one commit.
  expect(await asked.evaluate(({ over }) => over)).toBeGreaterThan(3);
  expect(deleted(await noteTitles(page))).toEqual([]);
});

test.describe('in the middle of a pull', () => {
  // Every row of the tree is drawn.
  test.use({ viewport: { width: 1280, height: 2000 } });

  test('an edit and a delete stay', async ({ page, baseURL }) => {
    const native = new NativeDevice(`${baseURL}/`, newUsername('edit'));
    await browserBehind(page, native, 30);
    await syncIntoGap(page);
    // One whose delete comes after the gap: the edit wins, as it does when
    // it was made before the sync.
    const [doomed] = deleted(await noteTitles(page));
    await page.keyboard.press('Escape');
    const note = (name: string) =>
      fileTree(page).getByRole('button', { name, exact: true });

    for (const title of ['Kept', doomed]) {
      await note(title).click();
      const editor = page.locator('.ProseMirror:visible');
      await expect(editor).toHaveCount(1);
      await editor.fill(`Written in the gap of ${title}`);
      await expect
        .poll(() => savedBody(page, title))
        .toContain('Written in the gap');
    }
    await note('Dropped').click({ button: 'right' });
    await page.getByRole('menuitem', { name: /^Delete\b/ }).click();
    await expect(note('Dropped')).toHaveCount(0);

    await gate(page, 'release');
    await expect
      .poll(async () => deleted(await noteTitles(page)))
      .toEqual([doomed]);
    // The same sync sends both.
    const settings = await openAccount(page);
    await expect(
      settings.getByRole('button', { name: 'Sync now' })
    ).toBeEnabled({ timeout: 60_000 });
    native.sync();
    const notes = native.dump().notes;
    for (const title of ['Kept', doomed])
      expect(notes.find((note) => note.title === title)?.body).toContain(
        `Written in the gap of ${title}`
      );
    expect(native.trashed()).toEqual(['Dropped']);
    expect(deleted(notes.map((note) => note.title))).toEqual([doomed]);
  });

  test('a page that goes leaves whole commits, and the next sync ends the pull', async ({
    page,
    baseURL
  }) => {
    const native = new NativeDevice(`${baseURL}/`, newUsername('leave'));
    await browserBehind(page, native, 60);
    await syncIntoGap(page);
    await page.reload();
    await openApp(page);
    expect(deleted(await noteTitles(page))).toHaveLength(40);
    await syncNow(await openAccount(page), /Notes pulled/);
    expect((await noteTitles(page)).sort()).toEqual(
      expect.arrayContaining(['Dropped', 'Kept'])
    );
    expect(deleted(await noteTitles(page))).toEqual([]);
  });
});
