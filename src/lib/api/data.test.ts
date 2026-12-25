import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  backupNow,
  importBegin,
  importCleanup,
  importMerge,
  importRestore,
  sweepTrashRetention
} from './data';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (command: string, args?: unknown) => invoke(command, args)
}));
const browser = vi.hoisted(() => ({
  enabled: false,
  backup: vi.fn(),
  download: vi.fn(),
  stage: vi.fn(),
  merge: vi.fn(),
  restore: vi.fn(),
  discard: vi.fn(),
  invoke: vi.fn()
}));
vi.mock('../browser/commands', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../browser/commands')>()),
  browserStorageEnabled: () => browser.enabled
}));
vi.mock('../browser/vault', () => ({
  backupBrowserVault: browser.backup,
  stageBrowserBackup: browser.stage,
  mergeBrowserBackup: browser.merge,
  restoreBrowserBackup: browser.restore,
  discardBrowserBackup: browser.discard,
  invokeBrowser: browser.invoke
}));
vi.mock('./file-export', () => ({ downloadBlob: browser.download }));
const preview = {
  token: 'test-token',
  backup_counts: { notes: 1, folders: 2, assets_bytes: 3 },
  current_counts: { notes: 0, folders: 0, assets_bytes: 0 },
  backup_app_version: '1',
  backup_created_at: '2026-10-13',
  same_account: false,
  backup_account: null,
  current_account: null
};
beforeEach(() => {
  invoke.mockReset();
  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
});
afterEach(() => {
  delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
});
describe('trash retention in a browser', () => {
  it('sweeps the vault, unless the trash is kept forever', async () => {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    browser.enabled = true;
    browser.invoke.mockResolvedValue(2);
    expect(await sweepTrashRetention(0, false)).toBe(0);
    expect(browser.invoke).not.toHaveBeenCalled();
    expect(await sweepTrashRetention(30, true)).toBe(2);
    expect(browser.invoke).toHaveBeenCalledWith('sweep_trash_retention', {
      days: 30,
      signedIn: true
    });
    browser.enabled = false;
  });
});
describe('browser backup', () => {
  beforeEach(() => {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    browser.enabled = true;
    for (const mock of [
      browser.backup,
      browser.download,
      browser.stage,
      browser.merge,
      browser.restore,
      browser.discard
    ])
      mock.mockReset();
  });
  afterEach(() => {
    browser.enabled = false;
    vi.restoreAllMocks();
  });

  const pick = (files: File[] | null) =>
    vi.spyOn(HTMLInputElement.prototype, 'click').mockImplementation(function (
      this: HTMLInputElement
    ) {
      if (!files) {
        this.dispatchEvent(new Event('cancel'));
        return;
      }
      Object.defineProperty(this, 'files', { value: files });
      this.dispatchEvent(new Event('change'));
    });

  it('stages the picked file and parses its preview', async () => {
    const file = new File(['zip'], 'backup.zip');
    pick([file]);
    browser.stage.mockResolvedValue(preview);
    expect(await importBegin()).toMatchObject({ token: 'test-token' });
    expect(browser.stage).toHaveBeenCalledWith(file);
  });

  it('stays quiet when the picker is cancelled', async () => {
    pick(null);
    expect(await importBegin()).toBeNull();
    expect(browser.stage).not.toHaveBeenCalled();
  });

  it('saves a copy for the user before replacing the vault', async () => {
    const order: string[] = [];
    browser.backup.mockImplementation(async () => {
      order.push('backup');
      return {
        archive: new Blob(['zip']),
        filename: 'mindstream-backup.zip',
        counts: { notes: 1, folders: 0, assets_bytes: 0 },
        accountPresent: false
      };
    });
    browser.download.mockImplementation(() => order.push('download'));
    browser.restore.mockImplementation(async () => {
      order.push('restore');
      return true;
    });
    const saved = vi.fn(async () => {
      order.push('confirmed');
      return true;
    });
    expect(await importRestore('test-token', false, false, saved)).toEqual({
      restart_required: false,
      sanitized: true
    });
    expect(order).toEqual(['backup', 'download', 'confirmed', 'restore']);
    expect(browser.restore).toHaveBeenCalledWith('test-token', false);
  });

  it('replaces nothing when the safety copy fails', async () => {
    browser.backup.mockRejectedValue(new Error('too large'));
    await expect(
      importRestore('test-token', false, false, async () => true)
    ).rejects.toThrow('too large');
    expect(browser.restore).not.toHaveBeenCalled();
  });

  it('keeps the vault when the user has not saved the safety copy', async () => {
    browser.backup.mockResolvedValue({
      archive: new Blob(['zip']),
      filename: 'safety.zip',
      counts: { notes: 1, folders: 0, assets_bytes: 0 },
      accountPresent: false
    });
    expect(
      await importRestore('test-token', false, false, async () => false)
    ).toBeNull();
    expect(browser.download).toHaveBeenCalledOnce();
    expect(browser.restore).not.toHaveBeenCalled();
  });

  it('requires a safety confirmation before starting a browser replacement', async () => {
    await expect(importRestore('test-token', false)).rejects.toThrow(
      'A saved safety backup must be confirmed'
    );
    expect(browser.backup).not.toHaveBeenCalled();
    expect(browser.restore).not.toHaveBeenCalled();
  });

  it('merges and discards through the vault', async () => {
    const report = {
      folders_added: 1,
      notes_added: 2,
      assets_added: 3,
      notes_orphaned: 0
    };
    browser.merge.mockResolvedValue(report);
    expect(await importMerge('test-token')).toEqual(report);
    await importCleanup('test-token');
    expect(browser.discard).toHaveBeenCalledWith('test-token');
  });

  it('leaves the vault alone in the in-memory fixture build', async () => {
    browser.enabled = false;
    expect(await importBegin()).toBeNull();
    await importCleanup('test-token');
    expect(await importMerge('test-token')).toMatchObject({ notes_added: 0 });
    expect(await importRestore('test-token', false)).toEqual({
      restart_required: false,
      sanitized: true
    });
    expect(browser.discard).not.toHaveBeenCalled();
    expect(browser.backup).not.toHaveBeenCalled();
    expect(browser.restore).not.toHaveBeenCalled();
  });

  it('downloads the archive and reports no path', async () => {
    const archive = new Blob(['zip']);
    const counts = { notes: 1, folders: 2, assets_bytes: 3 };
    browser.backup.mockResolvedValue({
      archive,
      filename: 'mindstream-backup.zip',
      counts,
      accountPresent: false
    });
    expect(await backupNow()).toEqual({
      destination: null,
      counts,
      account_present: false
    });
    expect(browser.download).toHaveBeenCalledWith(
      archive,
      'mindstream-backup.zip'
    );
  });

  it('downloads nothing when the backup fails', async () => {
    browser.backup.mockRejectedValue(new Error('too large'));
    await expect(backupNow()).rejects.toThrow('too large');
    expect(browser.download).not.toHaveBeenCalled();
  });

  it('stays quiet in the in-memory fixture build', async () => {
    browser.enabled = false;
    expect(await backupNow()).toBeNull();
    expect(browser.backup).not.toHaveBeenCalled();
  });
});

describe('backup portability bridge', () => {
  it('reads legacy previews without inventing portable content', async () => {
    invoke.mockResolvedValue(preview);
    expect(await importBegin()).toMatchObject({
      portable: false,
      plugin_packages: 0,
      plugin_data_bytes: 0
    });
  });
  it('reads portable preview counts and rejects malformed flags', async () => {
    invoke.mockResolvedValue({
      ...preview,
      portable: true,
      plugin_packages: 4,
      plugin_data_bytes: 123
    });
    expect(await importBegin()).toMatchObject({
      portable: true,
      plugin_packages: 4,
      plugin_data_bytes: 123
    });
    invoke.mockResolvedValue({ ...preview, portable: 'true' });
    await expect(importBegin()).rejects.toThrow();
  });
  it('keeps shared import opt-in and sends the explicit choice', async () => {
    invoke.mockResolvedValue({ restart_required: true, sanitized: true });
    await importRestore('token', false);
    expect(invoke).toHaveBeenLastCalledWith('import_restore', {
      token: 'token',
      sameAccount: false,
      includeDevice: false
    });
    await importRestore('token', false, true);
    expect(invoke).toHaveBeenLastCalledWith('import_restore', {
      token: 'token',
      sameAccount: false,
      includeDevice: true
    });
  });
});
