import { execFileSync } from 'node:child_process';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { expect, type Locator, type Page } from '@playwright/test';
import { nativeClient } from './binaries.mjs';

export const PASSWORD = 'correct horse battery staple';

export function newUsername(role: string): string {
  return `bs-${role}-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
}

interface Dump {
  folders: { id: string; name: string; parent: string | null }[];
  notes: {
    id: string;
    title: string;
    body: string;
    folder: string | null;
    tags: string[];
    trashed: boolean;
  }[];
}

/** A device running the app's own sync engine natively, on a database of
 *  its own. */
export class NativeDevice {
  private readonly database = join(
    mkdtempSync(join(tmpdir(), 'mindstream-native-')),
    'vault.db'
  );

  constructor(
    private readonly serverUrl: string,
    readonly username: string
  ) {}

  private run(...args: string[]): string {
    return execFileSync(
      nativeClient(),
      [this.serverUrl, this.username, PASSWORD, this.database, ...args],
      { encoding: 'utf8' }
    );
  }

  signup() {
    this.run('signup');
  }
  folder(name: string) {
    this.run('folder', name);
  }
  note(title: string, body: string, folder = '', tag?: string) {
    this.run('note', title, body, folder, ...(tag ? [tag] : []));
  }
  /** Create the notes "Note 1" to "Note `count`". */
  notes(count: number) {
    this.run('notes', String(count));
  }
  /** Delete the notes whose title starts with `prefix` for good. */
  purge(prefix: string) {
    this.run('purge', prefix);
  }
  /** Put the note `title` in the trash as if that had been `days` ago. */
  trash(title: string, days: number) {
    const db = new DatabaseSync(this.database);
    db.function('nfc', (text) => String(text).normalize('NFC'));
    db.prepare(
      `UPDATE notes SET trashed_at = ?1, modified = ?1, moved_at = ?1,
         rev = rev + 1 WHERE title = ?2`
    ).run(Date.now() - days * 86_400_000, title);
    db.close();
  }
  /** Choose for the account how many days trash stays, zero for ever. The
   *  next sync writes it. */
  keepTrash(days: number) {
    const db = new DatabaseSync(this.database);
    db.prepare('UPDATE trash_retention SET pick = ?, offered = 1').run(days);
    db.close();
  }
  /** The titles of the notes in the trash. */
  trashed(): string[] {
    return this.dump()
      .notes.filter((note) => note.trashed)
      .map((note) => note.title);
  }
  /** Share the folder `folder` with `username`, who may edit it. */
  share(folder: string, username: string) {
    this.run('share', folder, username);
  }
  /** An invite link to the folder `folder`, which lets people edit it. */
  link(folder: string): string {
    return this.run('link', folder).trim();
  }
  /** Accept every invitation to a shared folder. */
  accept() {
    this.run('accept');
  }
  sync() {
    return JSON.parse(this.run('sync')) as Record<string, number>;
  }
  dump(): Dump {
    return JSON.parse(this.run('dump')) as Dump;
  }
}

/** The app's vault worker. `ended` once the app has terminated it. */
type VaultWorker = Worker & { ended?: true };
type VaultWindow = Window & { vaultWorker: VaultWorker };

/** Keep a handle on the app's vault worker, to read what it saved. */
export async function observeStorage(page: Page) {
  await page.addInitScript(() => {
    const NativeWorker = window.Worker;
    window.Worker = class extends NativeWorker {
      ended?: true;
      postMessage(message: unknown, options?: StructuredSerializeOptions) {
        const raw = message as { method?: string; args?: { scope?: string } };
        super.postMessage(message, options);
        if (raw.method === 'open' && raw.args?.scope === 'vault') {
          (window as unknown as VaultWindow).vaultWorker = this;
          window.dispatchEvent(new Event('vault-worker'));
        }
      }
      terminate() {
        super.terminate();
        this.ended = true;
        this.dispatchEvent(new Event('ended'));
      }
    };
  });
}

/** Ask the vault worker the app uses. One that the app ends before it answers
 *  never will, so the question goes to the worker that replaces it. That is
 *  why only commands that read may be asked. */
async function askVault<T>(
  page: Page,
  command:
    | 'list_notes'
    | 'load_note'
    | 'list_note_versions'
    | 'load_note_version',
  args: unknown
): Promise<T> {
  return page.evaluate(
    ({ command, args }) => {
      const replacement = () =>
        new Promise((resolve) =>
          window.addEventListener('vault-worker', resolve, { once: true })
        ).then(ask);
      const ask = (): Promise<unknown> => {
        const worker = (window as unknown as VaultWindow).vaultWorker;
        if (worker.ended) return replacement();
        return new Promise((resolve, reject) => {
          const id = Math.floor(Math.random() * 1_000_000_000) + 10_000;
          const ended = () => resolve(replacement());
          const receive = (event: MessageEvent) => {
            if (event.data.id !== id) return;
            worker.removeEventListener('message', receive);
            worker.removeEventListener('ended', ended);
            if (event.data.ok) resolve(event.data.result);
            else reject(new Error(JSON.stringify(event.data.error)));
          };
          worker.addEventListener('message', receive);
          worker.addEventListener('ended', ended);
          worker.postMessage({ id, method: 'invoke', args: { command, args } });
        });
      };
      return ask();
    },
    { command, args }
  ) as Promise<T>;
}

/** The titles of the notes outside the trash, as the vault holds them. */
export async function noteTitles(page: Page): Promise<string[]> {
  const notes = await askVault<{ title: string }[]>(page, 'list_notes', {});
  return notes.map((note) => note.title);
}

async function noteId(page: Page, title: string) {
  const notes = await askVault<{ id: string; title: string }[]>(
    page,
    'list_notes',
    {}
  );
  return notes.find((candidate) => candidate.title === title)?.id;
}

/** The saved body of the note titled `title`, as the vault holds it. */
export async function savedBody(page: Page, title: string): Promise<string> {
  const id = await noteId(page, title);
  if (!id) return '';
  return (await askVault<{ body: string }>(page, 'load_note', { id })).body;
}

/** The history of the note titled `title`, newest version first. */
export async function versionsOf(page: Page, title: string) {
  const versions = await askVault<{ id: string; origin: string }[]>(
    page,
    'list_note_versions',
    { noteId: await noteId(page, title) }
  );
  const bodies = [];
  for (const { id, origin } of versions) {
    const { body } = await askVault<{ body: string }>(
      page,
      'load_note_version',
      { versionId: id }
    );
    bodies.push({ origin, body: body.trim() });
  }
  return bodies;
}

/** The titles of the notes in the trash, as the vault holds them. */
export async function trashedTitles(page: Page): Promise<string[]> {
  const notes = await askVault<{ title: string; trashed: boolean }[]>(
    page,
    'list_notes',
    { includeTrashed: true }
  );
  return notes.filter((note) => note.trashed).map((note) => note.title);
}

/** Watches for the app's next `command`. The function it returns waits until
 *  the vault has answered that, in whichever worker holds it by then: a clock
 *  that jumps ends the request in flight, and its worker with it. */
export async function watchVault(page: Page, command: string) {
  const watch = await page.evaluateHandle((command) => {
    const workers = window.Worker.prototype;
    const post = workers.postMessage;
    const answered = new Promise<void>((resolve) => {
      workers.postMessage = function (
        this: Worker,
        message: { id: number; args?: { command?: string } },
        options?: StructuredSerializeOptions
      ) {
        if (message.args?.command === command)
          this.addEventListener('message', ({ data }) => {
            if (data.id === message.id) resolve();
          });
        post.call(this, message, options);
      };
    });
    return { answered };
  }, command);
  return () => watch.evaluate(({ answered }) => answered);
}

export async function openApp(page: Page) {
  await page.goto('/');
  await expect(
    page.getByRole('button', { name: 'Welcome', exact: true })
  ).toBeVisible({ timeout: 60_000 });
}

export async function openAccount(page: Page): Promise<Locator> {
  await page
    .getByRole('button', { name: 'Open settings', exact: true })
    .click();
  const settings = page.getByRole('dialog');
  await settings
    .getByRole('button', { name: /^Account/ })
    .first()
    .click();
  return settings;
}

/** Sign in from the account settings, with syncs started by hand only, so
 *  that each test decides when one runs. Leaves the settings open. */
export async function signIn(
  page: Page,
  username: string,
  { remember = true } = {}
): Promise<Locator> {
  const settings = await openAccount(page);
  const frequency = settings.getByRole('button', {
    name: 'Sync frequency',
    exact: true
  });
  await frequency.click();
  await page.getByRole('option', { name: 'Manual only' }).click();
  await expect(frequency).toHaveAttribute('aria-expanded', 'false');
  await settings.getByText('Self-hosted', { exact: true }).first().click();
  await expect(settings.getByTestId('account-browser-server')).toHaveText(
    new URL('/', page.url()).href
  );
  await settings.getByLabel('Username').fill(username);
  await settings.getByLabel('Password', { exact: true }).fill(PASSWORD);
  const keep = settings.getByTestId('account-remember');
  await expect(keep).toBeChecked();
  if (!remember) await keep.uncheck();
  await settings.getByRole('button', { name: 'Sign in', exact: true }).click();
  await expect(settings.getByTestId('account-username')).toHaveText(username, {
    timeout: 60_000
  });
  return settings;
}

/** Sync from the open account settings, and wait for its report. */
export async function syncNow(settings: Locator, report: RegExp) {
  await settings.getByRole('button', { name: 'Sync now' }).click();
  await expect(settings.getByText(report)).toBeVisible({ timeout: 60_000 });
}

export function fileTree(page: Page) {
  return page.getByRole('group', { name: 'File tree' });
}

export async function showTreeSource(page: Page, label: 'Home' | 'Shared') {
  await page
    .getByRole('navigation', { name: 'Primary' })
    .getByRole('button', { name: label, exact: true })
    .click();
}
