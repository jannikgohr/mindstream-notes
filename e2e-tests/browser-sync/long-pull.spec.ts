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

/** Has the vault's worker tell the page of its requests to the server and of
 *  the gaps in a pull. After `hold` each gap stays open until `next`, or until
 *  `release` ends the holding. */
async function watchPulls(page: Page) {
  await page.route(/\/sqlite\.worker[^/]*\.js$/, async (route) => {
    const response = await route.fetch();
    await route.fulfill({
      response,
      body: `const send = self.fetch;
        self.fetch = (...args) => {
          self.postMessage({ asked: true });
          return send(...args);
        };
        let held = false, goOn;
        const gates = new BroadcastChannel('pull-gate');
        gates.onmessage = ({ data }) => {
          held = data === 'hold' || (data === 'next' && held);
          if (data === 'hold') self.postMessage({ held });
          else goOn?.();
        };
        const Channel = self.MessageChannel;
        self.MessageChannel = class extends Channel {
          constructor() {
            super();
            const post = this.port2.postMessage.bind(this.port2);
            this.port2.postMessage = (message) => {
              goOn = () => post(message);
              if (!held) goOn();
              self.postMessage({ gap: true });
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

/** Waits for the worker to say `what`, once `act` has run. */
async function told(
  page: Page,
  what: 'held' | 'gap',
  act: () => Promise<void>
) {
  const heard = await page.evaluateHandle((what) => {
    const worker = (window as unknown as { vaultWorker: Worker }).vaultWorker;
    const said = new Promise<void>((resolve) =>
      worker.addEventListener('message', ({ data }) => {
        if (data[what]) resolve();
      })
    );
    return { said };
  }, what);
  await act();
  await heard.evaluate(({ said }) => said);
}

const hold = (page: Page) => told(page, 'held', () => gate(page, 'hold'));

/** Starts a sync and stops it in the first gap of its pull. */
async function syncIntoGap(page: Page) {
  await hold(page);
  await told(page, 'gap', () =>
    page.getByRole('button', { name: 'Sync now' }).click()
  );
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

  // Asks the vault in every gap and lets the pull go on with the answer.
  // Counts the answers between two requests to the server.
  await hold(page);
  const answers = await page.evaluateHandle(() => {
    const worker = (window as unknown as { vaultWorker: Worker }).vaultWorker;
    const gates = new BroadcastChannel('pull-gate');
    const count = { now: 0, most: 0 };
    const id = 1_000_000;
    worker.addEventListener('message', ({ data }) => {
      if (data.asked) count.now = 0;
      if (data.gap)
        worker.postMessage({
          id,
          method: 'invoke',
          args: { command: 'list_notes', args: {} }
        });
      if (data.id === id) {
        count.most = Math.max(count.most, ++count.now);
        gates.postMessage('next');
      }
    });
    return count;
  });
  await settings.getByRole('button', { name: 'Sync now' }).click();
  await expect.poll(async () => deleted(await noteTitles(page))).toEqual([]);
  // 20 deletes go in one commit.
  expect(await answers.evaluate(({ most }) => most)).toBeGreaterThan(3);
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
    // The report of the sync that sent both, or of one after it.
    await syncNow(
      await openAccount(page),
      /Notes (pulled|pushed)|Already up to date/
    );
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
