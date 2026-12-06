/**
 * Shared steps for the two-account sharing specs (specs/multi/sharing*.e2e.ts).
 * They are one suite split in two files so the multi tier can run them in
 * parallel; each file signs in its own sender and recipient.
 */

import { invokeTauri } from './tauri.js';

import { provisionTwoAccounts, type TwoAccounts } from './accounts.js';
import { backendUrl } from './backend.js';
import {
  clientHelpers,
  loginClient,
  waitForClientsReady,
  type ClientHelpers
} from './harness.js';

/**
 * Two real Etebase signups (not a shared-collection trick) so the sender can
 * resolve the recipient's pubkey via fetch_user_profile, each client signed in
 * through the Account UI. Requires the test stack's AUTO_SIGNUP=true
 * (pnpm backend:test:up).
 *
 * The returned helpers are bound to one browser each: the global `aria/`
 * helpers in harness.ts fan out to BOTH browsers under multiremote, so every
 * seed/click goes through `A` (sender) or `B` (recipient).
 */
export async function signInSenderAndRecipient(
  browserA: WebdriverIO.Browser,
  browserB: WebdriverIO.Browser
): Promise<{ accounts: TwoAccounts; A: ClientHelpers; B: ClientHelpers }> {
  await waitForClientsReady({ browserA, browserB });
  const server = backendUrl();
  const accounts = await provisionTwoAccounts(server);
  await loginClient(browserA, {
    serverUrl: server,
    username: accounts.sender.username,
    password: accounts.sender.password
  });
  await loginClient(browserB, {
    serverUrl: server,
    username: accounts.recipient.username,
    password: accounts.recipient.password
  });
  return { accounts, A: clientHelpers(browserA), B: clientHelpers(browserB) };
}

export async function setSharePermission(
  client: WebdriverIO.Browser,
  optionLabel: string
): Promise<void> {
  await client.execute((label: string) => {
    const field = Array.from(document.querySelectorAll('label')).find(
      (candidate) => candidate.textContent?.includes('Permission')
    );
    const select = field?.querySelector('select');
    if (!select) throw new Error('share permission select not found');
    const option = Array.from(select.options).find(
      (candidate) => candidate.textContent?.trim() === label
    );
    if (!option) throw new Error(`share permission option not found: ${label}`);
    select.value = option.value;
    select.dispatchEvent(new Event('input', { bubbles: true }));
    select.dispatchEvent(new Event('change', { bubbles: true }));
  }, optionLabel);
}

export async function submitShareInvite(
  client: WebdriverIO.Browser
): Promise<void> {
  await client.waitUntil(
    () =>
      client.execute(() => {
        const dialog = document.querySelector<HTMLElement>(
          '[role="dialog"][aria-labelledby="share-collection-title"]'
        );
        const button = Array.from(
          dialog?.querySelectorAll<HTMLButtonElement>('button') ?? []
        ).find((candidate) => candidate.textContent?.trim() === 'Invite');
        return button !== undefined && !button.disabled;
      }),
    {
      timeout: 30_000,
      timeoutMsg: 'share invite button did not enable'
    }
  );

  await client.execute(() => {
    const dialog = document.querySelector<HTMLElement>(
      '[role="dialog"][aria-labelledby="share-collection-title"]'
    );
    const button = Array.from(
      dialog?.querySelectorAll<HTMLButtonElement>('button') ?? []
    ).find((candidate) => candidate.textContent?.trim() === 'Invite');
    if (!button) throw new Error('share invite button not found');
    button.click();
  });
}

export async function expectSharedByMeBadge(
  client: WebdriverIO.Browser,
  folder: string
): Promise<void> {
  await client.waitUntil(
    () =>
      client.execute((folderName: string) => {
        const row = Array.from(
          document.querySelectorAll<HTMLButtonElement>('[data-file-tree-node]')
        ).find((candidate) => candidate.textContent?.includes(folderName));
        return row?.querySelector('svg[aria-label="Shared"]') !== null;
      }, folder),
    {
      timeout: 180_000,
      timeoutMsg: `shared-by-me badge did not appear for ${folder}`
    }
  );
}

export async function selectTreeSource(
  client: WebdriverIO.Browser,
  label: 'Home' | 'Shared'
): Promise<void> {
  await client.execute((sourceLabel: string) => {
    const nav = document.querySelector<HTMLElement>(
      'nav[aria-label="Primary"]'
    );
    const button = nav?.querySelector<HTMLButtonElement>(
      `button[aria-label="${sourceLabel}"]`
    );
    if (!button) throw new Error(`source chip not found: ${sourceLabel}`);
    button.click();
  }, label);
}

/** Click a button by its text inside one dialog, once it can be clicked. */
export async function clickDialogButton(
  client: WebdriverIO.Browser,
  labelledBy: string,
  text: string
): Promise<void> {
  await client.waitUntil(
    () =>
      client.execute(
        (dialogId: string, label: string) => {
          const dialog = document.querySelector<HTMLElement>(
            `[role="dialog"][aria-labelledby="${dialogId}"]`
          );
          const button = Array.from(
            dialog?.querySelectorAll<HTMLButtonElement>('button') ?? []
          ).find((candidate) => candidate.textContent?.trim() === label);
          return button !== undefined && !button.disabled;
        },
        labelledBy,
        text
      ),
    {
      timeout: 30_000,
      timeoutMsg: `"${text}" did not become clickable in ${labelledBy}`
    }
  );
  await client.execute(
    (dialogId: string, label: string) => {
      const dialog = document.querySelector<HTMLElement>(
        `[role="dialog"][aria-labelledby="${dialogId}"]`
      );
      const button = Array.from(
        dialog?.querySelectorAll<HTMLButtonElement>('button') ?? []
      ).find((candidate) => candidate.textContent?.trim() === label);
      if (!button) throw new Error(`button not found: ${label}`);
      button.click();
    },
    labelledBy,
    text
  );
}

/** Click a button by its text in the confirmation that is showing, and hand
 *  back what it said. */
export async function answerConfirmation(
  client: WebdriverIO.Browser,
  text: string
): Promise<string> {
  const open = '[role="alertdialog"][data-state="open"]';
  const dialog = client.$(open);
  await dialog.waitForDisplayed({ timeout: 30_000 });
  const said = await dialog.getText();
  await client.execute((label: string) => {
    const button = Array.from(
      document.querySelectorAll<HTMLButtonElement>(
        '[role="alertdialog"] button'
      )
    ).find((candidate) => candidate.textContent?.trim() === label);
    if (!button) throw new Error(`button not found: ${label}`);
    button.click();
  }, text);
  // The app can ask its next question in this same dialog before it has
  // closed, so what has to go is the question, not the dialog.
  await client.waitUntil(
    async () => {
      const showing = client.$(open);
      return (
        !(await showing.isExisting()) || (await showing.getText()) !== said
      );
    },
    { timeout: 30_000, timeoutMsg: `the app kept asking: ${said}` }
  );
  return said;
}

/** Close whichever sharing dialog is open, if one is. */
export async function closeSharingDialogs(
  client: WebdriverIO.Browser
): Promise<void> {
  await client.execute(() => {
    for (const id of [
      'share-collection-title',
      'manage-access-title',
      'join-link-title'
    ]) {
      document
        .querySelector<HTMLButtonElement>(
          `[role="dialog"][aria-labelledby="${id}"] button[aria-label="Close"]`
        )
        ?.click();
    }
  });
}

/** Open the menu of the file tree's background, as a right-click on the
 *  empty part of the tree does. */
export async function openTreeBackgroundMenu(
  client: WebdriverIO.Browser
): Promise<void> {
  await client.execute(() => {
    const tree = document.querySelector<HTMLElement>(
      '[role="group"][aria-label="File tree"]'
    );
    if (!tree) throw new Error('file tree not found');
    const rect = tree.getBoundingClientRect();
    tree.dispatchEvent(
      new MouseEvent('contextmenu', {
        bubbles: true,
        cancelable: true,
        view: window,
        clientX: rect.left + rect.width / 2,
        clientY: rect.bottom - 8,
        button: 2,
        buttons: 2
      })
    );
  });
}

export interface CollectionRow {
  id: string;
  name: string;
  parent_collection_id: string | null;
  share_id?: string | null;
  shared_role?: string | null;
}

export interface ShareLinkRow {
  uid: string;
  access_level: string;
  max_uses: number;
  uses: number;
}

export interface MemberRow {
  username: string;
  access_level: string;
}

export interface UserKeyRow {
  username: string;
  standing: 'new' | 'known' | 'changed';
  fingerprint: string;
  known_fingerprint: string | null;
}

/** Call a command that is expected to be refused, and say with which
 *  reason. `null` when it went through. */
export async function refusalOf(
  client: WebdriverIO.Browser,
  command: string,
  args?: Record<string, unknown>
): Promise<string | null> {
  return client.execute(
    async (cmd: string, invokeArgs: Record<string, unknown> | undefined) => {
      const tauri = window as unknown as {
        __TAURI_INTERNALS__?: {
          invoke?: (
            command: string,
            args?: Record<string, unknown>
          ) => Promise<unknown>;
        };
      };
      const invoke = tauri.__TAURI_INTERNALS__?.invoke;
      if (!invoke) throw new Error('Tauri invoke is not exposed in WebView');
      try {
        await invoke(cmd, invokeArgs);
        return null;
      } catch (err) {
        const reason = (err as { reason?: unknown } | null)?.reason;
        return typeof reason === 'string' ? reason : `not a refusal: ${err}`;
      }
    },
    command,
    args
  );
}

export interface NoteRow {
  id: string;
  title: string;
  body?: string;
  parent_collection_id: string | null;
  /** True once the note has reached the server. */
  pushed?: boolean;
}

export interface AssetRow {
  id: string;
  bytes: number[];
}

export interface IncomingShareFixture {
  invitation_id: string;
  collection_uid: string;
  name: string | null;
  sender_username: string | null;
  access_level: string;
}

/**
 * What the notification panel says, opened first if it is closed.
 *
 * Read off the page as text. A title can hold an apostrophe or the folder's
 * name in quotes, and neither is safe inside an `aria/` selector.
 */
export async function notificationsText(
  client: WebdriverIO.Browser
): Promise<string> {
  return client.execute(async () => {
    const toggle = document.querySelector<HTMLButtonElement>(
      'button[aria-label="Open notifications"]'
    );
    if (!toggle) throw new Error('the notifications button was not found');
    if (toggle.getAttribute('aria-expanded') !== 'true') {
      toggle.click();
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    return (toggle.parentElement?.textContent ?? '')
      .replace(/\s+/g, ' ')
      .trim();
  });
}

export async function waitForNotification(
  client: WebdriverIO.Browser,
  text: string
): Promise<void> {
  await client.waitUntil(
    async () => (await notificationsText(client)).includes(text),
    { timeout: 30_000, timeoutMsg: `no notification said: ${text}` }
  );
}

export async function waitForNoNotification(
  client: WebdriverIO.Browser,
  text: string
): Promise<void> {
  await client.waitUntil(
    async () => {
      const shown = await notificationsText(client);
      // The panel's heading is there, so it is open and was read.
      return shown.includes('Notifications') && !shown.includes(text);
    },
    { timeout: 30_000, timeoutMsg: `a notification still said: ${text}` }
  );
}

export async function listCollections(
  client: WebdriverIO.Browser
): Promise<CollectionRow[]> {
  return invokeTauri<CollectionRow[]>(client, 'list_collections');
}

export async function findCollectionId(
  client: WebdriverIO.Browser,
  name: string
): Promise<string> {
  const collections = await listCollections(client);
  const collection = collections.find((candidate) => candidate.name === name);
  if (!collection) throw new Error(`collection not found: ${name}`);
  return collection.id;
}

export async function createCollectionFixture(
  client: WebdriverIO.Browser,
  name: string,
  parentCollectionId: string | null
): Promise<CollectionRow> {
  return invokeTauri<CollectionRow>(client, 'create_collection', {
    input: {
      name,
      parent_collection_id: parentCollectionId
    }
  });
}

export async function createNoteFixture(
  client: WebdriverIO.Browser,
  title: string,
  body: string,
  parentCollectionId: string | null
): Promise<NoteRow> {
  return invokeTauri<NoteRow>(client, 'create_note', {
    input: {
      title,
      body,
      parent_collection_id: parentCollectionId,
      note_kind: 'markdown'
    }
  });
}

export async function loadNoteFixture(
  client: WebdriverIO.Browser,
  id: string
): Promise<NoteRow> {
  return invokeTauri<NoteRow>(client, 'load_note', { id });
}

export async function saveNoteBodyFixture(
  client: WebdriverIO.Browser,
  id: string,
  body: string
): Promise<NoteRow> {
  return invokeTauri<NoteRow>(client, 'save_note', {
    input: { id, body }
  });
}

export async function uploadAssetFixture(
  client: WebdriverIO.Browser,
  owningNoteId: string,
  bytes: number[]
): Promise<AssetRow> {
  return invokeTauri<AssetRow>(client, 'upload_drawing_asset', {
    input: {
      owning_note_id: owningNoteId,
      mime_type: 'image/png',
      bytes
    }
  });
}

export async function fetchAssetFixture(
  client: WebdriverIO.Browser,
  noteId: string,
  id: string
): Promise<AssetRow> {
  return invokeTauri<AssetRow>(client, 'fetch_drawing_asset', { noteId, id });
}

export async function moveNoteFixture(
  client: WebdriverIO.Browser,
  noteId: string,
  targetCollectionId: string | null
): Promise<void> {
  await invokeTauri(client, 'move_many', {
    items: [{ kind: 'note', id: noteId }],
    targetCollectionId
  });
}

/** A drawing's saved scene as text, to see what it holds without a canvas. */
export async function drawingSceneText(
  client: WebdriverIO.Browser,
  id: string
): Promise<string> {
  const note = await loadNoteFixture(client, id);
  const state = (note as NoteRow & { yrs_state?: number[] }).yrs_state ?? [];
  return Buffer.from(state).toString('utf8');
}

export async function expectNoteBodyContains(
  client: WebdriverIO.Browser,
  noteId: string,
  text: string
): Promise<void> {
  await client.waitUntil(
    async () => {
      try {
        const note = await loadNoteFixture(client, noteId);
        return note.body?.includes(text) === true;
      } catch {
        return false;
      }
    },
    {
      timeout: 60_000,
      timeoutMsg: `note ${noteId} did not contain expected text: ${text}`
    }
  );
}
