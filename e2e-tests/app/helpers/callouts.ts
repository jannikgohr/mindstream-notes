import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { clickElement, insertText, treeItem, waitForShell } from './harness.js';
import { repoRoot } from './preflight.js';
import { invokeTauri } from './tauri.js';

/** An Obsidian vault with one note: a titled, a folded and an untitled callout. */
const VAULT = join(repoRoot, 'e2e-tests/app/fixtures/obsidian-callouts');
export const CALLOUTS_SOURCE = readFileSync(join(VAULT, 'Callouts.md'), 'utf8');
const FOLDER = 'Obsidian callouts';

/** Import the vault, open its note and return the note's id. */
export async function importAndOpenCallouts(): Promise<string> {
  await invokeTauri(browser, 'notes_import_run', {
    options: { source_path: VAULT, create_folder_named: FOLDER }
  });
  const notes = await invokeTauri<Array<{ id: string; title: string }>>(
    browser,
    'list_notes'
  );
  const note = notes.find((n) => n.title === 'Callouts');
  if (!note) throw new Error('the import made no Callouts note');
  // The tree loads at startup and does not see an import made through IPC.
  await browser.refresh();
  await waitForShell();
  await clickElement(treeItem(FOLDER));
  await clickElement(treeItem('Callouts'));
  await $('.ProseMirror blockquote').waitForExist({ timeout: 30_000 });
  return note.id;
}

export interface Quote {
  callout: string | null;
  title: string | null;
}

/** The editor's block quotes, with the callout each one renders as. */
export function quotes(): Promise<Quote[]> {
  return browser.execute(() =>
    Array.from(document.querySelectorAll('.ProseMirror blockquote')).map(
      (quote) => ({
        callout: quote.getAttribute('data-callout'),
        title:
          quote.querySelector('.callout-title')?.textContent?.trim() ?? null
      })
    )
  );
}

export async function waitForQuotes(
  want: Array<string | null>,
  timeoutMsg: string
): Promise<void> {
  await browser.waitUntil(
    async () =>
      JSON.stringify((await quotes()).map((q) => q.callout)) ===
      JSON.stringify(want),
    { timeout: 15_000, timeoutMsg }
  );
}

/** Type at the end of the note (its last line is a plain paragraph). */
export async function typeAtEnd(text: string): Promise<void> {
  await insertText($('.ProseMirror'), text);
}

/** Wait until the stored body holds `marker`, and return it. */
export async function savedBody(id: string, marker: string): Promise<string> {
  let body = '';
  await browser.waitUntil(
    async () => {
      ({ body } = await invokeTauri<{ body: string }>(browser, 'load_note', {
        id
      }));
      return body.includes(marker);
    },
    { timeout: 30_000, timeoutMsg: `the save with ${marker} never landed` }
  );
  return body;
}
