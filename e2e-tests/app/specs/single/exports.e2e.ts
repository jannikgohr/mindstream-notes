/**
 * T3 — Markdown exports: one note to a file from the tree menu, and the whole
 * vault to a folder from Settings. Both render in the page and stream the
 * files through an export session; the pickers are answered through
 * `e2e_answer_next_picker`. Layout and naming have unit tests; this tier proves
 * the files land on disk through the real dialogs and IPC.
 */

import { expect } from '@wdio/globals';
import { mkdtempSync, readdirSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, relative } from 'node:path';
import {
  answerNextPicker,
  chip,
  openDataSettings,
  resultText
} from '../../helpers/data-settings.js';
import {
  clickElement,
  clickLastButtonText,
  clickMenuItem,
  clientHelpers,
  closeSettings,
  closeSettingsIfOpen,
  treeItem,
  waitForShell
} from '../../helpers/harness.js';
import { invokeTauri } from '../../helpers/tauri.js';

interface NoteSummary {
  id: string;
  title: string;
  parent_collection_id: string | null;
  note_kind: string;
}

interface Collection {
  id: string;
  name: string;
}

const outDir = () => mkdtempSync(join(tmpdir(), 'mindstream-e2e-exports-'));

function filesUnder(root: string): string[] {
  return readdirSync(root, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => relative(root, join(entry.parentPath, entry.name)));
}

/**
 * Resolves once a toast reading `text` has shown and gone again. Arm it before
 * the click that raises the toast, so even a fast one can't be missed.
 */
async function armToast(text: string): Promise<() => Promise<void>> {
  await browser.execute((wanted: string) => {
    const shown = () => document.body.textContent?.includes(wanted) ?? false;
    (window as unknown as { __e2eToastGone: Promise<void> }).__e2eToastGone =
      new Promise((resolve) => {
        let seen = false;
        const observer = new MutationObserver(() => {
          if (shown()) seen = true;
          else if (seen) {
            observer.disconnect();
            resolve();
          }
        });
        observer.observe(document.body, {
          childList: true,
          subtree: true,
          characterData: true
        });
      });
  }, text);
  return async () => {
    await browser.execute(
      () =>
        (window as unknown as { __e2eToastGone: Promise<void> }).__e2eToastGone
    );
  };
}

describe('T3 Markdown exports', function () {
  this.timeout(180_000);

  beforeEach(async () => {
    await waitForShell();
  });

  afterEach(async () => {
    await closeSettingsIfOpen();
  });

  it('exports one note to the file the save dialog names', async () => {
    const notes = await invokeTauri<NoteSummary[]>(browser, 'list_notes');
    const welcome = notes.find((note) => note.title === 'Welcome')!;
    const { body } = await invokeTauri<{ body: string }>(browser, 'load_note', {
      id: welcome.id
    });
    const file = join(outDir(), 'Welcome.md');

    await clickElement(treeItem('Welcome'), { button: 'right' });
    await clickMenuItem('Export');
    // The progress toast goes once export_finish has written the file.
    const finished = await armToast('Exporting Markdown…');
    await answerNextPicker(file);
    await clickMenuItem('Markdown');
    await finished();

    const text = readFileSync(file, 'utf8');
    expect(text).toMatch(/^---\n/);
    expect(text).toContain(`id: ${welcome.id}\n`);
    expect(text.endsWith(body.trimStart())).toBe(true);
  });

  it('exports the vault as Markdown into the picked folder', async () => {
    const run = Date.now();
    const folderName = `Export folder ${run}`;
    const noteName = `Export child ${run}`;
    const ui = clientHelpers(browser);
    await ui.newRootFolder(folderName);
    await ui.newNoteInFolder(folderName, noteName);

    const notes = await invokeTauri<NoteSummary[]>(browser, 'list_notes');
    const folders = await invokeTauri<Collection[]>(
      browser,
      'list_collections'
    );
    const folderNames = new Map(folders.map((f) => [f.id, f.name]));
    const markdown = notes.filter((note) => note.note_kind === 'markdown');
    const expected = markdown.map((note) =>
      note.parent_collection_id
        ? join(folderNames.get(note.parent_collection_id)!, `${note.title}.md`)
        : `${note.title}.md`
    );
    const child = markdown.find((note) => note.title === noteName)!;
    const root = outDir();

    await openDataSettings();
    await answerNextPicker(root);
    await clickLastButtonText(browser, 'Export vault');
    const text = await resultText('Notes exported');

    expect(text).toMatch(
      chip(markdown.length, 'Note', 'Notes', 'Saved as Markdown')
    );
    expect(text).toContain(root);
    expect(filesUnder(root)).toEqual(expect.arrayContaining(expected));
    expect(
      readFileSync(join(root, folderName, `${noteName}.md`), 'utf8')
    ).toContain(`id: ${child.id}\n`);
    await clickLastButtonText(browser, 'Close');
    await closeSettings();
  });
});
