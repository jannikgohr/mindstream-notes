/** Every place that offers "Copy details", from its own trigger to the text
 *  on the clipboard. What `redact` takes out is tested in error-details. */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import type { ComponentProps } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const api = vi.hoisted(() => ({
  isTauri: vi.fn(() => true),
  openDataFolder: vi.fn(),
  openLogFolder: vi.fn(),
  trashCounts: vi.fn(),
  backupNow: vi.fn(),
  importBegin: vi.fn(),
  pickExportDir: vi.fn(),
  installSource: vi.fn(() => Promise.resolve('nsis'))
}));
const checkCoordinatedUpdate = vi.hoisted(() => vi.fn());

vi.mock('$lib/api', () => api);
vi.mock('$lib/platform', async (original) => ({
  ...(await original<typeof import('$lib/platform')>()),
  isMobile: () => false
}));
vi.mock('$lib/api/updater', async (original) => ({
  ...(await original<typeof import('$lib/api/updater')>()),
  checkCoordinatedUpdate
}));
vi.mock('$lib/stores/tree.svelte', () => ({
  tree: {
    notesById: {
      note_1: {
        title: '"2026" Divorce “plans” for https://n.example/Dear/judge/smith'
      }
    }
  }
}));

import ConfirmDialog from '$lib/components/ConfirmDialog.svelte';
import { confirmQueue } from '$lib/components/confirm-dialog.svelte';
import {
  explainSaveFailure,
  reportClosedUnsaved,
  reportSaveFailure
} from '$lib/notes/save-failures.svelte';
import GenericNotificationWidget from '$lib/notifications/GenericNotificationWidget.svelte';
import { notificationState } from '$lib/notifications/store.svelte';
import {
  reportServerIncompatible,
  reportServerUnreachable,
  reportSyncFailed
} from '$lib/notifications/sync-status';
import { DATA_ACTIONS } from '$lib/settings/actions/data';
import { setLanguage } from '$lib/settings/i18n.svelte';
import {
  checkForUpdatesInteractively,
  installAvailableUpdate,
  type AvailableUpdate
} from '$lib/updater';

// See FileExplorer.svelte.test.ts.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

const PRIVATE = [
  'hunter2',
  'tok3n',
  'K7Q2',
  's3ss10n',
  'Divorce',
  'plans',
  'Dear'
];
const cause = {
  code: 'io',
  message: [
    'E-MARK https://ann:hunter2@n.example/api?token=tok3n#K7Q2',
    'Authorization: Token s3ss10n',
    'recovery code K7Q2-ABCD-EFGH',
    'password=hunter2',
    'Export path escapes the archive: Family/Divorce plans.md',
    'invalid type: string "Dear judge, my "plans"", expected a map'
  ].join('\n')
};
const reject = () => Promise.reject(cause);
const LEAKY_URL = 'https://ann:hunter2@n.example/?token=tok3n#K7Q2';

const places: Record<string, () => unknown> = {
  'sync failed': () => {
    reportSyncFailed(cause);
    reportSyncFailed(cause);
  },
  'server unreachable': () => reportServerUnreachable(LEAKY_URL, cause.message),
  'server too old': () => reportServerIncompatible('server_protocol_too_old'),
  'server too new': () => reportServerIncompatible('server_protocol_too_new'),
  'note closed unsaved': () => reportClosedUnsaved('note_1', cause, reject),
  'note not saved': () => {
    reportSaveFailure('note_1', cause, reject);
    void explainSaveFailure('note_1');
  },
  'open data folder': () => {
    api.openDataFolder.mockImplementation(reject);
    void DATA_ACTIONS['open-data-folder']();
  },
  'open log folder': () => {
    api.openLogFolder.mockImplementation(reject);
    void DATA_ACTIONS['open-log-folder']();
  },
  'empty trash': () => {
    api.trashCounts.mockImplementation(reject);
    void DATA_ACTIONS['empty-trash']();
  },
  'back up': () => {
    api.backupNow.mockImplementation(reject);
    void DATA_ACTIONS['backup-now']();
  },
  'export the vault': () => {
    api.pickExportDir.mockImplementation(reject);
    void DATA_ACTIONS['export-vault']();
  },
  'restore a backup': () => {
    api.importBegin.mockImplementation(reject);
    void DATA_ACTIONS['restore-backup']();
  },
  'check for updates': () => {
    checkCoordinatedUpdate.mockImplementation(reject);
    void checkForUpdatesInteractively();
  },
  'install an update': () => {
    void installAvailableUpdate({
      update: { version: '9.0.0', downloadAndInstall: reject }
    } as unknown as AvailableUpdate);
    confirmQueue.items.shift()!.resolve(true);
  }
};

const writeText = vi.fn((_text: string) => Promise.resolve());

beforeEach(() => {
  notificationState.items = [];
  confirmQueue.items = [];
  writeText.mockClear();
  vi.spyOn(navigator.clipboard, 'writeText').mockImplementation(writeText);
  vi.spyOn(console, 'error').mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it.each(
  Object.entries(places).flatMap(([name, fail]) =>
    (['en', 'de'] as const).map((language) => ({ name, language, fail }))
  )
)('$name copies nothing private ($language)', async ({ language, fail }) => {
  await setLanguage(language);
  await fail();
  await vi.waitFor(() =>
    expect(
      notificationState.items.length + confirmQueue.items.length
    ).toBeGreaterThan(0)
  );
  const [notification] = notificationState.items;
  if (notification)
    render(GenericNotificationWidget, {
      notification: notification as ComponentProps<
        typeof GenericNotificationWidget
      >['notification']
    });
  else render(ConfirmDialog);

  await fireEvent.click(
    await screen.findByRole('button', {
      name: language === 'de' ? 'Details kopieren' : 'Copy details'
    })
  );

  await vi.waitFor(() => expect(writeText).toHaveBeenCalledOnce());
  const copied = writeText.mock.calls[0][0];
  for (const text of PRIVATE) expect(copied).not.toContain(text);
  expect(copied).toMatch(/E-MARK|server_protocol_too_/);
});
