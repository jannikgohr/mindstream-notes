import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const {
  check,
  isTauri,
  installSource,
  latestRelease,
  openExternalUrl,
  alert,
  confirm,
  relaunch,
  checkCoordinatedUpdate,
  installCoordinatedUpdate,
  listen,
  unlisten
} = vi.hoisted(() => ({
  check: vi.fn(),
  isTauri: vi.fn(),
  installSource: vi.fn(),
  latestRelease: vi.fn(),
  openExternalUrl: vi.fn(),
  alert: vi.fn(),
  confirm: vi.fn(),
  relaunch: vi.fn(),
  checkCoordinatedUpdate: vi.fn(),
  installCoordinatedUpdate: vi.fn(),
  listen: vi.fn(),
  unlisten: vi.fn()
}));

vi.mock('@tauri-apps/plugin-updater', () => ({ check }));
vi.mock('$lib/api/updater', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api/updater')>()),
  checkCoordinatedUpdate,
  installCoordinatedUpdate
}));
vi.mock('@tauri-apps/api/event', () => ({ listen }));
vi.mock('@tauri-apps/plugin-process', () => ({ relaunch }));
vi.mock('$lib/api', () => ({ isTauri, installSource, latestRelease }));
vi.mock('$lib/api/external-url', () => ({ openExternalUrl }));
vi.mock('$lib/components/confirm-dialog.svelte', () => ({ alert, confirm }));
vi.mock('$lib/settings/i18n.svelte', () => ({ tUi: (k: string) => k }));

import pkg from '../../../package.json';
import {
  breakingUpdate,
  checkForAvailableUpdate,
  checkForUpdatesInteractively,
  installAvailableUpdate,
  type AvailableUpdate
} from './index';

const fakeUpdate = (
  downloadAndInstall = vi.fn().mockResolvedValue(undefined),
  rawJson: Record<string, unknown> = {}
) =>
  ({
    version: '2.0.0',
    downloadAndInstall,
    rawJson
  }) as unknown as AvailableUpdate['update'];

const NOTES = 'https://example.com/upgrade';

beforeEach(() => {
  check.mockReset();
  isTauri.mockReset().mockReturnValue(true);
  installSource.mockReset().mockResolvedValue('nsis');
  latestRelease.mockReset();
  openExternalUrl.mockReset().mockResolvedValue(undefined);
  alert.mockReset().mockResolvedValue(undefined);
  confirm.mockReset().mockResolvedValue(false);
  relaunch.mockReset().mockResolvedValue(undefined);
  checkCoordinatedUpdate
    .mockReset()
    .mockResolvedValue({ supervised: false, available: null });
  installCoordinatedUpdate.mockReset().mockResolvedValue(undefined);
  unlisten.mockReset();
  listen.mockReset().mockResolvedValue(unlisten);
  vi.spyOn(console, 'error').mockImplementation(() => {});
  vi.spyOn(console, 'info').mockImplementation(() => {});
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('breakingUpdate', () => {
  const manifest = (lastBreaking: unknown) => ({
    last_breaking: lastBreaking,
    upgrade_notes: NOTES
  });

  it.each([
    ['0.4.0', '0.5.0'],
    ['0.9.0', '0.10.0'],
    ['0.5.0', '0.6.0'],
    ['1.9.9', '2.0.0']
  ])('warns from %s, below %s', (current, lastBreaking) => {
    expect(breakingUpdate(current, manifest(lastBreaking))).toEqual({
      upgradeNotes: NOTES
    });
  });

  it.each([
    ['0.5.0', '0.5.0'],
    ['0.5.1', '0.5.0'],
    ['0.10.0', '0.9.0']
  ])('does not warn from %s, at or above %s', (current, lastBreaking) => {
    expect(breakingUpdate(current, manifest(lastBreaking))).toBeUndefined();
  });

  it('does not warn without the field or without a manifest', () => {
    expect(breakingUpdate('0.4.0', { upgrade_notes: NOTES })).toBeUndefined();
    expect(breakingUpdate('0.4.0', undefined)).toBeUndefined();
  });

  it.each([5, null, '', '0.5', 'v0.5.0', '0.5.0-beta', ['0.5.0'], { v: 1 }])(
    'does not warn when last_breaking is %j',
    (lastBreaking) => {
      expect(breakingUpdate('0.4.0', manifest(lastBreaking))).toBeUndefined();
    }
  );

  it('warns without a link when the notes are not an https link', () => {
    for (const notes of [
      undefined,
      7,
      'http://example.com/a',
      'https://',
      'https://example.com:invalid/notes',
      'javascript:x'
    ])
      expect(
        breakingUpdate('0.4.0', {
          last_breaking: '0.5.0',
          upgrade_notes: notes
        })
      ).toEqual({ upgradeNotes: null });
  });
});

describe('checkForAvailableUpdate', () => {
  it('uses the root offer and avoids the worker updater plugin', async () => {
    checkCoordinatedUpdate.mockResolvedValue({
      supervised: true,
      available: { id: 'offer', version: '2.0.0', currentVersion: '1.0.0' }
    });
    const offer = await checkForAvailableUpdate({ force: true });
    expect(offer).toMatchObject({
      coordinated: true,
      coordinatedId: 'offer',
      version: '2.0.0'
    });
    expect(checkCoordinatedUpdate).toHaveBeenCalledWith(true);
    expect(check).not.toHaveBeenCalled();
  });

  it('reads last_breaking from the root offer', async () => {
    // 0.6.1 itself breaks nothing, but 0.6.0 did.
    checkCoordinatedUpdate.mockResolvedValue({
      supervised: true,
      available: {
        id: 'offer',
        version: '0.6.1',
        currentVersion: '0.5.0',
        lastBreaking: '0.6.0',
        upgradeNotes: NOTES
      }
    });
    expect((await checkForAvailableUpdate())?.breaking).toEqual({
      upgradeNotes: NOTES
    });
  });

  it('does not fall back to a worker plugin after a coordinator failure', async () => {
    checkCoordinatedUpdate.mockRejectedValue(new Error('owner unavailable'));
    expect(await checkForAvailableUpdate()).toBeNull();
    expect(check).not.toHaveBeenCalled();
  });

  it('does not check in a worker when the root has no offer', async () => {
    checkCoordinatedUpdate.mockResolvedValue({
      supervised: true,
      available: null
    });
    expect(await checkForAvailableUpdate()).toBeNull();
    expect(check).not.toHaveBeenCalled();
  });
  it('returns null outside Tauri', async () => {
    isTauri.mockReturnValue(false);
    expect(await checkForAvailableUpdate()).toBeNull();
    expect(check).not.toHaveBeenCalled();
  });

  it.each(['deb', 'rpm', 'sideload'])(
    'offers a %s install the release without the updater plugin',
    async (source) => {
      installSource.mockResolvedValue(source);
      latestRelease.mockResolvedValue({
        version: '999.0.0',
        lastBreaking: '999.0.0',
        upgradeNotes: NOTES
      });
      expect(await checkForAvailableUpdate()).toMatchObject({
        manual: source,
        version: '999.0.0',
        currentVersion: pkg.version,
        breaking: { upgradeNotes: NOTES }
      });
      expect(check).not.toHaveBeenCalled();
      expect(checkCoordinatedUpdate).not.toHaveBeenCalled();
    }
  );

  it('tells a manual install it is up to date', async () => {
    installSource.mockResolvedValue('deb');
    latestRelease.mockResolvedValue({
      version: pkg.version,
      lastBreaking: null,
      upgradeNotes: null
    });
    expect(await checkForAvailableUpdate({ alertOnCurrent: true })).toBeNull();
    expect(alert).toHaveBeenCalledWith(
      expect.objectContaining({ title: 'updater.upToDate.title' })
    );
  });

  it('treats a failed install-source lookup as unknown', async () => {
    installSource.mockRejectedValue(new Error('no command'));
    latestRelease.mockResolvedValue({
      version: '999.0.0',
      lastBreaking: null,
      upgradeNotes: null
    });
    expect((await checkForAvailableUpdate({ force: true }))?.manual).toBe(
      'unknown'
    );
  });

  it('checks an unpackaged build only when the user asks', async () => {
    installSource.mockResolvedValue('unknown');
    expect(await checkForAvailableUpdate()).toBeNull();
    expect(latestRelease).not.toHaveBeenCalled();
  });

  it('sends a Google Play install to the store without a version check', async () => {
    installSource.mockResolvedValue('google-play');
    confirm.mockResolvedValue(true);
    expect(
      await checkForAvailableUpdate({ alertOnUnsupported: true })
    ).toBeNull();
    expect(latestRelease).not.toHaveBeenCalled();
    expect(openExternalUrl).toHaveBeenCalledWith(
      expect.stringContaining('play.google.com')
    );
  });

  it('returns null and can alert when the check throws', async () => {
    check.mockRejectedValue(new Error('network'));
    expect(await checkForAvailableUpdate({ alertOnError: true })).toBeNull();
    expect(console.error).toHaveBeenCalledWith(
      '[updater] check failed',
      expect.any(Error)
    );
    expect(alert).toHaveBeenCalledOnce();
  });

  it('returns null and can alert when already up to date', async () => {
    check.mockResolvedValue(null);
    expect(await checkForAvailableUpdate({ alertOnCurrent: true })).toBeNull();
    expect(alert).toHaveBeenCalledOnce();
  });

  it('reads last_breaking from the plugin manifest', async () => {
    check.mockResolvedValue(
      fakeUpdate(undefined, {
        last_breaking: '999.0.0',
        upgrade_notes: NOTES
      })
    );
    expect((await checkForAvailableUpdate())?.breaking).toEqual({
      upgradeNotes: NOTES
    });
    check.mockResolvedValue(
      fakeUpdate(undefined, { last_breaking: pkg.version })
    );
    expect((await checkForAvailableUpdate())?.breaking).toBeUndefined();
  });

  it('returns the available update with versions', async () => {
    check.mockResolvedValue(fakeUpdate());
    const available = await checkForAvailableUpdate();
    expect(available?.version).toBe('2.0.0');
    expect(available?.currentVersion).toBeTruthy();
    expect(console.info).toHaveBeenCalledWith(
      `[updater] available: 2.0.0 (current ${available?.currentVersion})`
    );
  });
});

describe('installAvailableUpdate', () => {
  it('lets the coordinator close and restart every vault without worker relaunch', async () => {
    confirm.mockResolvedValueOnce(true);
    await installAvailableUpdate({
      update: fakeUpdate(),
      version: '2',
      currentVersion: '1',
      coordinated: true,
      coordinatedId: 'offer'
    });
    expect(installCoordinatedUpdate).toHaveBeenCalledWith('offer');
    expect(confirm).toHaveBeenCalledOnce();
    expect(listen).toHaveBeenCalledWith(
      'coordinator-update-progress',
      expect.any(Function)
    );
    expect(unlisten).toHaveBeenCalledOnce();
    expect(relaunch).not.toHaveBeenCalled();
  });

  it('removes the progress listener and reports coordinated install failures', async () => {
    confirm.mockResolvedValueOnce(true);
    installCoordinatedUpdate.mockRejectedValue(new Error('save failed'));
    await installAvailableUpdate({
      update: fakeUpdate(),
      version: '2',
      currentVersion: '1',
      coordinated: true,
      coordinatedId: 'offer'
    });
    expect(unlisten).toHaveBeenCalledOnce();
    expect(alert).toHaveBeenCalledOnce();
    expect(relaunch).not.toHaveBeenCalled();
  });
  const available = (
    downloadAndInstall = vi.fn().mockResolvedValue(undefined)
  ): AvailableUpdate => ({
    update: fakeUpdate(downloadAndInstall),
    version: '2.0.0',
    currentVersion: '1.0.0'
  });

  it('shows the warning and the upgrade notes for a breaking update', async () => {
    await installAvailableUpdate({
      ...available(),
      breaking: { upgradeNotes: NOTES }
    });
    expect(confirm).toHaveBeenCalledWith(
      expect.objectContaining({
        warning: 'updater.available.breaking',
        link: { label: 'updater.available.upgradeNotes', href: NOTES },
        confirmLabel: 'updater.install',
        cancelLabel: 'updater.later'
      })
    );
  });

  it('warns without a link when there are no upgrade notes', async () => {
    await installAvailableUpdate({
      ...available(),
      breaking: { upgradeNotes: null }
    });
    expect(confirm.mock.calls[0][0]).toMatchObject({
      warning: 'updater.available.breaking',
      link: undefined
    });
  });

  it('asks as before when the update breaks nothing', async () => {
    await installAvailableUpdate(available());
    expect(confirm.mock.calls[0][0]).toMatchObject({
      warning: undefined,
      link: undefined
    });
  });

  it('does nothing when the user declines the install', async () => {
    confirm.mockResolvedValue(false);
    const dl = vi.fn();
    await installAvailableUpdate(available(dl));
    expect(dl).not.toHaveBeenCalled();
  });

  it('drives the download progress events and offers a restart', async () => {
    // confirm: 1st = install? yes, 2nd = restart? no.
    confirm.mockResolvedValueOnce(true).mockResolvedValueOnce(false);
    const dl = vi.fn(async (cb: (e: unknown) => void) => {
      cb({ event: 'Started', data: { contentLength: 100 } });
      cb({ event: 'Progress', data: { chunkLength: 40 } });
      cb({ event: 'Finished', data: {} });
    });

    await installAvailableUpdate(available(dl));

    expect(dl).toHaveBeenCalledOnce();
    expect(console.info).toHaveBeenCalledWith(
      '[updater] downloading 100 bytes'
    );
    expect(console.info).toHaveBeenCalledWith(
      '[updater] download finished, installing'
    );
    expect(relaunch).not.toHaveBeenCalled();
  });

  it('relaunches when the user confirms the restart', async () => {
    confirm.mockResolvedValueOnce(true).mockResolvedValueOnce(true);
    await installAvailableUpdate(available());
    expect(relaunch).toHaveBeenCalledOnce();
  });

  it('points a manual install to the release page instead of installing', async () => {
    confirm.mockResolvedValue(true);
    const dl = vi.fn();
    await installAvailableUpdate({ ...available(dl), manual: 'deb' });
    expect(confirm.mock.calls[0][0]).toMatchObject({
      message: 'updater.manual.message updater.manual.deb',
      confirmLabel: 'updater.manual.open'
    });
    expect(openExternalUrl).toHaveBeenCalledWith(
      expect.stringContaining('/releases/latest')
    );
    expect(dl).not.toHaveBeenCalled();
  });

  it('alerts and bails when the install throws', async () => {
    confirm.mockResolvedValueOnce(true);
    const dl = vi.fn().mockRejectedValue(new Error('install failed'));
    await installAvailableUpdate(available(dl));
    expect(console.error).toHaveBeenCalledWith(
      '[updater] install failed',
      expect.any(Error)
    );
    expect(alert).toHaveBeenCalledOnce();
    expect(relaunch).not.toHaveBeenCalled();
  });
});

describe('checkForUpdatesInteractively', () => {
  it('warns about a breaking update', async () => {
    check.mockResolvedValue(
      fakeUpdate(undefined, { last_breaking: '999.0.0', upgrade_notes: NOTES })
    );
    await checkForUpdatesInteractively();
    expect(confirm.mock.calls[0][0]).toMatchObject({
      warning: 'updater.available.breaking'
    });
  });

  it('installs when an update is available', async () => {
    check.mockResolvedValue(fakeUpdate());
    confirm.mockResolvedValue(false); // decline install → no relaunch
    await checkForUpdatesInteractively();
    expect(confirm).toHaveBeenCalled();
  });

  it('is a no-op when up to date', async () => {
    check.mockResolvedValue(null);
    await checkForUpdatesInteractively();
    expect(confirm).not.toHaveBeenCalled();
  });
});
