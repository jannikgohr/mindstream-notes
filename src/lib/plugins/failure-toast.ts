/**
 * Background failures raise no toasts, except the first one after a plugin
 * setting changed, so a mistyped URL or key is noticed without opening the
 * plugin's settings.
 */

import {
  pluginJobsCounts,
  pluginJobsFailures,
  type JobFailure
} from '$lib/api/plugin-jobs';
import { dismissToast, pushToast } from '$lib/components/toast.svelte';
import { tUi } from '$lib/settings/i18n.svelte';
import { openSettings } from '$lib/settings/store.svelte';
import { pluginById } from './registry.svelte';

/** By plugin, the failures listed when a setting last changed. */
const armed = new Map<string, Promise<Set<string>>>();

/** By plugin, the toast on screen. */
const shown = new Map<string, number>();

function takeDown(pluginId: string) {
  const toast = shown.get(pluginId);
  if (toast !== undefined) dismissToast(toast);
  shown.delete(pluginId);
}

/** A retried job keeps its id, so its failure time tells a new failure apart. */
const key = (failure: JobFailure) => `${failure.id}:${failure.failedAt}`;

/**
 * Reads the failures before the setting is saved, so a job that fails with
 * the new value counts as new. Returns the undo for a save that fails.
 */
export function armFailureToast(pluginId: string): () => void {
  takeDown(pluginId);
  const previous = armed.get(pluginId);
  let read: Promise<JobFailure[]>;
  try {
    read = pluginJobsFailures(pluginId);
  } catch {
    read = Promise.resolve([]);
  }
  const seen = read
    .then((list) => new Set(list.map(key)))
    .catch(() => new Set<string>());
  armed.set(pluginId, seen);
  return () => {
    if (armed.get(pluginId) !== seen) return;
    if (previous) armed.set(pluginId, previous);
    else armed.delete(pluginId);
  };
}

/** Shows a new failure, and takes the last one down once no job is left. */
export async function showNewFailure(pluginId: string): Promise<void> {
  if (shown.has(pluginId)) {
    const { queued, running, failed } = await pluginJobsCounts(pluginId);
    if (queued + running + failed === 0) takeDown(pluginId);
  }
  const seen = armed.get(pluginId);
  if (!seen) return;
  const before = await seen;
  const fresh = (await pluginJobsFailures(pluginId)).find(
    (failure) => !before.has(key(failure))
  );
  if (!fresh || armed.get(pluginId) !== seen) return;
  armed.delete(pluginId);
  const name = pluginById(pluginId)?.manifest.name ?? pluginId;
  const toast = pushToast(
    tUi('plugins.jobs.failedToast')
      .replace('{plugin}', name)
      .replace('{error}', fresh.error),
    {
      variant: 'error',
      durationMs: 0,
      action: {
        label: tUi('plugins.jobs.openSettings'),
        run: () => openSettings('plugins', pluginId)
      }
    }
  );
  shown.set(pluginId, toast);
}
