import type { Download, Page } from '@playwright/test';
import { strFromU8, unzipSync, zipSync } from 'fflate';
import { createHash, randomBytes } from 'node:crypto';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';
import { PDFDocument } from 'pdf-lib';
import * as Y from 'yjs';
import { test, expect } from './fixtures';
import {
  clickFileTreeCreateAction,
  fileTreeCreateAction,
  openFileTreeCreateMore
} from '../browser/file-tree-toolbar';
import { openDetailsPanel } from '../browser/details-panel';
import { setTemplateFolder } from '../browser/template-sources';
import type {
  BrowserCommand,
  BrowserCommands,
  BrowserRequest
} from '../../src/lib/browser/commands';

// Observe the real app worker. Test requests use a separate ID range and the
// shipped protocol; storage, SQL, and responses are never mocked.
async function observeStorage(page: Page) {
  await page.addInitScript(() => {
    const NativeWorker = window.Worker;
    window.Worker = class extends NativeWorker {
      postMessage(message: unknown, options?: StructuredSerializeOptions) {
        const raw = message as { method?: string; args?: { scope?: string } };
        if (raw.method === 'open' && raw.args?.scope === 'vault') {
          (window as unknown as { vaultWorker: Worker }).vaultWorker = this;
        }
        super.postMessage(message, options);
      }
    };
  });
}
async function rpc<K extends BrowserCommand>(
  page: Page,
  command: K,
  args: BrowserCommands[K]['args'],
  recoveryToken?: string
): Promise<BrowserCommands[K]['result']> {
  return page.evaluate(
    async (request: BrowserRequest) => {
      const worker = (window as unknown as { vaultWorker: Worker }).vaultWorker;
      if (!worker) throw new Error('The app did not open its vault worker');
      const id = Math.floor(Math.random() * 1_000_000_000) + 10_000;
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => {
          worker.removeEventListener('message', receive);
          reject(new Error('Vault test request timed out'));
        }, 10_000);
        const receive = (event: MessageEvent) => {
          if (event.data.id !== id) return;
          clearTimeout(timer);
          worker.removeEventListener('message', receive);
          if (event.data.ok) resolve(event.data.result);
          else reject(event.data.error);
        };
        worker.addEventListener('message', receive);
        worker.postMessage({ id, method: 'invoke', args: request });
      });
    },
    { command, args, recoveryToken } as BrowserRequest
  ) as Promise<BrowserCommands[K]['result']>;
}
async function loadNoteTitled(page: Page, title: string) {
  const notes = await rpc(page, 'list_notes', {});
  const note = notes.find((candidate) => candidate.title === title);
  if (!note) throw new Error(`No note titled ${title}`);
  return rpc(page, 'load_note', { id: note.id });
}

async function boot(page: Page) {
  await page.goto('/');
  if (test.info().project.name === 'webkit') {
    test.skip(
      !(await page.evaluate(
        () => typeof navigator.storage?.getDirectory === 'function'
      )),
      'This WebKit build has no OPFS API'
    );
  }
  await expect(
    page
      .getByRole('group', { name: 'File tree' })
      .getByRole('button', { name: 'Welcome', exact: true })
  ).toBeVisible({ timeout: 20_000 });
}
async function hardReload(page: Page) {
  // Enabling passthrough request routing disables the browser HTTP cache.
  await page.route('**/*', (route) => route.continue());
  await page.reload();
  await expect(page.getByRole('group', { name: 'File tree' })).toBeVisible();
  await page.waitForFunction(() => 'vaultWorker' in window);
}

test.beforeEach(async ({ page }) => {
  await observeStorage(page);
  await boot(page);
});

test('a note created and edited in the app survives hard reload and closing its tab', async ({
  page,
  context
}) => {
  const title = 'Saved across a hard reload';
  const body = 'Editor text must survive a cache-disabled reload 🔒';
  await clickFileTreeCreateAction(page, 'New note');
  const draft = page.getByRole('textbox', { name: 'New note', exact: true });
  await draft.fill(title);
  await draft.press('Enter');
  const item = page
    .getByRole('group', { name: 'File tree' })
    .getByRole('button', { name: title, exact: true });
  await item.click();
  const editor = page.locator('.ProseMirror').first();
  await expect(editor).toBeVisible();
  await editor.fill(body);
  const notes = await rpc(page, 'list_notes', {});
  const id = notes.find((note) => note.title === title)!.id;
  await expect
    .poll(async () => (await rpc(page, 'load_note', { id })).body)
    .toContain(body);
  await hardReload(page);
  await expect(item).toBeVisible();
  await item.click();
  await expect(page.locator('.ProseMirror').first()).toContainText(body);
  await expect
    .poll(async () => (await rpc(page, 'load_note', { id })).body)
    .toContain(body);
  await page.close();
  const reopened = await context.newPage();
  await observeStorage(reopened);
  await boot(reopened);
  await reopened
    .getByRole('group', { name: 'File tree' })
    .getByRole('button', { name: title, exact: true })
    .click();
  await expect(reopened.locator('.ProseMirror').first()).toContainText(body);
});

// Firefox stops the page's script when its own reload command starts, so an
// unload handler may die halfway. Edits must already be recoverable without one.
const withoutUnloadHandlers = test.extend({
  page: async ({ page }, use) => {
    await page.addInitScript(() => {
      const add = EventTarget.prototype.addEventListener;
      EventTarget.prototype.addEventListener = function (type, ...rest) {
        if (type === 'pagehide' || type === 'visibilitychange') return;
        add.call(this, type, ...rest);
      };
    });
    await use(page);
  }
});

for (const action of ['reload', 'close'] as const) {
  withoutUnloadHandlers(
    `edits survive immediate ${action} without waiting for autosave`,
    async ({ page, context }) => {
      const title = `Immediate ${action} recovery`;
      const body = `Last keystroke before ${action} must survive`;
      await clickFileTreeCreateAction(page, 'New note');
      const draft = page.getByRole('textbox', {
        name: 'New note',
        exact: true
      });
      await draft.fill(title);
      await draft.press('Enter');
      await page
        .getByRole('group', { name: 'File tree' })
        .getByRole('button', { name: title, exact: true })
        .click();
      await expect(page.locator('.ProseMirror').first()).toBeVisible();
      const notes = await rpc(page, 'list_notes', {});
      const id = notes.find((note) => note.title === title)!.id;
      // Configure reload before editing. No save polling or debounce wait here.
      await page.route('**/*', (route) => route.continue());
      // The first edit copies the document, and the keys after it add to that.
      await page.locator('.ProseMirror').first().fill('Last keystroke');
      await page.keyboard.press('End');
      await page.keyboard.type(body.slice('Last keystroke'.length));
      let reopened = page;
      if (action === 'close') {
        await page.close();
        reopened = await context.newPage();
        await observeStorage(reopened);
        await boot(reopened);
      } else {
        await page.reload();
      }
      await reopened
        .getByRole('group', { name: 'File tree' })
        .getByRole('button', { name: title, exact: true })
        .click();
      await expect(reopened.locator('.ProseMirror').first()).toContainText(
        body
      );
      await expect
        .poll(async () => (await rpc(reopened, 'load_note', { id })).body)
        .toContain(body);
      await expect
        .poll(() =>
          reopened.evaluate(() =>
            Object.keys(localStorage).filter((key) =>
              key.startsWith('mindstream:browser-vault:draft:v1:')
            )
          )
        )
        .toEqual([]);
    }
  );
}

// 0.5.0 kept Source-view typing of a Markdown note under its own key until
// the debounce applied it. Markdown notes have no Source view since.
test('a quote that starts with formatting, a link, a list or a table saves', async ({
  page
}) => {
  const title = 'Quotes that open with markup';
  await clickFileTreeCreateAction(page, 'New note');
  const draft = page.getByRole('textbox', { name: 'New note', exact: true });
  await draft.fill(title);
  await draft.press('Enter');
  const item = page
    .getByRole('group', { name: 'File tree' })
    .getByRole('button', { name: title, exact: true });
  await item.click();
  const editor = page.locator('.ProseMirror').first();
  await expect(editor).toBeVisible();
  await editor.evaluate((element, text) => {
    // Firefox ignores `clipboardData` given to the constructor.
    const paste = new ClipboardEvent('paste', {
      clipboardData: new DataTransfer(),
      bubbles: true,
      cancelable: true
    });
    paste.clipboardData?.setData('text/plain', text);
    element.dispatchEvent(paste);
  }, '> **Note:** bold first\n\n> [a link](https://example.com) first\n\n> - list first\n\n> | table | first |\n> | - | - |\n> | 1 | 2 |\n');
  await expect(editor).toContainText('list first');
  await expect(page.getByLabel('Saved', { exact: true })).toBeVisible();
  const notes = await rpc(page, 'list_notes', {});
  const id = notes.find((note) => note.title === title)!.id;
  expect((await rpc(page, 'load_note', { id })).body).toContain(
    '> **Note:** bold first'
  );
  await hardReload(page);
  await item.click();
  for (const text of ['bold first', 'a link', 'list first', 'table'])
    await expect(page.locator('.ProseMirror').first()).toContainText(text);
});

test('a source-view copy left by 0.5.0 becomes a history version', async ({
  page
}) => {
  const title = 'Left in the source view';
  await clickFileTreeCreateAction(page, 'New note');
  const draft = page.getByRole('textbox', { name: 'New note', exact: true });
  await draft.fill(title);
  await draft.press('Enter');
  // The row shows once the note is created.
  const row = page
    .getByRole('group', { name: 'File tree' })
    .getByRole('button', { name: title, exact: true });
  await expect(row).toBeVisible();
  const notes = await rpc(page, 'list_notes', {});
  const id = notes.find((note) => note.title === title)!.id;
  const typed = 'Typed in Source just before the reload';
  const key = `mindstream:browser-vault:source:v1:${id}`;
  await page.evaluate(
    ({ key, id, typed }) =>
      localStorage.setItem(key, JSON.stringify({ id, typed, over: '' })),
    { key, id, typed }
  );
  await page.reload();
  await expect(row).toBeVisible();
  expect(
    await page.evaluate((key) => localStorage.getItem(key), key)
  ).toBeNull();
  const versions = await rpc(page, 'list_note_versions', { noteId: id });
  const bodies = await Promise.all(
    versions.map(
      async (version) =>
        (await rpc(page, 'load_note_version', { versionId: version.id })).body
    )
  );
  expect(bodies).toContain(typed);
});

test('handwritten strokes persist through normal saves and an immediate reload', async ({
  page
}) => {
  const title = 'Persistent handwriting';
  await clickFileTreeCreateAction(page, 'New handwritten note');
  const draft = page.getByRole('textbox', {
    name: 'New handwritten note',
    exact: true
  });
  await draft.fill(title);
  await draft.press('Enter');
  const canvas = page.getByLabel('Handwritten note canvas', { exact: true });
  await expect(canvas).toBeVisible();
  const id = (await loadNoteTitled(page, title)).id;
  const draw = async (offset: number) => {
    const box = (await canvas.boundingBox())!;
    await page.mouse.move(box.x + box.width / 2 - 30, box.y + 100 + offset);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width / 2 + 30, box.y + 150 + offset, {
      steps: 8
    });
    await page.mouse.up();
  };
  const strokeCount = async () => {
    const note = await rpc(page, 'load_note', { id });
    const doc = new Y.Doc();
    try {
      if (note.yrs_state.length)
        Y.applyUpdate(doc, new Uint8Array(note.yrs_state));
      return doc.getArray('strokes').length;
    } finally {
      doc.destroy();
    }
  };
  await draw(0);
  // This waits for drawing_save_ink_state, proving the real save route works.
  await expect.poll(strokeCount).toBe(1);
  await page.route('**/*', (route) => route.continue());
  await draw(60);
  await page.reload();
  await page
    .getByRole('group', { name: 'File tree' })
    .getByRole('button', { name: title, exact: true })
    .click();
  await expect(canvas).toBeVisible();
  await expect.poll(strokeCount).toBe(2);
});

for (const how of ['closes', 'reloads'] as const) {
  // Unlike the end of a stroke, a key press waits before it is written.
  test(`a drawing that ${how} right after a key press keeps that change`, async ({
    page
  }) => {
    const title = 'Moved with the arrow keys';
    await clickFileTreeCreateAction(page, 'New drawing canvas');
    const draft = page.getByRole('textbox', {
      name: 'New drawing canvas',
      exact: true
    });
    await draft.fill(title);
    await draft.press('Enter');
    const canvas = page.locator('canvas.interactive');
    await expect(canvas).toBeVisible();
    const id = (await loadNoteTitled(page, title)).id;
    const left = async () => {
      const { yrs_state } = await rpc(page, 'load_note', { id });
      const doc = new Y.Doc();
      try {
        if (yrs_state.length) Y.applyUpdate(doc, new Uint8Array(yrs_state));
        const shapes = doc.getMap<{ x: number }>('excalidraw:elements');
        return [...shapes.values()].map((shape) => Math.round(shape.x));
      } finally {
        doc.destroy();
      }
    };
    const box = (await canvas.boundingBox())!;
    const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
    await page.mouse.click(x, y);
    await page.keyboard.press('r');
    await page.mouse.move(x - 40, y - 40);
    await page.mouse.down();
    await page.mouse.move(x + 40, y + 40, { steps: 5 });
    await page.mouse.up();
    await expect.poll(async () => (await left()).length).toBe(1);
    const [start] = await left();

    // From within the page, so that no write comes between.
    const close = page.getByLabel(`Close ${title}`, { exact: true });
    const leave = how === 'closes' ? await close.elementHandle() : null;
    const loaded = leave ? null : page.waitForEvent('load');
    await page.evaluate(async (leave) => {
      for (let i = 0; i < 2; i++) {
        document.activeElement!.dispatchEvent(
          new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true })
        );
        await new Promise(requestAnimationFrame);
      }
      if (leave) (leave as HTMLElement).click();
      else location.reload();
    }, leave);
    await loaded;
    if (leave) await expect(canvas).toHaveCount(0);
    await page
      .getByRole('group', { name: 'File tree' })
      .getByRole('button', { name: title, exact: true })
      .click();
    await expect(canvas).toBeVisible();
    await expect.poll(left).toEqual([start + 2]);
  });
}

for (const { kind, action, open, clear, contents } of [
  {
    kind: 'drawing',
    action: 'New drawing canvas',
    open: async (page: Page) => {
      const canvas = page.locator('canvas.interactive');
      await expect(canvas).toBeVisible();
      return canvas;
    },
    clear: async (page: Page) => {
      await page.getByTestId('main-menu-trigger').click();
      await page.getByTestId('clear-canvas-button').click();
      await page.getByRole('button', { name: 'Confirm', exact: true }).click();
    },
    contents: (doc: Y.Doc) =>
      [
        ...doc.getMap<{ isDeleted: boolean }>('excalidraw:elements').values()
      ].filter((element) => !element.isDeleted).length
  },
  {
    kind: 'handwritten note',
    action: 'New handwritten note',
    open: async (page: Page) => {
      const canvas = page.getByLabel('Handwritten note canvas', {
        exact: true
      });
      await expect(canvas).toBeVisible();
      return canvas;
    },
    clear: async (page: Page) => {
      await page
        .getByRole('button', { name: 'Ink settings', exact: true })
        .click();
      await page
        .getByRole('menuitem', { name: 'Clear handwritten note' })
        .click();
      await page
        .getByRole('alertdialog')
        .getByRole('button', { name: 'Clear handwritten note', exact: true })
        .click();
    },
    contents: (doc: Y.Doc) =>
      doc
        .getArray<Y.Map<unknown>>('strokes')
        .toArray()
        .filter((stroke) => stroke.get('tombstoned') !== true).length
  }
]) {
  test(`a cleared ${kind} comes back whole from the history after a reload`, async ({
    page
  }) => {
    const title = 'Cleared by mistake';
    await clickFileTreeCreateAction(page, action);
    const draft = page.getByRole('textbox', { name: action, exact: true });
    await draft.fill(title);
    await draft.press('Enter');
    const canvas = await open(page);
    const id = (await loadNoteTitled(page, title)).id;
    const draw = async (offset: number) => {
      const box = (await canvas.boundingBox())!;
      const x = box.x + box.width / 2;
      if (kind === 'drawing') {
        await page.mouse.click(x, box.y + 150);
        await page.keyboard.press('r');
      }
      await page.mouse.move(x - 30, box.y + 200 + offset);
      await page.mouse.down();
      await page.mouse.move(x + 30, box.y + 240 + offset, { steps: 8 });
      await page.mouse.up();
    };
    const stored = async () => {
      const { yrs_state } = await rpc(page, 'load_note', { id });
      const doc = new Y.Doc();
      try {
        if (yrs_state.length) Y.applyUpdate(doc, new Uint8Array(yrs_state));
        return contents(doc);
      } finally {
        doc.destroy();
      }
    };
    const versions = async () =>
      (await rpc(page, 'list_note_versions', { noteId: id })).length;

    await draw(0);
    await expect.poll(stored).toBe(1);
    expect(await versions()).toBe(0);
    // The second one is cleared before the editor has saved it.
    await draw(60);
    await clear(page);
    await expect.poll(stored).toBe(0);

    await hardReload(page);
    await page
      .getByRole('group', { name: 'File tree' })
      .getByRole('button', { name: title, exact: true })
      .click();
    await open(page);
    await openDetailsPanel(page);
    await page.getByRole('button', { name: /^Note created/ }).click();
    await page.getByRole('button', { name: 'Restore this version' }).click();
    await page
      .getByRole('alertdialog')
      .getByRole('button', { name: 'Restore', exact: true })
      .click();
    await expect.poll(stored).toBe(2);
  });
}

test('new typing restores when reload interrupts the acknowledgement of an earlier committed save', async ({
  page
}) => {
  const note = (await rpc(page, 'list_notes', {})).find(
    (note) => note.title === 'Welcome'
  )!;
  await page
    .getByRole('group', { name: 'File tree' })
    .getByRole('button', { name: 'Welcome', exact: true })
    .click();
  const editor = page.locator('.ProseMirror').first();
  await expect(editor).toBeVisible();
  await page.evaluate(() => {
    const state = window as unknown as {
      vaultWorker: Worker;
      heldSaveCommitted?: boolean;
    };
    const worker = state.vaultWorker;
    const originalSend = worker.postMessage.bind(worker);
    const originalReceive = worker.onmessage;
    let heldId: number | undefined;
    worker.postMessage = (message: {
      id: number;
      method: string;
      args?: { command?: string };
    }) => {
      if (
        !heldId &&
        message.method === 'invoke' &&
        message.args?.command === 'save_note'
      )
        heldId = message.id;
      originalSend(message);
    };
    // The real worker commits normally. Only its client acknowledgement is held.
    worker.onmessage = (event) => {
      if (event.data.id === heldId) {
        state.heldSaveCommitted = true;
        return;
      }
      originalReceive?.call(worker, event);
    };
  });
  await editor.fill('First committed save');
  await page.waitForFunction(
    () =>
      (window as unknown as { heldSaveCommitted?: boolean }).heldSaveCommitted
  );
  expect((await rpc(page, 'load_note', { id: note.id })).body).toContain(
    'First committed save'
  );
  await editor.fill('Second edit before the first acknowledgement');
  await page.reload();
  await page
    .getByRole('group', { name: 'File tree' })
    .getByRole('button', { name: 'Welcome', exact: true })
    .click();
  await expect(editor).toContainText(
    'Second edit before the first acknowledgement'
  );
  expect((await rpc(page, 'load_note', { id: note.id })).body).toContain(
    'Second edit before the first acknowledgement'
  );
  await expect(
    page.getByRole('button', { name: 'Download recovery copy', exact: true })
  ).toHaveCount(0);
});

test('a corrupt recovery entry keeps the vault usable and offers a retained copy', async ({
  page
}) => {
  await page.evaluate(() =>
    localStorage.setItem(
      'mindstream:browser-vault:draft:v1:corrupt-note',
      '{broken json'
    )
  );
  await hardReload(page);
  await expect(
    page
      .getByRole('group', { name: 'File tree' })
      .getByRole('button', { name: 'Welcome', exact: true })
  ).toBeVisible();
  const copy = page.getByRole('button', {
    name: 'Download recovery copy',
    exact: true
  });
  await expect(copy).toBeVisible();
  const downloadEvent = page.waitForEvent('download');
  await copy.click();
  const download = await downloadEvent;
  const contents = await readFile((await download.path())!, 'utf8');
  expect(contents).toContain('{broken json');
  await hardReload(page);
  await expect(copy).toBeVisible();
});

test('stale recovery never overwrites a newer independently saved edit', async ({
  page
}) => {
  const note = (await rpc(page, 'list_notes', {})).find(
    (note) => note.title === 'Welcome'
  )!;
  await page
    .getByRole('group', { name: 'File tree' })
    .getByRole('button', { name: 'Welcome', exact: true })
    .click();
  await page.locator('.ProseMirror').first().fill('Older pending text');
  const key = `mindstream:browser-vault:draft:v1:${note.id}`;
  // The draft, and the log of updates it names.
  const pending = await page.evaluate(() =>
    Object.entries(localStorage).filter(([key]) =>
      /^mindstream:browser-vault:(draft|log):v1:/.test(key)
    )
  );
  expect(pending.map(([name]) => name)).toContain(key);
  await expect
    .poll(async () => (await rpc(page, 'load_note', { id: note.id })).body)
    .toContain('Older pending text');
  // Reinstall the old draft after a later independent write, as if its
  // acknowledgement had been interrupted before another writer saved.
  await hardReload(page);
  // A Markdown note is saved with its editor state, by any writer.
  const newer = new Y.Doc();
  const paragraph = new Y.XmlElement('paragraph');
  const text = new Y.XmlText();
  text.insert(0, 'Newer saved text');
  paragraph.insert(0, [text]);
  newer.getXmlFragment('prosemirror').insert(0, [paragraph]);
  await rpc(page, 'save_note', {
    input: {
      id: note.id,
      body: 'Newer saved text',
      yrs_state: Array.from(Y.encodeStateAsUpdate(newer))
    }
  });
  await page.evaluate((pending) => {
    for (const [key, value] of pending) localStorage.setItem(key, value);
  }, pending);
  await hardReload(page);
  await expect(
    page.getByRole('button', { name: 'Download recovery copy', exact: true })
  ).toBeVisible();
  expect((await rpc(page, 'load_note', { id: note.id })).body).toBe(
    'Newer saved text'
  );
  const copies = await page.evaluate(() =>
    Object.keys(localStorage)
      .filter((key) => key.startsWith('mindstream:browser-vault:recovery:v1:'))
      .map((key) => localStorage.getItem(key))
  );
  expect(copies).toHaveLength(1);
  expect(JSON.parse(copies[0]!).body).toContain('Older pending text');
});

test('folders, metadata, attachment bytes, history, and editor CRDT state persist together', async ({
  page
}) => {
  const folder = await rpc(page, 'create_collection', {
    input: { name: 'Persistent folder' }
  });
  const note = await rpc(page, 'create_note', {
    input: { title: 'Persistent document', parent_collection_id: folder.id }
  });
  const asset = await rpc(page, 'upload_drawing_asset', {
    input: {
      owning_note_id: note.id,
      mime_type: 'image/png',
      bytes: [137, 80, 78, 71, 0, 255]
    }
  });
  const doc = new Y.Doc();
  const paragraph = new Y.XmlElement('paragraph');
  const text = new Y.XmlText();
  text.insert(0, 'Persistent document text');
  paragraph.insert(0, [text]);
  doc.getXmlFragment('prosemirror').insert(0, [paragraph]);
  const state = Array.from(Y.encodeStateAsUpdate(doc));
  doc.destroy();
  const body = `Persistent document text\n\n![image](asset:mindstream/${asset.id})`;
  await rpc(page, 'save_note', {
    input: {
      id: note.id,
      body,
      yrs_state: state,
      tags: ['durable'],
      parent_collection_id: undefined
    }
  });
  await rpc(page, 'set_note_favourite', { id: note.id, favourite: true });
  await rpc(page, 'capture_current_note_version', {
    noteId: note.id,
    action: 'created',
    refVersionId: null
  });
  await hardReload(page);
  const loaded = await rpc(page, 'load_note', { id: note.id });
  expect(loaded).toMatchObject({
    body,
    parent_collection_id: folder.id,
    tags: ['durable'],
    favourite: true,
    yrs_state: state
  });
  expect(
    (await rpc(page, 'fetch_drawing_asset', { noteId: note.id, id: asset.id }))
      .bytes
  ).toEqual([137, 80, 78, 71, 0, 255]);
  expect(
    await rpc(page, 'list_note_versions', { noteId: note.id })
  ).toHaveLength(1);
  expect(
    (await rpc(page, 'search_notes', { query: 'Persistent document' })).some(
      (hit) => hit.note.id === note.id
    )
  ).toBe(true);
  await expect(
    page
      .getByRole('group', { name: 'File tree' })
      .getByRole('button', { name: folder.name, exact: true })
  ).toBeVisible();
  await rpc(page, 'trash_many', { items: [{ kind: 'folder', id: folder.id }] });
  await hardReload(page);
  expect(
    (await rpc(page, 'list_notes', {})).some((item) => item.id === note.id)
  ).toBe(false);
  expect(await rpc(page, 'trash_counts', {})).toMatchObject({
    notes: 1,
    folders: 1
  });
  await rpc(page, 'restore_many', {
    items: [{ kind: 'folder', id: folder.id }]
  });
  await hardReload(page);
  expect((await rpc(page, 'load_note', { id: note.id })).body).toBe(body);
});

/** A folder, a note with an attachment, and a trashed note to leave out. */
async function seedExportVault(page: Page) {
  const folder = await rpc(page, 'create_collection', {
    input: { name: 'Grüße' }
  });
  const note = await rpc(page, 'create_note', {
    input: { title: 'Reise nach Köln', parent_collection_id: folder.id }
  });
  const picture = [137, 80, 78, 71, 0, 255];
  const asset = await rpc(page, 'upload_drawing_asset', {
    input: {
      owning_note_id: note.id,
      mime_type: 'image/png',
      bytes: picture
    }
  });
  await rpc(page, 'save_note', {
    input: {
      id: note.id,
      body: `Am Dom.\n\n![photo](asset:mindstream/${asset.id})`
    }
  });
  const trashed = await rpc(page, 'create_note', {
    input: { title: 'Thrown away' }
  });
  await rpc(page, 'trash_note', { id: trashed.id });
  return { assetId: asset.id, picture };
}

function expectExportedVault(
  files: Record<string, Uint8Array>,
  { assetId, picture }: { assetId: string; picture: number[] }
) {
  const markdown = strFromU8(files['Grüße/Reise nach Köln.md']);
  expect(markdown).toContain('Am Dom.');
  expect(markdown).toContain(`_assets/${assetId}.png`);
  expect(Array.from(files[`Grüße/_assets/${assetId}.png`])).toEqual(picture);
  expect(Object.keys(files).join()).not.toContain('Thrown away');
}

test('search hits stream from the worker into the dialog in rank order', async ({
  page
}) => {
  // More notes than the worker's first batch, so the list grows after it.
  for (let i = 1; i <= 25; i++)
    await rpc(page, 'create_note', {
      input: { title: `Streamed result ${String(i).padStart(2, '0')}` }
    });
  await rpc(page, 'create_note', { input: { title: 'Streamed' } });
  await page.getByRole('button', { name: 'Search notes' }).first().click();
  await page.getByPlaceholder('Search notes').fill('streamed');
  const rows = page.getByRole('dialog').locator('li button');
  await expect(rows).toHaveCount(26);
  await expect(rows.first()).toContainText('Streamed');
  await expect(rows.first()).not.toContainText('result');
});

test('a newer search ends the one still running', async ({ page }) => {
  test.setTimeout(60_000);
  // The snippets cost the search a pass over each body, which keeps it going
  // long after its first hits.
  const body = 'needle and a long line of hay around it\n'.repeat(5000);
  for (let i = 0; i < 30; i++)
    await rpc(page, 'create_note', { input: { title: `Haystack ${i}`, body } });
  const { first, second } = await page.evaluate(() => {
    const worker = (window as unknown as { vaultWorker: Worker }).vaultWorker;
    const hits = { first: 0, second: 0 };
    return new Promise<typeof hits>((resolve) => {
      const search = (id: number, query: string) =>
        worker.postMessage({
          id,
          method: 'search',
          args: {
            query,
            filters: {
              kinds: [],
              tags: [],
              editedAfter: null,
              favouritesOnly: false
            }
          }
        });
      worker.addEventListener('message', ({ data }) => {
        if (data.id === 90_001 && data.partial) {
          if (hits.first === 0) search(90_002, 'haystack');
          hits.first += data.partial.length;
        }
        if (data.id !== 90_002) return;
        if (data.partial) hits.second += data.partial.length;
        else resolve(hits);
      });
      search(90_001, 'needle');
    });
  });
  expect(first).toBe(20);
  expect(second).toBe(30);
});

test('the vault downloads as a zip holding its notes and attachment bytes', async ({
  page
}) => {
  const seeded = await seedExportVault(page);
  // Browsers without a save picker get the whole archive as a download.
  await page.addInitScript(() => {
    Object.defineProperty(window, 'showSaveFilePicker', { value: undefined });
  });
  await hardReload(page);

  await openDataSettings(page);
  const settings = page.getByRole('dialog');
  const [download] = await Promise.all([
    page.waitForEvent('download'),
    settings.getByRole('button', { name: 'Export vault' }).click()
  ]);
  expect(download.suggestedFilename()).toMatch(
    /^mindstream-notes-\d{4}-\d{2}-\d{2}\.zip$/
  );
  expectExportedVault(
    unzipSync(new Uint8Array(await readFile(await download.path()))),
    seeded
  );
  await expect(page.getByText('Saved to')).toHaveCount(0);
});

test('the vault streams into a file picked with the save picker', async ({
  page
}) => {
  const seeded = await seedExportVault(page);
  // Stands in for the File System Access picker, which a test cannot click.
  await page.addInitScript(() => {
    const saved: {
      options?: unknown;
      chunks: number[][];
      closed: boolean;
    } = { chunks: [], closed: false };
    Object.assign(window, {
      __savedExport: saved,
      showSaveFilePicker: async (options: unknown) => {
        saved.options = options;
        return {
          createWritable: async () => ({
            write: async (chunk: Uint8Array) => {
              saved.chunks.push(Array.from(chunk));
            },
            close: async () => {
              saved.closed = true;
            },
            abort: async () => {}
          })
        };
      }
    });
  });
  await hardReload(page);

  await openDataSettings(page);
  const settings = page.getByRole('dialog');
  let downloaded = false;
  page.on('download', () => {
    downloaded = true;
  });
  await settings.getByRole('button', { name: 'Export vault' }).click();
  await expect(page.getByText('Notes exported')).toBeVisible();

  const saved = await page.evaluate(
    () =>
      (
        window as unknown as {
          __savedExport: {
            options: { suggestedName: string };
            chunks: number[][];
            closed: boolean;
          };
        }
      ).__savedExport
  );
  expect(saved.closed).toBe(true);
  expect(saved.options.suggestedName).toMatch(
    /^mindstream-notes-\d{4}-\d{2}-\d{2}\.zip$/
  );
  expectExportedVault(unzipSync(new Uint8Array(saved.chunks.flat())), seeded);
  expect(downloaded).toBe(false);
});

test('a backup downloads in the native format and leaves browser state out', async ({
  page
}) => {
  const note = await rpc(page, 'create_note', {
    input: { title: 'Backed up note' }
  });
  await rpc(
    page,
    'save_note',
    { input: { id: note.id, body: 'Kept safe' } },
    'a-save-receipt'
  );
  await rpc(page, 'upload_drawing_asset', {
    input: {
      owning_note_id: note.id,
      mime_type: 'image/png',
      bytes: [137, 80, 78, 71, 0, 255]
    }
  });

  await page.getByRole('button', { name: 'Open settings' }).click();
  const settings = page.getByRole('dialog');
  await settings.getByRole('button', { name: /^Data/ }).first().click();
  const [download] = await Promise.all([
    page.waitForEvent('download'),
    settings.getByRole('button', { name: 'Back up now' }).click()
  ]);
  expect(download.suggestedFilename()).toMatch(
    /^mindstream-backup-[\dT-]+\.zip$/
  );
  // Regenerates src-tauri/src/backup/fixtures/browser-backup.zip when set.
  const fixture = process.env.BROWSER_BACKUP_FIXTURE;
  if (fixture) await download.saveAs(fixture);

  const files = unzipSync(
    new Uint8Array(await readFile(await download.path()))
  );
  expect(Object.keys(files)).toEqual(['manifest.json', 'data.db']);
  const manifest = JSON.parse(strFromU8(files['manifest.json']));
  expect(manifest).toMatchObject({
    format_version: 1,
    account_present_at_export: false,
    contents: { db_filename: 'data.db', counts: { assets_bytes: 6 } }
  });
  expect(manifest.portable).toBeUndefined();
  expect(manifest.data_db_sha256).toBe(
    createHash('sha256').update(files['data.db']).digest('hex')
  );

  const directory = await mkdtemp(join(tmpdir(), 'browser-backup-'));
  try {
    const database = join(directory, 'data.db');
    await writeFile(database, files['data.db']);
    const snapshot = new DatabaseSync(database, { readOnly: true });
    const row = snapshot
      .prepare('SELECT body FROM notes WHERE id = ?')
      .get(note.id) as { body: string };
    const tables = snapshot
      .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
      .all() as { name: string }[];
    const version = snapshot.prepare('PRAGMA user_version').get() as {
      user_version: number;
    };
    snapshot.close();
    expect(row.body).toBe('Kept safe');
    expect(tables.map(({ name }) => name)).not.toContain(
      'browser_write_receipts'
    );
    expect(version.user_version).toBe(manifest.schema_version);
  } finally {
    await rm(directory, { recursive: true, force: true });
  }

  // The vault stays usable, and the snapshot's pool file is free to reuse.
  expect((await rpc(page, 'load_note', { id: note.id })).body).toBe(
    'Kept safe'
  );
  await page
    .getByRole('alertdialog')
    .getByRole('button', { name: 'Close', exact: true })
    .click();
  const [second] = await Promise.all([
    page.waitForEvent('download'),
    settings.getByRole('button', { name: 'Back up now' }).click()
  ]);
  expect(second.suggestedFilename()).toMatch(/^mindstream-backup-/);
});

async function readBackup<T>(
  download: Download,
  read: (database: DatabaseSync, bytes: Buffer) => T
): Promise<T> {
  const files = unzipSync(
    new Uint8Array(await readFile(await download.path()))
  );
  const directory = await mkdtemp(join(tmpdir(), 'browser-backup-'));
  const file = join(directory, 'data.db');
  try {
    await writeFile(file, files['data.db']);
    const database = new DatabaseSync(file, { readOnly: true });
    try {
      return read(database, Buffer.from(files['data.db']));
    } finally {
      database.close();
    }
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
}

/**
 * Holds each request to the backup worker, and the one that replaces the vault,
 * until the test calls what this puts on the window.
 */
async function holdBackupWorker(page: Page) {
  await page.addInitScript(() => {
    const Observed = window.Worker;
    window.Worker = class extends Observed {
      private backup: boolean;
      constructor(url: string | URL, options?: WorkerOptions) {
        super(url, options);
        this.backup = String(url).includes('backup.worker');
      }
      postMessage(message: unknown, options?: StructuredSerializeOptions) {
        const request = message as {
          method?: string;
          args: Record<string, unknown>;
        };
        if (request.method === 'importRestore') {
          Object.assign(window, {
            releaseReplace: () => super.postMessage(message, options),
            failReplace: () =>
              super.postMessage(
                { ...request, args: { ...request.args, token: 'gone' } },
                options
              )
          });
          return;
        }
        if (!this.backup) {
          super.postMessage(message, options);
          return;
        }
        Object.assign(window, {
          heldBackup: message,
          releaseBackup: () => super.postMessage(message, options),
          killBackup: () =>
            this.dispatchEvent(new ErrorEvent('error', { message: 'killed' }))
        });
      }
    };
  });
  await hardReload(page);
}

test('the vault takes saves while a backup is made, which stays at its moment', async ({
  page
}) => {
  await holdBackupWorker(page);
  const note = await rpc(page, 'create_note', { input: { title: 'Moment' } });
  await rpc(page, 'save_note', { input: { id: note.id, body: 'before' } });
  const settings = await openDataSettings(page);
  const button = settings.getByRole('button', { name: 'Back up now' });
  await button.click();
  await page.waitForFunction(() => 'releaseBackup' in window);

  await rpc(page, 'save_note', { input: { id: note.id, body: 'after' } });
  expect((await rpc(page, 'load_note', { id: note.id })).body).toBe('after');
  // Still running, also for someone who closes the settings meanwhile.
  await page.keyboard.press('Escape');
  await expect(settings).toBeHidden();
  await openDataSettings(page);
  await expect(button).toBeDisabled();

  const [download] = await Promise.all([
    page.waitForEvent('download'),
    page.evaluate(() =>
      (window as unknown as { releaseBackup(): void }).releaseBackup()
    )
  ]);
  const body = await readBackup(download, (database) =>
    database.prepare('SELECT body FROM notes WHERE id = ?').get(note.id)
  );
  expect(body).toEqual({ body: 'before' });
  const dialog = page.getByRole('alertdialog');
  await expect(dialog).toContainText('Backup saved');
  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(button).toBeEnabled();
});

test('a backup worker that dies leaves the vault working', async ({ page }) => {
  await holdBackupWorker(page);
  const note = await rpc(page, 'create_note', { input: { title: 'Unharmed' } });
  const settings = await openDataSettings(page);
  await settings.getByRole('button', { name: 'Back up now' }).click();
  await page.waitForFunction(() => 'killBackup' in window);
  await page.evaluate(() =>
    (window as unknown as { killBackup(): void }).killBackup()
  );
  const dialog = page.getByRole('alertdialog');
  await expect(dialog).toContainText('killed');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await rpc(page, 'save_note', { input: { id: note.id, body: 'saved' } });
  await hardReload(page);
  expect((await rpc(page, 'load_note', { id: note.id })).body).toBe('saved');
});

test('a backup holds nothing of what was deleted for good', async ({
  page
}) => {
  // Two backups of a vault with a 4 MB note.
  test.setTimeout(60_000);
  await holdBackupWorker(page);
  const word = 'zugvogelschwarm';
  const filler = await rpc(page, 'create_note', {
    input: { title: 'Filler', body: 'kept text '.repeat(400_000) }
  });
  const gone = await rpc(page, 'create_note', {
    input: { title: 'Gone', body: `${word} `.repeat(40_000) }
  });
  const purge = async (id: string) => {
    await rpc(page, 'trash_note', { id });
    await rpc(page, 'empty_trash', {});
  };
  const settings = await openDataSettings(page);
  const backUp = async () => {
    await settings.getByRole('button', { name: 'Back up now' }).click();
    await page.waitForFunction(() => 'heldBackup' in window);
    const copyHoldsWord = await page.evaluate((word) => {
      const held = window as unknown as { heldBackup?: Uint8Array };
      const text = new TextDecoder('latin1').decode(held.heldBackup);
      delete held.heldBackup;
      return text.includes(word);
    }, word);
    const [download] = await Promise.all([
      page.waitForEvent('download'),
      page.evaluate(() =>
        (window as unknown as { releaseBackup(): void }).releaseBackup()
      )
    ]);
    await page
      .getByRole('alertdialog')
      .getByRole('button', { name: 'Close', exact: true })
      .click();
    const backup = await readBackup(download, (database, bytes) => ({
      ...database.prepare('PRAGMA freelist_count').get(),
      holdsWord: bytes.includes(word)
    }));
    return { copyHoldsWord, ...backup };
  };

  // Little free space: the vault's file is copied with what it still holds.
  await purge(gone.id);
  expect(await backUp()).toEqual({
    copyHoldsWord: true,
    freelist_count: 0,
    holdsWord: false
  });
  // Mostly free space: the storage worker leaves it out of the copy.
  await purge(filler.id);
  expect(await backUp()).toEqual({
    copyHoldsWord: false,
    freelist_count: 0,
    holdsWord: false
  });
});

// A backup the native app wrote, with its plugin package, plugin data and
// settings. A browser restores the database and leaves those behind.
const NATIVE_BACKUP = fileURLToPath(
  new URL('fixtures/native-backup.zip', import.meta.url)
);

async function openDataSettings(page: Page) {
  await page.getByRole('button', { name: 'Open settings' }).click();
  const settings = page.getByRole('dialog');
  await settings.getByRole('button', { name: /^Data/ }).first().click();
  return settings;
}

async function chooseBackup(
  page: Page,
  file: string | { name: string; mimeType: string; buffer: Buffer }
) {
  const [chooser] = await Promise.all([
    page.waitForEvent('filechooser'),
    page
      .getByRole('dialog')
      .getByRole('button', { name: 'Restore from backup' })
      .click()
  ]);
  await chooser.setFiles(file);
}

async function noteTitles(page: Page) {
  const notes = await rpc(page, 'list_notes', {});
  return notes.map((note) => note.title);
}

async function replaceVault(page: Page) {
  const dialog = page.getByRole('alertdialog');
  await dialog.getByRole('button', { name: 'Restore this vault' }).click();
  await expect(dialog).toContainText('downloads first');
  const [safety] = await Promise.all([
    page.waitForEvent('download'),
    dialog.getByRole('button', { name: 'Replace vault' }).click()
  ]);
  expect(await safety.failure()).toBeNull();
  await expect(dialog).toContainText('Check your safety backup');
  await Promise.all([
    page.waitForEvent('load'),
    dialog.getByRole('button', { name: 'Backup saved, replace vault' }).click()
  ]);
  await page.waitForFunction(() => 'vaultWorker' in window);
  return safety;
}

test('cancelling the safety-backup confirmation keeps the current vault', async ({
  page
}) => {
  await rpc(page, 'create_note', { input: { title: 'Keep this vault' } });
  await openDataSettings(page);
  await chooseBackup(page, NATIVE_BACKUP);
  const dialog = page.getByRole('alertdialog');
  await dialog.getByRole('button', { name: 'Restore this vault' }).click();
  await Promise.all([
    page.waitForEvent('download'),
    dialog.getByRole('button', { name: 'Replace vault' }).click()
  ]);
  await expect(dialog).toContainText('Check your safety backup');
  expect(await noteTitles(page)).toContain('Keep this vault');
  await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
  expect(await noteTitles(page)).toContain('Keep this vault');
  expect(await noteTitles(page)).not.toContain('Portable note');
  await hardReload(page);
  expect(await noteTitles(page)).toContain('Keep this vault');
});

test('a native backup replaces the vault after saving a copy of it', async ({
  page
}) => {
  await rpc(page, 'create_note', { input: { title: 'Before the restore' } });
  await openDataSettings(page);
  await chooseBackup(page, NATIVE_BACKUP);
  const safety = await replaceVault(page);

  const tree = page.getByRole('group', { name: 'File tree' });
  await expect(
    tree.getByRole('button', { name: 'Portable note', exact: true })
  ).toBeVisible({ timeout: 20_000 });
  expect(await noteTitles(page)).not.toContain('Before the restore');

  // The replaced notes are in the file the user was handed.
  const files = unzipSync(new Uint8Array(await readFile(await safety.path())));
  const directory = await mkdtemp(join(tmpdir(), 'safety-backup-'));
  try {
    const database = join(directory, 'data.db');
    await writeFile(database, files['data.db']);
    const snapshot = new DatabaseSync(database, { readOnly: true });
    const titles = snapshot.prepare('SELECT title FROM notes').all() as {
      title: string;
    }[];
    snapshot.close();
    expect(titles.map(({ title }) => title)).toContain('Before the restore');
  } finally {
    await rm(directory, { recursive: true, force: true });
  }

  await hardReload(page);
  expect(await noteTitles(page)).toContain('Portable note');
});

// Runs inside the vault worker, before its own module. Once a restore starts,
// the second write to the vault file stops the worker in a busy loop and tells
// the page, which terminates it there: some pages of the backup are in the
// file, the rest are the old vault's, and the journal holds the old pages.
function holdRestoreMidCopy() {
  let restoring = false;
  let writes = 0;
  self.addEventListener('message', (event: MessageEvent) => {
    if (event.data?.method === 'importRestore') restoring = true;
  });
  const handle = FileSystemSyncAccessHandle.prototype;
  const { read, write } = handle;
  // A SAH pool file starts with its SQLite file name, NUL-padded.
  const name = (file: FileSystemSyncAccessHandle) => {
    const header = new Uint8Array(512);
    read.call(file, header, { at: 0 });
    const end = header.indexOf(0);
    return new TextDecoder().decode(header.subarray(0, end < 0 ? 512 : end));
  };
  handle.write = function (
    this: FileSystemSyncAccessHandle,
    buffer: AllowSharedBufferSource,
    options?: FileSystemReadWriteOptions
  ) {
    if (
      restoring &&
      (options?.at ?? 0) >= 4096 &&
      name(this).replace(/^\//, '') === 'notes.sqlite3' &&
      ++writes === 2
    ) {
      self.postMessage({ restoreHeldAfterWrites: writes - 1 });
      for (;;);
    }
    return write.call(this, buffer, options);
  };
}

test('a tab that dies while a restore copies the backup reopens on the old vault', async ({
  page
}) => {
  await page.addInitScript(
    ({ hold }) => {
      const Observed = window.Worker;
      window.Worker = class extends Observed {
        constructor(url: string | URL, options?: WorkerOptions) {
          const href = new URL(url, location.href).href;
          if (!href.includes('sqlite.worker')) {
            super(url, options);
            return;
          }
          const module = (source: string) =>
            URL.createObjectURL(
              new Blob([source], { type: 'text/javascript' })
            );
          const holder = module(`(${hold})();`);
          super(
            module(
              `import ${JSON.stringify(holder)};\nimport ${JSON.stringify(href)};`
            ),
            options
          );
          this.addEventListener('message', (event: MessageEvent) => {
            if (event.data?.restoreHeldAfterWrites === undefined) return;
            this.terminate();
            console.log(`restore held: ${event.data.restoreHeldAfterWrites}`);
          });
        }
      };
    },
    { hold: holdRestoreMidCopy.toString() }
  );
  await hardReload(page);
  await rpc(page, 'create_note', { input: { title: 'Before the restore' } });

  await openDataSettings(page);
  await chooseBackup(page, NATIVE_BACKUP);
  const dialog = page.getByRole('alertdialog');
  await dialog.getByRole('button', { name: 'Restore this vault' }).click();
  await Promise.all([
    page.waitForEvent('download'),
    dialog.getByRole('button', { name: 'Replace vault' }).click()
  ]);
  await expect(dialog).toContainText('Check your safety backup');
  const [held] = await Promise.all([
    page.waitForEvent('console', (message) =>
      message.text().startsWith('restore held')
    ),
    dialog.getByRole('button', { name: 'Backup saved, replace vault' }).click()
  ]);
  expect(held.text()).toBe('restore held: 1');
  // A tab that dies frees the vault's lock with its process; a terminated
  // worker frees it a moment later, after the picker would have given up.
  await page.evaluate(() =>
    navigator.locks.request('mindstream:sqlite-vault:pool', () => {})
  );

  // The wrapper stays on, but a worker that runs no restore never holds.
  await hardReload(page);
  expect(await noteTitles(page)).toContain('Before the restore');
  expect(await noteTitles(page)).not.toContain('Portable note');
});

test('nothing can be edited while a restore makes its safety backup or replaces the vault', async ({
  page
}) => {
  await page.addInitScript(() => {
    // No autosave: only the restore can save what is typed last.
    const native = window.setTimeout;
    window.setTimeout = ((run: TimerHandler, ms?: number, ...args: unknown[]) =>
      native(run, ms === 800 ? 3_600_000 : ms, ...args)) as typeof setTimeout;
  });
  await holdBackupWorker(page);
  const editor = page.locator('.ProseMirror').first();
  await page
    .getByRole('group', { name: 'File tree' })
    .getByRole('button', { name: 'Welcome', exact: true })
    .click();
  await editor.fill('Typed before Replace');
  await openDataSettings(page);
  await chooseBackup(page, NATIVE_BACKUP);
  const dialog = page.getByRole('alertdialog');
  await dialog.getByRole('button', { name: 'Restore this vault' }).click();
  expect((await loadNoteTitled(page, 'Welcome')).body).not.toContain(
    'Typed before Replace'
  );
  await dialog.getByRole('button', { name: 'Replace vault' }).click();
  await expect(dialog).toContainText('Making a safety backup');
  await page.waitForFunction(() => 'releaseBackup' in window);

  const before = await noteTitles(page);
  const tryToEdit = async () => {
    for (const key of ['Escape', 'Tab', 'ControlOrMeta+Alt+n', 'x', 'Enter'])
      await page.keyboard.press(key);
    await page.mouse.click(5, 5);
  };
  await tryToEdit();
  await expect(dialog).toContainText('Making a safety backup');
  await expect(editor).toHaveText('Typed before Replace');

  const [safety] = await Promise.all([
    page.waitForEvent('download'),
    page.evaluate(() =>
      (window as unknown as { releaseBackup(): void }).releaseBackup()
    )
  ]);
  const saved = await readBackup(safety, (database) =>
    database.prepare("SELECT body FROM notes WHERE title = 'Welcome'").get()
  );
  expect(saved?.body).toContain('Typed before Replace');
  await expect(dialog).toContainText('Check your safety backup');
  expect(await noteTitles(page)).toEqual(before);
  await dialog
    .getByRole('button', { name: 'Backup saved, replace vault' })
    .click();
  await page.waitForFunction(() => 'releaseReplace' in window);
  await expect(dialog).toContainText('Replacing your vault');
  await tryToEdit();
  await expect(dialog).toContainText('Replacing your vault');
  await expect(editor).toHaveText('Typed before Replace');
  expect(await noteTitles(page)).toEqual(before);
  await Promise.all([
    page.waitForEvent('load'),
    page.evaluate(() =>
      (window as unknown as { releaseReplace(): void }).releaseReplace()
    )
  ]);
  await expect(
    page
      .getByRole('group', { name: 'File tree' })
      .getByRole('button', { name: 'Portable note', exact: true })
  ).toBeVisible({ timeout: 20_000 });
});

test('a restore that fails or is cancelled gives the vault back', async ({
  page
}) => {
  await holdBackupWorker(page);
  await openDataSettings(page);
  const dialog = page.getByRole('alertdialog');
  const replace = async () => {
    await page.evaluate(() => Reflect.deleteProperty(window, 'releaseBackup'));
    await chooseBackup(page, NATIVE_BACKUP);
    await dialog.getByRole('button', { name: 'Restore this vault' }).click();
    await dialog.getByRole('button', { name: 'Replace vault' }).click();
    await page.waitForFunction(() => 'releaseBackup' in window);
  };
  const finishBackup = () =>
    Promise.all([
      page.waitForEvent('download'),
      page.evaluate(() =>
        (window as unknown as { releaseBackup(): void }).releaseBackup()
      )
    ]);

  await replace();
  await page.evaluate(() =>
    (window as unknown as { killBackup(): void }).killBackup()
  );
  await expect(dialog).toContainText('killed');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);

  await replace();
  await finishBackup();
  await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(dialog).toHaveCount(0);

  await replace();
  await finishBackup();
  await dialog
    .getByRole('button', { name: 'Backup saved, replace vault' })
    .click();
  await expect(dialog).toContainText('Replacing your vault');
  await page.waitForFunction(() => 'failReplace' in window);
  await page.evaluate(() =>
    (window as unknown as { failReplace(): void }).failReplace()
  );
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);

  await page.keyboard.press('Escape');
  const welcome = page
    .getByRole('group', { name: 'File tree' })
    .getByRole('button', { name: 'Welcome', exact: true });
  await welcome.click();
  const editor = page.locator('.ProseMirror').first();
  await editor.fill('Edited after the failure');
  await expect(editor).toHaveText('Edited after the failure');
  await expect
    .poll(async () => (await loadNoteTitled(page, 'Welcome')).body)
    .toContain('Edited after the failure');
});

test('merging a native backup adds its notes and keeps the vault', async ({
  page
}) => {
  await rpc(page, 'create_note', {
    input: { title: 'Kept through the merge' }
  });
  await openDataSettings(page);
  await chooseBackup(page, NATIVE_BACKUP);
  const dialog = page.getByRole('alertdialog');
  await dialog.getByRole('button', { name: 'Merge missing items' }).click();
  await expect(dialog).toContainText('Merge complete');
  expect(await noteTitles(page)).toEqual(
    expect.arrayContaining(['Kept through the merge', 'Portable note'])
  );
});

test('a browser backup restores the vault it came from', async ({ page }) => {
  const note = await rpc(page, 'create_note', {
    input: { title: 'Original title' }
  });
  const settings = await openDataSettings(page);
  const [backup] = await Promise.all([
    page.waitForEvent('download'),
    settings.getByRole('button', { name: 'Back up now' }).click()
  ]);
  const path = await backup.path();
  await page
    .getByRole('alertdialog')
    .getByRole('button', { name: 'Close', exact: true })
    .click();
  await rpc(page, 'save_note', { input: { id: note.id, title: 'Renamed' } });

  await chooseBackup(page, path);
  await replaceVault(page);
  const titles = await noteTitles(page);
  expect(titles).toContain('Original title');
  expect(titles).not.toContain('Renamed');
});

test('a file that is not a sound backup leaves the vault alone', async ({
  page
}) => {
  await rpc(page, 'create_note', { input: { title: 'Still here' } });
  await openDataSettings(page);
  const refusal = page.getByRole('alertdialog');

  await chooseBackup(page, {
    name: 'holiday-photos.zip',
    mimeType: 'application/zip',
    buffer: Buffer.from('this is not a zip')
  });
  await expect(refusal).toContainText('not a Mindstream backup');
  await refusal.getByRole('button', { name: 'OK' }).click();

  const original = unzipSync(new Uint8Array(await readFile(NATIVE_BACKUP)));
  original['data.db'] = original['data.db'].slice();
  original['data.db'][4096] ^= 0xff;
  await chooseBackup(page, {
    name: 'tampered.zip',
    mimeType: 'application/zip',
    buffer: Buffer.from(zipSync(original))
  });
  await expect(refusal).toContainText('checksum mismatch');
  await refusal.getByRole('button', { name: 'OK' }).click();

  expect(await noteTitles(page)).toContain('Still here');
  expect(await noteTitles(page)).not.toContain('Portable note');
});

test('an imported PDF is stored and handed to the page byte for byte', async ({
  page
}) => {
  const pdf = await PDFDocument.create();
  pdf.addPage([595, 842]);
  // Several megabytes, so that it crosses more than one chunk on its way.
  await pdf.attach(randomBytes(3_500_000), 'data.bin');
  const buffer = Buffer.from(await pdf.save());
  const chooser = page.waitForEvent('filechooser');
  await clickFileTreeCreateAction(page, 'Import PDF');
  await (
    await chooser
  ).setFiles({ name: 'Paper.pdf', mimeType: 'application/pdf', buffer });
  await expect(page.locator('.pdf-page-scroller canvas').first()).toBeVisible();

  const note = await loadNoteTitled(page, 'Paper');
  const { pdfAssetId } = JSON.parse(note.body) as { pdfAssetId: string };
  // `rawJson` is how the app asks: the bytes come beside the JSON.
  const fetched = await page.evaluate(
    async ({ noteId, id }) => {
      const worker = (window as unknown as { vaultWorker: Worker }).vaultWorker;
      const request = 2_000_000_000;
      const answer = new Promise<{ json: string; bytes: Uint8Array }>(
        (resolve) =>
          worker.addEventListener('message', (event) => {
            if (event.data.id === request) resolve(event.data);
          })
      );
      worker.postMessage({
        id: request,
        method: 'invoke',
        args: {
          command: 'fetch_drawing_asset',
          args: { noteId, id },
          rawJson: true
        }
      });
      const { json, bytes } = await answer;
      const digest = await crypto.subtle.digest(
        'SHA-256',
        bytes as Uint8Array<ArrayBuffer>
      );
      return {
        summary: JSON.parse(json),
        sha256: Array.from(new Uint8Array(digest), (byte) =>
          byte.toString(16).padStart(2, '0')
        ).join('')
      };
    },
    { noteId: note.id, id: pdfAssetId }
  );
  expect(fetched.sha256).toBe(
    createHash('sha256').update(buffer).digest('hex')
  );
  expect(fetched.summary).toMatchObject({
    id: pdfAssetId,
    mime_type: 'application/pdf',
    size: buffer.length
  });
  expect(fetched.summary).not.toHaveProperty('bytes');
});

async function startImport(
  page: Page,
  choice: string,
  files: string | { name: string; mimeType: string; buffer: Buffer }
) {
  const settings = await openDataSettings(page);
  await settings
    .getByRole('button', { name: 'Import notes', exact: true })
    .click();
  const dialog = page.getByRole('alertdialog');
  const [chooser] = await Promise.all([
    page.waitForEvent('filechooser'),
    dialog.getByRole('button', { name: new RegExp(choice) }).click()
  ]);
  const start = dialog.getByRole('button', { name: 'Import', exact: true });
  // For a folder, setFiles waits for an input event that Firefox can send
  // before Playwright listens for it. The call then never returns.
  await Promise.race([chooser.setFiles(files), start.waitFor()]);
  await start.click();
  return dialog;
}

async function importNotes(...args: Parameters<typeof startImport>) {
  const dialog = await startImport(...args);
  await expect(dialog).toContainText('Import finished', { timeout: 20_000 });
}

test('a folder of notes imports with its links and attachments', async ({
  page
}) => {
  const vault = await mkdtemp(join(tmpdir(), 'Köln-vault-'));
  try {
    await mkdir(join(vault, '.obsidian'));
    await mkdir(join(vault, 'Reise'));
    await mkdir(join(vault, 'pics'));
    await writeFile(join(vault, '.obsidian', 'app.json'), '{}');
    await writeFile(
      join(vault, 'Start.md'),
      'Weiter zu [[Köln]] und ![[dom.png]]'
    );
    await writeFile(join(vault, 'Reise', 'Köln.md'), 'Zurück zu [[Start]]');
    const picture = Buffer.from([137, 80, 78, 71, 0, 255]);
    await writeFile(join(vault, 'pics', 'dom.png'), picture);

    await importNotes(page, 'Choose a folder', vault);

    const start = await loadNoteTitled(page, 'Start');
    const city = await loadNoteTitled(page, 'Köln');
    expect(start.body).toContain(city.id);
    expect(city.body).toContain(start.id);
    const asset = /asset:mindstream\/([\w-]+)/.exec(start.body)?.[1];
    expect(asset).toBeTruthy();
    expect(
      (
        await rpc(page, 'fetch_drawing_asset', {
          noteId: start.id,
          id: asset!
        })
      ).bytes
    ).toEqual(Array.from(picture));
  } finally {
    await rm(vault, { recursive: true, force: true });
  }
});

// Runs inside the vault worker, before its own module. The worker stops in a
// busy loop right after its first progress ping of an import, so the import
// is still running whenever Stop lands, however fast the browser is.
function holdImportAfterFirstBatch() {
  const post = self.postMessage.bind(self);
  self.postMessage = (message: unknown, ...rest: unknown[]) => {
    (post as (...args: unknown[]) => void)(message, ...rest);
    const progress = (message as { progress?: { phase?: string } })?.progress;
    if (progress?.phase === 'importing') for (;;);
  };
}

test('stopping an import keeps nothing of it and the vault stays usable', async ({
  page
}) => {
  // File selection, the first written batch, and reopening after worker
  // termination each need their own wait budget on a loaded runner.
  test.setTimeout(90_000);
  await page.addInitScript(
    ({ hold }) => {
      const Observed = window.Worker;
      window.Worker = class extends Observed {
        constructor(url: string | URL, options?: WorkerOptions) {
          const href = new URL(url, location.href).href;
          if (!href.includes('sqlite.worker')) {
            super(url, options);
            return;
          }
          const module = (source: string) =>
            URL.createObjectURL(
              new Blob([source], { type: 'text/javascript' })
            );
          const holder = module(`(${hold})();`);
          super(
            module(
              `import ${JSON.stringify(holder)};\nimport ${JSON.stringify(href)};`
            ),
            options
          );
        }
      };
    },
    { hold: holdImportAfterFirstBatch.toString() }
  );
  await hardReload(page);
  const notesBefore = (await noteTitles(page)).length;
  const foldersBefore = (await rpc(page, 'list_collections', {})).length;
  // Two batches, so the first one's progress ping comes before the end.
  const total = 1_000;
  const vault = await mkdtemp(join(tmpdir(), 'large-vault-'));
  try {
    await Promise.all(
      Array.from({ length: total }, (_, index) =>
        writeFile(join(vault, `Note ${index}.md`), `Body ${index}`)
      )
    );
    const dialog = await startImport(page, 'Choose a folder', vault);

    // The first progress ping comes after the first 500 notes are written.
    await expect(dialog).toContainText(/Imported [\d,]+ of 1,000/, {
      timeout: 30_000
    });
    const stoppedWorker = await page.evaluateHandle(
      () => (window as unknown as { vaultWorker: Worker }).vaultWorker
    );
    await dialog.getByRole('button', { name: 'Stop', exact: true }).click();
    await expect(dialog).toContainText('Import stopped', { timeout: 20_000 });
    await expect(dialog).toContainText('Nothing was imported.');

    // The import is one transaction. Reopening the vault after the worker
    // stopped rolls back every batch already written, and its folder too.
    await page.waitForFunction(
      (previous) =>
        (window as unknown as { vaultWorker: Worker }).vaultWorker !== previous,
      stoppedWorker
    );
    await stoppedWorker.dispose();
    await expect
      .poll(
        async () =>
          noteTitles(page).then(
            (titles) => titles.length - notesBefore,
            () => -1
          ),
        { timeout: 30_000 }
      )
      .toBe(0);
    expect((await rpc(page, 'list_collections', {})).length).toBe(
      foldersBefore
    );
  } finally {
    await rm(vault, { recursive: true, force: true });
  }
});

test('an Evernote export imports from one file', async ({ page }) => {
  const enex =
    '<?xml version="1.0" encoding="UTF-8"?><en-export><note><title>Aus Evernote</title>' +
    '<content><![CDATA[<en-note>Am <b>Rhein</b></en-note>]]></content>' +
    '<created>20240102T101500Z</created></note></en-export>';
  await importNotes(page, 'Choose a file', {
    name: 'export.enex',
    mimeType: 'application/xml',
    buffer: Buffer.from(enex)
  });
  expect((await loadNoteTitled(page, 'Aus Evernote')).body).toContain('Rhein');
});

// A tar holds each file behind a 512-byte header, padded to 512-byte blocks.
function tarOf(files: Record<string, string>): Buffer {
  const blocks: Buffer[] = [];
  for (const [name, text] of Object.entries(files)) {
    const body = Buffer.from(text);
    const header = Buffer.alloc(512);
    header.write(name, 0);
    header.write('0000644\0', 100);
    header.write('0000000\0', 108);
    header.write('0000000\0', 116);
    header.write(`${body.length.toString(8).padStart(11, '0')}\0`, 124);
    header.write('00000000000\0', 136);
    header.write('        ', 148);
    header.write('0', 156);
    header.write('ustar\0' + '00', 257);
    const sum = header.reduce((total, byte) => total + byte, 0);
    header.write(`${sum.toString(8).padStart(6, '0')}\0 `, 148);
    blocks.push(header, body, Buffer.alloc(-body.length & 511));
  }
  return Buffer.concat([...blocks, Buffer.alloc(1024)]);
}

test('a Joplin archive imports from one file with its links', async ({
  page
}) => {
  const first = '0a1b2c3d4e5f60718293a4b5c6d7e8f9';
  const second = '1b2c3d4e5f60718293a4b5c6d7e8f9a0';
  const item = (title: string, target: string, id: string) =>
    `${title}\n\nSiehe [Link](:/${target}).\n\nid: ${id}\ntype_: 1\n`;
  await importNotes(page, 'Choose a file', {
    name: 'export.jex',
    mimeType: 'application/octet-stream',
    buffer: tarOf({
      [`${first}.md`]: item('Erste Notiz', second, first),
      [`${second}.md`]: item('Zweite Notiz', first, second)
    })
  });
  const one = await loadNoteTitled(page, 'Erste Notiz');
  const two = await loadNoteTitled(page, 'Zweite Notiz');
  expect(one.body).toContain(two.id);
  expect(two.body).toContain(one.id);
});

/** Its owner closed, so the picker's tile opens the vault after all. */
async function openFreedDefault(tab: Page) {
  const tile = tab
    .getByRole('button')
    .filter({ has: tab.getByText('Default', { exact: true }) });
  await expect(tile).not.toContainText('Open in another tab');
  await tile.click();
}

test('a tab that cannot open the database keeps folder and tag settings', async ({
  page,
  context
}) => {
  const settingsKey = 'notes-app:settings:v1:vault:default';
  const folderKey = 'plugins.com.mindstream.templates.core.source-folder';
  const storedFolder = (tab: Page) =>
    tab.evaluate(
      ({ settingsKey, folderKey }) =>
        JSON.parse(localStorage.getItem(settingsKey) ?? '{}')[folderKey],
      { settingsKey, folderKey }
    );
  await setTemplateFolder(page);
  await expect.poll(() => storedFolder(page)).toBeTruthy();
  const folder = await storedFolder(page);

  // The refused tab chooses a vault instead, and has no tree where every
  // folder would look deleted.
  const second = await context.newPage();
  await observeStorage(second);
  await second.goto('/');
  await expect(
    second.getByText('“Default” is open in another tab', { exact: false })
  ).toBeVisible({ timeout: 20_000 });
  // Stay on the refused tab past the settings store's 150 ms save delay, so a
  // wrongful prune would reach localStorage. Nothing should be written.
  await second.waitForTimeout(1_000);
  expect(await storedFolder(second)).toBe(folder);
  await page.close();
  await openFreedDefault(second);
  await expect(
    second
      .getByRole('group', { name: 'File tree' })
      .getByRole('button', { name: 'Welcome', exact: true })
  ).toBeVisible();
  expect(await storedFolder(second)).toBe(folder);
  await openFileTreeCreateMore(second);
  await expect(fileTreeCreateAction(second, 'New from template')).toBeVisible();
});

test('another tab names the vault its owner holds, and opens its persisted data after it closes', async ({
  page,
  context
}) => {
  const note = await rpc(page, 'create_note', {
    input: { title: 'One owner', body: 'Committed before the other tab opens' }
  });
  const second = await context.newPage();
  await observeStorage(second);
  await second.goto('/');
  await expect(
    second.getByText('“Default” is open in another tab', { exact: false })
  ).toBeVisible({ timeout: 20_000 });
  await page.close();
  await openFreedDefault(second);
  await expect(
    second
      .getByRole('group', { name: 'File tree' })
      .getByRole('button', { name: note.title, exact: true })
  ).toBeVisible();
  expect((await rpc(second, 'load_note', { id: note.id })).body).toBe(
    note.body
  );
});

/** Starts of the app from here on are 31 days later, one more than the trash
 *  keeps notes by default. */
async function startAMonthLater(page: Page) {
  await page.addInitScript(() => {
    const Observed = window.Worker;
    window.Worker = class extends Observed {
      constructor(url: string | URL, options?: WorkerOptions) {
        const href = new URL(url, location.href).href;
        const module = (source: string) =>
          URL.createObjectURL(new Blob([source], { type: 'text/javascript' }));
        const later = module(
          `const Now = Date;
          const later = () => Now.now() + 31 * 86_400_000;
          self.Date = class extends Now {
            constructor(...args) {
              super(...(args.length ? args : [later()]));
            }
            static now = later;
          };`
        );
        super(
          href.includes('sqlite.worker')
            ? module(
                `import ${JSON.stringify(later)};\nimport ${JSON.stringify(href)};`
              )
            : url,
          options
        );
      }
    };
  });
}
async function trashedTitles(page: Page) {
  const notes = await rpc(page, 'list_notes', { includeTrashed: true });
  return notes.filter((note) => note.trashed).map((note) => note.title);
}

test('old trash goes for good only after its notice is dismissed', async ({
  page
}) => {
  const { id } = await rpc(page, 'create_note', { input: { title: 'Old' } });
  await rpc(page, 'trash_note', { id });
  const notice = page.getByRole('alert').filter({ hasText: 'for good after' });
  await startAMonthLater(page);
  for (let start = 0; start < 2; start++) {
    await hardReload(page);
    await expect(notice).toContainText('30 days');
    expect(await trashedTitles(page)).toEqual(['Old']);
  }

  await notice.getByRole('button', { name: 'Change setting' }).click();
  const settings = page.getByRole('dialog', { name: 'Settings' });
  await expect(settings.getByText('Trash retention')).toBeVisible();
  await page.keyboard.press('Escape');
  await notice.getByRole('button', { name: 'OK' }).click();
  await expect(notice).toBeHidden();
  expect(await trashedTitles(page)).toEqual(['Old']);

  await hardReload(page);
  await expect.poll(() => trashedTitles(page)).toEqual([]);
  await expect(notice).toBeHidden();
});

test('the browser menu opens on text fields and nowhere else', async ({
  page
}) => {
  const opens = await page.evaluate(() =>
    ['text', 'search', 'checkbox', 'range', 'textarea', 'div'].filter(
      (kind) => {
        const type = document.createElement('input');
        type.type = kind;
        const element =
          type.type === kind ? type : document.createElement(kind);
        document.body.append(element);
        const shown = element.dispatchEvent(
          new MouseEvent('contextmenu', { bubbles: true, cancelable: true })
        );
        element.remove();
        return shown;
      }
    )
  );
  expect(opens).toEqual(['text', 'search', 'textarea']);
});

test('search finds other accent encodings and filters past the best 200 hits', async ({
  page
}) => {
  // Each of the 203 notes is a commit to OPFS.
  test.slow();
  const create = (title: string, body: string, tags: string[] = []) =>
    rpc(page, 'create_note', { input: { title, body, tags } });
  await create('Cafe\u0301 list', 'Named by a Mac');
  await create('Buried', `${'hay '.repeat(500)} needle`, ['rare']);
  for (let i = 0; i <= 200; i++) await create(`Needle ${i}`, 'needle');
  await hardReload(page);

  await page.getByRole('button', { name: 'Search notes' }).click();
  const dialog = page.getByRole('dialog');
  const input = dialog.getByRole('textbox', { name: 'Search notes' });
  await input.fill('caf\u00e9');
  await expect(dialog.locator('mark')).toHaveText('Cafe\u0301');

  const results = dialog.locator('[data-result-index]');
  const buried = results.filter({ hasText: 'Buried' });
  await input.fill('needle');
  await expect(dialog.locator('li').first()).toHaveAttribute(
    'aria-setsize',
    '200'
  );
  // Going up from the first row to the last draws the rows between them.
  await input.press('ArrowUp');
  await expect(results).toHaveCount(200);
  await expect(buried).toHaveCount(0);
  await input.fill('');
  await input.pressSequentially('needle tag:rare ');
  await expect(
    dialog.getByRole('button', { name: 'Remove filter #rare' })
  ).toBeVisible();
  await expect(results).toHaveCount(1);
  await expect(buried).toBeVisible();
});

test('a search that a newer one replaced while it waited is not run', async ({
  page
}) => {
  await rpc(page, 'create_note', {
    input: { title: 'Needle', body: '', tags: [] }
  });
  const hits = await page.evaluate(async () => {
    const worker = (window as unknown as { vaultWorker: Worker }).vaultWorker;
    const ids = [20_001, 20_002, 20_003];
    const found = new Map(ids.map((id) => [id, 0]));
    const answered = new Set<number>();
    const done = new Promise<void>((resolve) => {
      worker.addEventListener('message', ({ data }) => {
        if (!found.has(data.id)) return;
        if ('partial' in data)
          found.set(data.id, found.get(data.id)! + data.partial.length);
        else if (answered.add(data.id).size === ids.length) resolve();
      });
    });
    const filters = {
      kinds: [],
      tags: [],
      editedAfter: null,
      favouritesOnly: false
    };
    for (const id of ids)
      worker.postMessage({
        id,
        method: 'search',
        args: { query: 'needle', filters }
      });
    await done;
    return ids.map((id) => found.get(id));
  });
  expect(hits.slice(1)).toEqual([0, 1]);
});
