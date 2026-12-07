/** Helpers for the Settings → Data & Backup flows and the native pickers they open. */

import { clickName, textInPage } from './harness.js';
import { invokeTauri } from './tauri.js';

/**
 * Answer the next native file picker with `path`, or cancel it with null.
 * WebDriver can't reach native dialogs, so `e2e-data-dir` builds take this
 * answer instead. Queue it right before the click that opens the picker.
 */
export function answerNextPicker(path: string | null): Promise<void> {
  return invokeTauri(browser, 'e2e_answer_next_picker', { path });
}

export async function openDataSettings(): Promise<void> {
  await clickName('Open settings');
  await clickName('Data & Backup');
}

/** The text of the result dialog titled `title`, once it shows. */
export async function resultText(title: string): Promise<string> {
  const dialog = $(
    `//*[@role="alertdialog"][.//*[normalize-space(text())="${title}"]]`
  );
  await dialog.waitForDisplayed({ timeout: 60_000 });
  return textInPage(dialog);
}

/**
 * A result-dialog chip as it reads, "3 Notes Backed up", matched as a whole so
 * "13 Notes" can't pass for "3 Notes".
 */
export function chip(
  count: number,
  one: string,
  other: string,
  status: string
): RegExp {
  return new RegExp(`(?<!\\d)${count} ${count === 1 ? one : other} ${status}`);
}
