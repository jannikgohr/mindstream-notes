import { check } from '@tauri-apps/plugin-updater';
import { getPlatform } from '$lib/platform';
import { isAppImageInstall, isTauri } from '$lib/api';
import { alert, confirm } from '$lib/components/confirm-dialog.svelte';
import { tUi } from '$lib/settings/i18n.svelte';
import {
  beginDownload,
  endProgress,
  finishDownload,
  recordChunk
} from './progress.svelte';
import pkg from '../../../package.json';
import { compareVersions, SEMVER_RE } from '$lib/version';
import {
  checkCoordinatedUpdate,
  installCoordinatedUpdate,
  parseUpdateProgress
} from '$lib/api/updater';

type Update = NonNullable<Awaited<ReturnType<typeof check>>>;

async function relaunchApp() {
  const { relaunch } = await import('@tauri-apps/plugin-process');
  await relaunch();
}

export interface AvailableUpdate {
  update: Pick<Update, 'version' | 'downloadAndInstall'>;
  version: string;
  currentVersion: string;
  coordinated?: boolean;
  coordinatedId?: string;
  /** Set when older versions cannot read the data this update writes. */
  breaking?: { upgradeNotes: string | null };
}

function httpsLink(value: unknown): string | null {
  if (typeof value !== 'string') return null;
  try {
    const url = new URL(value);
    return url.protocol === 'https:' ? url.href : null;
  } catch {
    return null;
  }
}

/**
 * Whether updating from `current` crosses `last_breaking` in the release
 * manifest: the newest release whose data or server older versions cannot
 * use. See compatibility.json. A missing or malformed value means no.
 */
export function breakingUpdate(
  current: string,
  manifest: Record<string, unknown> | undefined
): AvailableUpdate['breaking'] {
  const lastBreaking = manifest?.last_breaking;
  if (
    typeof lastBreaking !== 'string' ||
    !SEMVER_RE.test(lastBreaking) ||
    !SEMVER_RE.test(current) ||
    compareVersions(current, lastBreaking) >= 0
  )
    return undefined;
  return { upgradeNotes: httpsLink(manifest?.upgrade_notes) };
}

interface CheckOptions {
  force?: boolean;
  alertOnError?: boolean;
  alertOnCurrent?: boolean;
  alertOnUnsupported?: boolean;
}

export async function checkForAvailableUpdate(
  options: CheckOptions = {}
): Promise<AvailableUpdate | null> {
  if (!isTauri()) return null;

  if (getPlatform() === 'linux' && !(await isAppImageInstall())) {
    if (options.alertOnUnsupported) {
      await alert({
        title: tUi('updater.unsupportedLinux.title'),
        message: tUi('updater.unsupportedLinux.message'),
        confirmLabel: tUi('updater.dismiss')
      });
    }
    return null;
  }

  let update: Update | null;
  try {
    if (getPlatform() !== 'android' && getPlatform() !== 'ios') {
      const reply = await checkCoordinatedUpdate(options.force ?? false);
      if (reply.supervised) {
        if (!reply.available) {
          if (options.alertOnCurrent)
            await alert({
              title: tUi('updater.upToDate.title'),
              message: tUi('updater.upToDate.message').replace(
                '{version}',
                pkg.version
              ),
              confirmLabel: tUi('updater.dismiss')
            });
          return null;
        }
        const offer = reply.available;
        return {
          coordinated: true,
          coordinatedId: offer.id,
          version: offer.version,
          currentVersion: offer.currentVersion,
          breaking: breakingUpdate(offer.currentVersion, {
            last_breaking: offer.lastBreaking,
            upgrade_notes: offer.upgradeNotes
          }),
          update: {
            version: offer.version,
            downloadAndInstall: async () => installCoordinatedUpdate(offer.id)
          }
        };
      }
    }
    update = await check();
  } catch (err) {
    console.error('[updater] check failed', err);
    if (options.alertOnError) {
      await alert({
        title: tUi('updater.checkFailed.title'),
        message: tUi('updater.checkFailed.message'),
        confirmLabel: tUi('updater.dismiss')
      });
    }
    return null;
  }

  if (!update) {
    if (options.alertOnCurrent) {
      await alert({
        title: tUi('updater.upToDate.title'),
        message: tUi('updater.upToDate.message').replace(
          '{version}',
          pkg.version
        ),
        confirmLabel: tUi('updater.dismiss')
      });
    }
    return null;
  }

  console.info(
    `[updater] available: ${update.version} (current ${pkg.version})`
  );

  return {
    update,
    version: update.version,
    currentVersion: pkg.version,
    breaking: breakingUpdate(pkg.version, update.rawJson)
  };
}

export async function installAvailableUpdate(
  available: AvailableUpdate
): Promise<void> {
  const installNow = await confirm({
    title: tUi('updater.available.title'),
    message: tUi('updater.available.message')
      .replace('{from}', available.currentVersion)
      .replace('{to}', available.version),
    warning: available.breaking && tUi('updater.available.breaking'),
    link: available.breaking?.upgradeNotes
      ? {
          label: tUi('updater.available.upgradeNotes'),
          href: available.breaking.upgradeNotes
        }
      : undefined,
    confirmLabel: tUi('updater.install'),
    cancelLabel: tUi('updater.later')
  });
  if (!installNow) return;

  try {
    if (available.coordinated && available.coordinatedId) {
      const { listen } = await import('@tauri-apps/api/event');
      let downloaded = 0;
      let total: number | null = null;
      beginDownload(0);
      const unlisten = await listen<unknown>(
        'coordinator-update-progress',
        ({ payload }) => {
          const progress = parseUpdateProgress(payload);
          if (progress.total !== total) {
            total = progress.total;
            beginDownload(total ?? 0);
            downloaded = 0;
          }
          recordChunk(Math.max(0, progress.downloaded - downloaded));
          downloaded = progress.downloaded;
          if (progress.finished) finishDownload();
        }
      );
      try {
        await installCoordinatedUpdate(available.coordinatedId);
      } finally {
        unlisten();
      }
      return;
    }
    await available.update.downloadAndInstall((event) => {
      switch (event.event) {
        case 'Started':
          beginDownload(event.data.contentLength ?? 0);
          console.info(
            `[updater] downloading ${event.data.contentLength ?? '?'} bytes`
          );
          break;
        case 'Progress':
          recordChunk(event.data.chunkLength);
          break;
        case 'Finished':
          finishDownload();
          console.info('[updater] download finished, installing');
          break;
      }
    });
  } catch (err) {
    console.error('[updater] install failed', err);
    await alert({
      title: tUi('updater.installFailed.title'),
      message: tUi('updater.installFailed.message'),
      confirmLabel: tUi('updater.dismiss')
    });
    return;
  } finally {
    endProgress();
  }

  const restartNow = await confirm({
    title: tUi('updater.ready.title'),
    message: tUi('updater.ready.message'),
    confirmLabel: tUi('updater.restart'),
    cancelLabel: tUi('updater.later')
  });
  if (restartNow) await relaunchApp();
}

export async function checkForUpdatesInteractively(): Promise<void> {
  const available = await checkForAvailableUpdate({
    force: true,
    alertOnCurrent: true,
    alertOnError: true,
    alertOnUnsupported: true
  });
  if (available) await installAvailableUpdate(available);
}
