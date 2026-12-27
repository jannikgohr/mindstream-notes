// Driving a device's window. WebKitWebDriver takes no native input, so
// every action is a DOM event sent from the page.
import { waitForClientReady } from '../../app/helpers/harness.js';
import type { Device } from '../lab.js';

const TIMEOUT = 20_000;

/** Wait until `fn` returns something truthy in the page, and return it. */
export async function waitInPage<T>(
  d: Device,
  what: string,
  fn: (...args: never[]) => T,
  ...args: unknown[]
): Promise<NonNullable<T>> {
  let found: T | undefined;
  await d.client.waitUntil(
    async () => {
      found = (await d.client.execute(fn as never, ...(args as never[]))) as T;
      return !!found;
    },
    { timeout: TIMEOUT, timeoutMsg: `${d.name}: ${what}` }
  );
  return found as NonNullable<T>;
}

/** Click the first element matching `selector`, once there is one. */
export async function click(d: Device, selector: string) {
  await waitInPage(
    d,
    `nothing to click at ${selector}`,
    (sel: string) => {
      const el = document.querySelector<HTMLElement>(sel);
      if (!el) return false;
      el.scrollIntoView({ block: 'center' });
      el.click();
      return true;
    },
    selector
  );
}

/** Load the window again, so the tree shows writes made through IPC. */
export async function reload(d: Device) {
  await d.client.refresh();
  await waitForClientReady(d.client, `reload:${d.name}`);
  // The window turns the sync timer back on; see signIn.
  await d.invoke('set_sync_schedule', {
    enabled: false,
    intervalSecs: 0,
    live: false
  });
}

export const nav = (d: Device, label: 'Home' | 'Trash') =>
  click(d, `nav[aria-label="Primary"] button[aria-label="${label}"]`);

/** Open a note from the Home tree and show the details panel. */
export async function openNote(d: Device, id: string) {
  await nav(d, 'Home');
  await click(d, `[data-note-id="${id}"] > button`);
  await waitInPage(
    d,
    'the note did not become the active one',
    (noteId: string) =>
      document
        .querySelector(`[data-note-id="${noteId}"] > button`)
        ?.getAttribute('aria-current') === 'page',
    id
  );
  const hidden = await d.client.execute(
    () => !!document.querySelector('button[aria-label="Show right sidebar"]')
  );
  if (hidden) await click(d, 'button[aria-label="Show right sidebar"]');
}

/** Type at the end of the open Markdown note. */
export async function typeAtEnd(d: Device, text: string) {
  await waitInPage(
    d,
    'no editor to type into',
    (value: string) => {
      const editor = document.querySelector<HTMLElement>('.ProseMirror');
      if (!editor) return false;
      editor.focus();
      const range = document.createRange();
      range.selectNodeContents(editor);
      range.collapse(false);
      const selection = window.getSelection()!;
      selection.removeAllRanges();
      selection.addRange(range);
      document.execCommand('insertText', false, value);
      return true;
    },
    text
  );
}

/** The history panel's versions, newest first, as their origin labels. */
export function historyOrigins(d: Device) {
  return d.client.execute(() =>
    Array.from(document.querySelectorAll('ul > li > button'))
      .map((entry) => entry.textContent ?? '')
      .map((text) =>
        text.includes('From sync')
          ? 'remote'
          : text.includes('This device')
            ? 'local'
            : ''
      )
      .filter(Boolean)
  );
}
