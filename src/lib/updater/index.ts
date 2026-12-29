import { check } from '@tauri-apps/plugin-updater';
import {
  installSource,
  isTauri,
  latestRelease,
  type InstallSource
} from '$lib/api';
import { openExternalUrl } from '$lib/api/external-url';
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
  /** Set when the app can't install the update itself. */
  manual?: ManualSource;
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

const RELEASES_URL =
  'https://github.com/jannikgohr/mindstream-notes/releases/latest';
const PLAY_URL =
  'https://play.google.com/store/apps/details?id=com.jannikgohr.mindstream_notes';

/** Installs the updater plugin can replace in place. */
const SELF_UPDATING = ['appimage', 'msi', 'nsis', 'macos'] as const;
type SelfUpdating = (typeof SELF_UPDATING)[number];
type ManualSource = Exclude<InstallSource, SelfUpdating | 'google-play'>;

function selfUpdating(source: InstallSource): source is SelfUpdating {
  return (SELF_UPDATING as readonly string[]).includes(source);
}

async function alertUpToDate(): Promise<void> {
  await alert({
    title: tUi('updater.upToDate.title'),
    message: tUi('updater.upToDate.message').replace('{version}', pkg.version),
    confirmLabel: tUi('updater.dismiss')
  });
}

async function checkFailed(err: unknown, options: CheckOptions): Promise<null> {
  console.error('[updater] check failed', err);
  if (options.alertOnError)
    await alert({
      title: tUi('updater.checkFailed.title'),
      message: tUi('updater.checkFailed.message'),
      problem: { cause: err, at: Date.now() },
      confirmLabel: tUi('updater.dismiss')
    });
  return null;
}

function breakingNotice({ breaking }: AvailableUpdate) {
  return {
    warning: breaking && tUi('updater.available.breaking'),
    link: breaking?.upgradeNotes
      ? {
          label: tUi('updater.available.upgradeNotes'),
          href: breaking.upgradeNotes
        }
      : undefined
  };
}

async function checkManually(
  source: ManualSource,
  options: CheckOptions
): Promise<AvailableUpdate | null> {
  let release;
  try {
    release = await latestRelease();
  } catch (err) {
    return checkFailed(err, options);
  }
  if (
    !SEMVER_RE.test(release.version) ||
    compareVersions(release.version, pkg.version) <= 0
  ) {
    if (options.alertOnCurrent) await alertUpToDate();
    return null;
  }
  return {
    manual: source,
    version: release.version,
    currentVersion: pkg.version,
    breaking: breakingUpdate(pkg.version, {
      last_breaking: release.lastBreaking,
      upgrade_notes: release.upgradeNotes
    }),
    update: {
      version: release.version,
      downloadAndInstall: async () => {
        throw new Error(`a ${source} install can't update itself`);
      }
    }
  };
}

export async function checkForAvailableUpdate(
  options: CheckOptions = {}
): Promise<AvailableUpdate | null> {
  if (!isTauri()) return null;

  let source: InstallSource;
  try {
    source = await installSource();
  } catch (err) {
    console.error('[updater] install source unknown', err);
    source = 'unknown';
  }

  // Google Play installs its own updates and may roll a release out later
  // than GitHub publishes it, so we don't compare versions here.
  if (source === 'google-play') {
    if (options.alertOnUnsupported) {
      const open = await confirm({
        title: tUi('updater.googlePlay.title'),
        message: tUi('updater.googlePlay.message'),
        confirmLabel: tUi('updater.googlePlay.open'),
        cancelLabel: tUi('updater.dismiss')
      });
      if (open) await openExternalUrl(PLAY_URL);
    }
    return null;
  }
  // Only a binary the bundler did not package has no source: a development or
  // test build, which checks when asked and not at startup.
  if (source === 'unknown' && !options.force) return null;
  if (!selfUpdating(source)) return checkManually(source, options);

  let update: Update | null;
  try {
    const reply = await checkCoordinatedUpdate(options.force ?? false);
    if (reply.supervised) {
      if (!reply.available) {
        if (options.alertOnCurrent) await alertUpToDate();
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
    update = await check();
  } catch (err) {
    return checkFailed(err, options);
  }

  if (!update) {
    if (options.alertOnCurrent) await alertUpToDate();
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

async function offerManualUpdate(
  available: AvailableUpdate,
  source: ManualSource
): Promise<void> {
  const open = await confirm({
    title: tUi('updater.available.title'),
    message: [
      tUi('updater.manual.message')
        .replace('{from}', available.currentVersion)
        .replace('{to}', available.version),
      tUi(`updater.manual.${source}`)
    ].join(' '),
    ...breakingNotice(available),
    confirmLabel: tUi('updater.manual.open'),
    cancelLabel: tUi('updater.later')
  });
  if (open) await openExternalUrl(RELEASES_URL);
}

export async function installAvailableUpdate(
  available: AvailableUpdate
): Promise<void> {
  if (available.manual) return offerManualUpdate(available, available.manual);
  const installNow = await confirm({
    title: tUi('updater.available.title'),
    message: tUi('updater.available.message')
      .replace('{from}', available.currentVersion)
      .replace('{to}', available.version),
    ...breakingNotice(available),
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
      problem: { cause: err, at: Date.now() },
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
