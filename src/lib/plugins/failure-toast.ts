/**
 * Background failures raise no toasts, except the first one after a plugin
 * setting changed, so a mistyped URL or key is noticed without opening the
 * plugin's settings.
 */

import { pluginJobsFailures, type JobFailure } from '$lib/api/plugin-jobs';
import { pushToast } from '$lib/components/toast.svelte';
import { tUi } from '$lib/settings/i18n.svelte';
import { openSettings } from '$lib/settings/store.svelte';
import { pluginById } from './registry.svelte';

/** By plugin, the failures listed when a setting last changed. */
const armed = new Map<string, Promise<Set<string>>>();

/** A retried job keeps its id, so its failure time tells a new failure apart. */
const key = (failure: JobFailure) => `${failure.id}:${failure.failedAt}`;

/**
 * Reads the failures before the setting is saved, so a job that fails with
 * the new value counts as new. Returns the undo for a save that fails.
 */
export function armFailureToast(pluginId: string): () => void {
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

export async function showNewFailure(pluginId: string): Promise<void> {
  const seen = armed.get(pluginId);
  if (!seen) return;
  const before = await seen;
  const fresh = (await pluginJobsFailures(pluginId)).find(
    (failure) => !before.has(key(failure))
  );
  if (!fresh || armed.get(pluginId) !== seen) return;
  armed.delete(pluginId);
  const name = pluginById(pluginId)?.manifest.name ?? pluginId;
  pushToast(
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
}
