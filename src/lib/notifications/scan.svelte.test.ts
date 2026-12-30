import { beforeEach, describe, expect, it, vi } from 'vitest';

const {
  isTauri,
  getSettingValue,
  checkForAvailableUpdate,
  installAvailableUpdate
} = vi.hoisted(() => ({
  isTauri: vi.fn(),
  getSettingValue: vi.fn(),
  checkForAvailableUpdate: vi.fn(),
  installAvailableUpdate: vi.fn()
}));

vi.mock('$lib/api/core', () => ({ isTauri }));
vi.mock('$lib/settings/store.svelte', () => ({ getSettingValue }));
vi.mock('$lib/updater', () => ({
  checkForAvailableUpdate,
  installAvailableUpdate
}));

import {
  dismissNotification,
  notificationState,
  scanForUpdateNotifications,
  shownNotifications
} from './store.svelte';

beforeEach(() => {
  localStorage.clear();
  notificationState.items = [];
  notificationState.updateScanPending = false;
  isTauri.mockReset().mockReturnValue(true);
  getSettingValue.mockReset().mockReturnValue(true);
  checkForAvailableUpdate.mockReset().mockResolvedValue(null);
  installAvailableUpdate.mockReset().mockResolvedValue(undefined);
});

describe('scanForUpdateNotifications (Tauri)', () => {
  it('does nothing when the scan-for-updates setting is off', async () => {
    getSettingValue.mockReturnValue(false);
    await scanForUpdateNotifications(true);
    expect(checkForAvailableUpdate).not.toHaveBeenCalled();
    expect(notificationState.updateScanPending).toBe(false);
  });

  it('clears stale update notifications when nothing is available', async () => {
    notificationState.items = [
      {
        id: 'update:old',
        kind: 'update',
        widgetType: 'update',
        createdAt: 0,
        data: {}
      }
    ];
    checkForAvailableUpdate.mockResolvedValue(null);

    await scanForUpdateNotifications(true);

    expect(notificationState.items).toHaveLength(0);
    expect(notificationState.updateScanPending).toBe(false);
  });

  it('posts an update notification whose onOpen installs the update', async () => {
    const available = {
      version: '9.9.9',
      currentVersion: '1.0.0',
      update: {}
    };
    checkForAvailableUpdate.mockResolvedValue(available);

    await scanForUpdateNotifications(true);

    expect(notificationState.items).toHaveLength(1);
    const item = notificationState.items[0];
    expect(item.id).toBe('update:9.9.9');
    expect(item.kind).toBe('update');
    expect(item.data).toEqual({
      version: '9.9.9',
      currentVersion: '1.0.0',
      manual: false,
      breaking: false
    });

    await item.onOpen?.();
    expect(installAvailableUpdate).toHaveBeenCalledWith(available);
    expect(notificationState.updateScanPending).toBe(false);
  });

  it('marks the offer manual when this install only opens the release page', async () => {
    checkForAvailableUpdate.mockResolvedValue({
      version: '9.9.9',
      currentVersion: '1.0.0',
      manual: 'deb',
      update: {}
    });

    await scanForUpdateNotifications(true);

    expect(notificationState.items[0].data).toMatchObject({ manual: true });
  });

  it('marks the offer breaking when older versions lose the data', async () => {
    checkForAvailableUpdate.mockResolvedValue({
      version: '9.9.9',
      currentVersion: '1.0.0',
      breaking: { upgradeNotes: null },
      update: {}
    });

    await scanForUpdateNotifications(true);

    expect(notificationState.items[0].data).toMatchObject({ breaking: true });
  });

  it('keeps a dismissed offer hidden until a newer version replaces it', async () => {
    const offer = (version: string) => ({
      version,
      currentVersion: '1.0.0',
      update: {}
    });
    checkForAvailableUpdate.mockResolvedValue(offer('1.1.0'));
    await scanForUpdateNotifications(true);
    dismissNotification('update:1.1.0');

    await scanForUpdateNotifications(true);
    // A check that fails, offline for one, also answers null.
    checkForAvailableUpdate.mockResolvedValue(null);
    await scanForUpdateNotifications(true);
    checkForAvailableUpdate.mockResolvedValue(offer('1.1.0'));
    await scanForUpdateNotifications(true);
    expect(shownNotifications()).toEqual([]);

    checkForAvailableUpdate.mockResolvedValue(offer('1.2.0'));
    await scanForUpdateNotifications(true);
    expect(notificationState.items.map((item) => item.id)).toEqual([
      'update:1.2.0'
    ]);
    expect(shownNotifications()).toHaveLength(1);
  });

  it('keeps a dismissed offer hidden after a restart, but not a newer one', async () => {
    const offer = (version: string) => ({
      version,
      currentVersion: '1.0.0',
      update: {}
    });
    const restart = async () => {
      vi.resetModules();
      const store = await import('./store.svelte');
      await store.scanForUpdateNotifications(true);
      return store.shownNotifications().map((item) => item.id);
    };
    checkForAvailableUpdate.mockResolvedValue(offer('1.1.0'));
    await scanForUpdateNotifications(true);
    dismissNotification('update:1.1.0');

    expect(await restart()).toEqual([]);

    checkForAvailableUpdate.mockResolvedValue(offer('1.2.0'));
    expect(await restart()).toEqual(['update:1.2.0']);
  });

  it('installs the version that is newest at the moment of the click', async () => {
    checkForAvailableUpdate.mockResolvedValue({
      version: '1.1.0',
      currentVersion: '1.0.0',
      update: {}
    });
    await scanForUpdateNotifications(true);
    const newer = { version: '1.2.0', currentVersion: '1.0.0', update: {} };
    checkForAvailableUpdate.mockResolvedValue(newer);

    await notificationState.items[0].onOpen?.();

    expect(checkForAvailableUpdate).toHaveBeenLastCalledWith({ force: true });
    expect(installAvailableUpdate).toHaveBeenCalledWith(newer);
    expect(notificationState.items.map((item) => item.id)).toEqual([
      'update:1.2.0'
    ]);
  });

  it('installs the known offer when the check at the click fails', async () => {
    const available = { version: '1.1.0', currentVersion: '1.0.0', update: {} };
    checkForAvailableUpdate.mockResolvedValue(available);
    await scanForUpdateNotifications(true);
    checkForAvailableUpdate.mockResolvedValue(null);

    await notificationState.items[0].onOpen?.();

    expect(installAvailableUpdate).toHaveBeenCalledWith(available);
  });
});
