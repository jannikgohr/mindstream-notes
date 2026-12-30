import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const { getSettingValue, installSource, latestRelease, openExternalUrl } =
  vi.hoisted(() => ({
    getSettingValue: vi.fn(),
    installSource: vi.fn(),
    latestRelease: vi.fn(),
    openExternalUrl: vi.fn()
  }));
const { alert, confirm } = vi.hoisted(() => ({
  alert: vi.fn(),
  confirm: vi.fn()
}));

vi.mock('$lib/api/core', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api/core')>()),
  isTauri: () => true
}));
vi.mock('$lib/api', () => ({
  isTauri: () => true,
  installSource,
  latestRelease
}));
vi.mock('$lib/api/external-url', () => ({ openExternalUrl }));
vi.mock('$lib/components/confirm-dialog.svelte', () => ({
  alert,
  confirm
}));
vi.mock('$lib/settings/i18n.svelte', () => ({ tUi: (key: string) => key }));
vi.mock('$lib/settings/store.svelte', () => ({ getSettingValue }));

import {
  notificationState,
  openNotification,
  scanForUpdateNotifications
} from './store.svelte';

const release = (lastBreaking: string | null = null) => ({
  version: '999.0.0',
  lastBreaking,
  upgradeNotes: null
});

beforeEach(() => {
  notificationState.items = [];
  getSettingValue.mockReset().mockReturnValue(true);
  installSource.mockReset().mockResolvedValue('sideload');
  latestRelease.mockReset().mockResolvedValue(release());
  openExternalUrl.mockReset().mockResolvedValue(undefined);
  alert.mockReset();
  confirm.mockReset().mockResolvedValue(true);
  vi.stubGlobal('navigator', {
    userAgent: 'Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36'
  });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it.each([
  ['an ordinary', null, false],
  ['a breaking', '999.0.0', true]
])(
  'tells an APK install about %s update and opens the release page',
  async (_, lastBreaking, breaking) => {
    latestRelease.mockResolvedValue(release(lastBreaking));

    await scanForUpdateNotifications(true);

    expect(notificationState.items).toHaveLength(1);
    expect(notificationState.items[0].data).toMatchObject({
      version: '999.0.0',
      manual: true,
      breaking
    });
    await openNotification('update:999.0.0');
    expect(openExternalUrl).toHaveBeenCalledWith(
      expect.stringMatching(/^https:\/\/github\.com\/.*\/releases\/latest$/)
    );
  }
);

it.each(['google-play', 'unknown'])(
  'asks for no release on a %s install',
  async (source) => {
    installSource.mockResolvedValue(source);
    await scanForUpdateNotifications(true);
    expect(latestRelease).not.toHaveBeenCalled();
    expect(notificationState.items).toEqual([]);
  }
);

it('asks for no release when the setting is off', async () => {
  getSettingValue.mockReturnValue(false);
  await scanForUpdateNotifications(true);
  expect(latestRelease).not.toHaveBeenCalled();
});

it('stays silent without a network', async () => {
  const log = vi.spyOn(console, 'error').mockImplementation(() => {});
  latestRelease.mockRejectedValue(new Error('offline'));
  await scanForUpdateNotifications(true);
  expect(log).toHaveBeenCalled();
  expect(alert).not.toHaveBeenCalled();
  expect(notificationState.items).toEqual([]);
  expect(notificationState.updateScanPending).toBe(false);
  log.mockRestore();
});

it('scans at the start and then every hour until stopped', async () => {
  vi.useFakeTimers();
  vi.resetModules();
  const { startUpdateScans } = await import('./store.svelte');
  const hour = 60 * 60 * 1000;
  const scansAfter = async (ms: number) => {
    await vi.advanceTimersByTimeAsync(ms);
    await vi.dynamicImportSettled();
    await vi.advanceTimersByTimeAsync(0);
    return latestRelease.mock.calls.length;
  };

  const stop = startUpdateScans();
  expect(await scansAfter(0)).toBe(1);
  expect(await scansAfter(hour - 1)).toBe(1);
  expect(await scansAfter(1)).toBe(2);
  stop();
  expect(await scansAfter(2 * hour)).toBe(2);
  // A shell that mounts again waits for its next hour.
  startUpdateScans();
  expect(await scansAfter(0)).toBe(2);
});
