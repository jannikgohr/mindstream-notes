/**
 * T3 — flows 1.2 / 1.3 / 1.4: back the vault up, then import it as a restore
 * and as a merge. WebDriver can't answer the native save and open pickers, so
 * each one is answered ahead of time through `e2e_answer_next_picker`, which
 * only `e2e-data-dir` builds compile. `backup_now` and `import_begin` still run
 * in full. The SQL merge and the result dialog builders have unit tests; this
 * tier proves the commands, the files on disk and a real restart.
 */

import { expect } from '@wdio/globals';
import { mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import {
  byName,
  clickLastButtonText,
  clickName,
  closeSettings,
  closeSettingsIfOpen,
  restartApp,
  textInPage,
  treeItem,
  waitForShell
} from '../../helpers/harness.js';
import { invokeTauri } from '../../helpers/tauri.js';

interface NoteSummary {
  id: string;
  title: string;
  parent_collection_id: string | null;
}

interface Collection {
  id: string;
  name: string;
  parent_collection_id: string | null;
}

interface BackupReport {
  destination: string | null;
  counts: { notes: number; folders: number };
}

// Backups may not land inside the vault or its app root, so they go beside it.
const backupDir = mkdtempSync(join(tmpdir(), 'mindstream-e2e-backups-'));
let backups = 0;

function nextBackupPath(): string {
  backups += 1;
  return join(backupDir, `backup-${backups}.zip`);
}

function answerNextPicker(path: string | null): Promise<void> {
  return invokeTauri(browser, 'e2e_answer_next_picker', { path });
}

function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  return invokeTauri<T>(browser, command, args);
}

const allNotes = () =>
  call<NoteSummary[]>('list_notes', { includeTrashed: true });
// The trash is a collection row, but no backup or merge counts it.
const allFolders = async () =>
  (await call<Collection[]>('list_collections')).filter(
    (folder) => folder.id !== 'trash'
  );

function createFolder(name: string, parent: string | null = null) {
  return call<Collection>('create_collection', {
    input: { name, parent_collection_id: parent }
  });
}

function createNote(title: string, parent: string | null = null) {
  return call<NoteSummary>('create_note', {
    input: { title, body: `${title} body`, parent_collection_id: parent }
  });
}

/** Back up through the command, for tests whose subject is the import. */
async function backUpTo(path: string): Promise<BackupReport> {
  await answerNextPicker(path);
  const report = await call<BackupReport | null>('backup_now');
  if (!report) throw new Error('backup_now cancelled with a path queued');
  return report;
}

async function openDataSettings(): Promise<void> {
  await clickName('Open settings');
  await clickName('Data & Backup');
}

/** The text of the result dialog titled `title`, once it shows. */
async function resultText(title: string): Promise<string> {
  const dialog = $(
    `//*[@role="alertdialog"][.//*[normalize-space(text())="${title}"]]`
  );
  await dialog.waitForDisplayed({ timeout: 60_000 });
  return textInPage(dialog);
}

function chip(count: number, one: string, other: string, status: string) {
  return `${count} ${count === 1 ? one : other} ${status}`;
}

function idsOf(rows: Array<{ id: string }>): Set<string> {
  return new Set(rows.map((row) => row.id));
}

describe('T3 backup export / import', function () {
  this.timeout(240_000);

  beforeEach(async () => {
    await waitForShell();
  });

  afterEach(async () => {
    await closeSettingsIfOpen();
  });

  it('cancelling either picker writes and stages nothing', async () => {
    await answerNextPicker(null);
    expect(await call('backup_now')).toBeNull();
    await answerNextPicker(null);
    expect(await call('import_begin')).toBeNull();
  });

  it('exports the vault to a .zip with the counts in the dialog (1.2)', async () => {
    const run = Date.now();
    const folder = await createFolder(`Export folder ${run}`);
    await createNote(`Export child ${run}`, folder.id);
    await createNote(`Export root ${run}`);
    const notes = (await allNotes()).length;
    const folders = (await allFolders()).length;
    const zip = nextBackupPath();

    await openDataSettings();
    await answerNextPicker(zip);
    await clickLastButtonText(browser, 'Back up now');
    const text = await resultText('Backup saved');

    expect(text).toContain(chip(notes, 'Note', 'Notes', 'Backed up'));
    expect(text).toContain(chip(folders, 'Folder', 'Folders', 'Backed up'));
    expect(text).toContain(zip);
    expect(readFileSync(zip).subarray(0, 4).toString('latin1')).toBe(
      'PK\x03\x04'
    );
    await clickLastButtonText(browser, 'Close');
    await closeSettings();
  });

  it('merges a backup, adding only ids the vault lacks (1.4)', async () => {
    const run = Date.now();
    const kept = await createFolder(`Merge folder ${run}`);
    const child = await createNote(`Merge child ${run}`, kept.id);
    const edited = await createNote(`Merge edited ${run}`);
    const trashed = await createFolder(`Merge trashed ${run}`);
    await call('trash_many', { items: [{ kind: 'folder', id: trashed.id }] });
    const zip = nextBackupPath();
    await backUpTo(zip);
    const backupNotes = idsOf(await allNotes());
    const backupFolders = idsOf(await allFolders());

    // An id the vault still has keeps its local copy, edits and all. The
    // purged folder and note come back. The trashed folder's parent is the
    // trash, which merge never restores into, so it lands at root.
    await call('save_note', {
      input: { id: edited.id, title: `Merge edited ${run} (local)` }
    });
    await call('trash_many', { items: [{ kind: 'folder', id: kept.id }] });
    await call('empty_trash');
    const local = await createNote(`Merge local ${run}`);
    const beforeNotes = idsOf(await allNotes());
    const beforeFolders = idsOf(await allFolders());
    expect(beforeNotes.has(child.id)).toBe(false);
    expect(beforeFolders.has(kept.id)).toBe(false);
    expect(beforeFolders.has(trashed.id)).toBe(false);
    const notesAdded = [...backupNotes].filter((id) => !beforeNotes.has(id));
    const foldersAdded = [...backupFolders].filter(
      (id) => !beforeFolders.has(id)
    );

    await openDataSettings();
    await answerNextPicker(zip);
    await clickLastButtonText(browser, 'Restore from backup');
    await byName('Import Mindstream Notes backup').waitForDisplayed({
      timeout: 60_000
    });
    await clickLastButtonText(browser, 'Merge missing items');
    const text = await resultText('Merge complete');

    expect(text).toContain(chip(notesAdded.length, 'Note', 'Notes', 'Added'));
    expect(text).toContain(
      chip(foldersAdded.length, 'Folder', 'Folders', 'Added')
    );
    expect(text).toContain(chip(0, 'At root', 'At root', 'Folder missing'));
    await clickLastButtonText(browser, 'Close');
    await closeSettings();

    const notes = await allNotes();
    const folders = await allFolders();
    expect(idsOf(notes)).toEqual(new Set([...beforeNotes, ...notesAdded]));
    expect(idsOf(folders)).toEqual(
      new Set([...beforeFolders, ...foldersAdded])
    );
    const byId = new Map(notes.map((note) => [note.id, note]));
    expect(byId.get(edited.id)?.title).toBe(`Merge edited ${run} (local)`);
    expect(byId.get(child.id)?.parent_collection_id).toBe(kept.id);
    expect(byId.has(local.id)).toBe(true);
    expect(
      folders.find((folder) => folder.id === trashed.id)?.parent_collection_id
    ).toBeNull();
    await expect(treeItem(`Merge folder ${run}`)).toBeDisplayed();
    await expect(treeItem(`Merge trashed ${run}`)).toBeDisplayed();
  });

  // Last: it replaces the whole vault the other tests wrote into.
  it('restores a backup across a real restart (1.3)', async () => {
    const run = Date.now();
    const folder = await createFolder(`Restore folder ${run}`);
    const kept = await createNote(`Restore child ${run}`, folder.id);
    const zip = nextBackupPath();
    const report = await backUpTo(zip);
    const backupNotes = idsOf(await allNotes());
    const backupFolders = idsOf(await allFolders());

    await call('purge_many', {
      items: [{ kind: 'folder', id: folder.id }]
    });
    const extra = await createNote(`Restore extra ${run}`);

    await openDataSettings();
    await answerNextPicker(zip);
    await clickLastButtonText(browser, 'Restore from backup');
    await byName('Import Mindstream Notes backup').waitForDisplayed({
      timeout: 60_000
    });
    await clickLastButtonText(browser, 'Restore this vault');
    await byName('Replace everything?').waitForDisplayed({ timeout: 30_000 });
    await clickLastButtonText(browser, 'Replace vault');
    const text = await resultText('Restart to finish restore');
    expect(text).toContain(
      chip(report.counts.notes, 'Note', 'Notes', 'Will restore')
    );
    expect(text).toContain(
      chip(report.counts.folders, 'Folder', 'Folders', 'Will restore')
    );
    // "Restart now" relaunches through plugin-process, which would start an
    // app WebDriver isn't attached to. The harness restart is the real one.
    await clickLastButtonText(browser, 'Later');
    await closeSettings();

    await restartApp();
    await waitForShell();
    expect(idsOf(await allNotes())).toEqual(backupNotes);
    expect(idsOf(await allFolders())).toEqual(backupFolders);
    await expect(treeItem(`Restore folder ${run}`)).toBeDisplayed();
    await expect(treeItem(`Restore extra ${run}`)).not.toBeDisplayed();
    const restored = await call<NoteSummary[]>('list_notes', {
      includeTrashed: false
    });
    expect(
      restored.find((note) => note.id === kept.id)?.parent_collection_id
    ).toBe(folder.id);
    expect(restored.some((note) => note.id === extra.id)).toBe(false);
  });
});
