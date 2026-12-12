/**
 * T3 — flow 3.1 / 3.2: settings + UI preferences persist across a restart.
 * Bindings are unit-tested off-Tauri (no-op branches); the real persistence
 * through desktop_settings IPC to disk / OS is only provable by restarting.
 */

import { expect } from '@wdio/globals';
import {
  byName,
  clickElement,
  clickMenuItem,
  clickName,
  restartApp,
  waitForShell
} from '../../helpers/harness.js';
import { invokeTauri } from '../../helpers/tauri.js';

/** The vault's UI settings as the app last wrote them to disk. */
async function savedUiSettings(): Promise<Record<string, unknown>> {
  const { active } = await invokeTauri<{ active: string }>(
    browser,
    'list_profiles'
  );
  const snapshot = await invokeTauri<{ values: Record<string, unknown> }>(
    browser,
    'load_ui_settings',
    { expectedVaultId: active }
  );
  return snapshot.values;
}

/** Where the left sidebar's resize handle sits, in CSS pixels. */
function leftSidebarEdge(): Promise<number> {
  return browser.execute(() =>
    Math.round(
      document
        .querySelector('[aria-label="Resize left sidebar"]')!
        .getBoundingClientRect().left
    )
  );
}

/** The theme mode on disk: `get_desktop_theme_mode` reads the settings file. */
function savedThemeMode(): Promise<unknown> {
  return browser.execute(() =>
    (
      window as unknown as {
        __TAURI_INTERNALS__: { invoke(command: string): Promise<unknown> };
      }
    ).__TAURI_INTERNALS__.invoke('get_desktop_theme_mode')
  );
}

describe('T3 settings persistence', function () {
  beforeEach(async () => {
    await waitForShell();
  });

  it('remembers the colour theme across a restart (3.1)', async () => {
    // The theme button's accessible name encodes the current + next mode.
    const themeButton = $('button[aria-label^="Theme:"]');
    const before = await themeButton.getAttribute('aria-label');
    await clickElement(themeButton);
    const after = await themeButton.getAttribute('aria-label');
    expect(after).not.toBe(before);

    // The label changes before the setting is saved, and a save is two synced
    // writes (backup, then file). Restarting at once can kill the app between
    // them, which a fresh Windows build does often, so wait for the file.
    const chosen = after?.match(/^Theme: (\w+)/)?.[1].toLowerCase();
    await browser.waitUntil(async () => (await savedThemeMode()) === chosen, {
      timeout: 10_000,
      timeoutMsg: `the theme mode "${chosen}" was not saved`
    });

    await restartApp();
    await waitForShell();

    const persisted = await $('button[aria-label^="Theme:"]').getAttribute(
      'aria-label'
    );
    // The mode chosen before the restart is the one rehydrated from disk.
    expect(persisted).toBe(after);
  });

  // TODO: language = German and "close to tray" for flow 3.1.

  it('remembers the sidebar and the sort order across a restart (3.2)', async () => {
    // Drag the left sidebar 80px wider. WebKitWebDriver takes no native
    // input, and a synthetic pointer cannot be captured, so skip the capture.
    const before = await leftSidebarEdge();
    await browser.execute(() => {
      const handle = document.querySelector<HTMLElement>(
        '[aria-label="Resize left sidebar"]'
      )!;
      handle.setPointerCapture = () => {};
      handle.releasePointerCapture = () => {};
      const x = handle.getBoundingClientRect().left;
      const at = (clientX: number) => ({
        bubbles: true,
        pointerId: 1,
        button: 0,
        clientX,
        clientY: 200
      });
      handle.dispatchEvent(new PointerEvent('pointerdown', at(x)));
      handle.dispatchEvent(new PointerEvent('pointermove', at(x + 80)));
      handle.dispatchEvent(new PointerEvent('pointerup', at(x + 80)));
    });
    const widened = await leftSidebarEdge();
    expect(widened).toBe(before + 80);

    await clickName('Choose how to sort');
    await clickMenuItem('Recently modified');
    await clickName('Choose how to sort');
    await clickMenuItem('Sort descending');
    await clickName('Toggle left sidebar');
    await expect(byName('Toggle left sidebar')).toHaveAttribute(
      'aria-expanded',
      'false'
    );

    // Each change is its own write. Restart only once all four are on disk.
    await browser.waitUntil(
      async () => {
        const saved = await savedUiSettings();
        return (
          saved['ui.leftSidebarOpen'] === false &&
          typeof saved['appearance.leftSidebarWidth'] === 'number' &&
          saved['appearance.sortStrategy'] === 'modified' &&
          saved['ui.sortDirection'] === 'desc'
        );
      },
      { timeout: 10_000, timeoutMsg: 'the UI preferences were not saved' }
    );

    await restartApp();
    await expect(byName('Toggle left sidebar')).toHaveAttribute(
      'aria-expanded',
      'false'
    );
    await clickName('Toggle left sidebar');
    await waitForShell();
    expect(await leftSidebarEdge()).toBe(widened);

    // The menu marks the current strategy and offers the other direction.
    await clickName('Choose how to sort');
    await expect(
      $(
        '//button[@role="menuitem" and .//*[normalize-space(text())="✓ Recently modified"]]'
      )
    ).toBeDisplayed();
    await expect(
      $(
        '//button[@role="menuitem" and .//*[normalize-space(text())="Sort ascending"]]'
      )
    ).toBeDisplayed();
  });
});
