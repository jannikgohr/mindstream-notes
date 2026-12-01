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

/** Resolves once the current failures are read. */
export function armFailureToast(pluginId: string): Promise<unknown> {
  // Never in the way of the settings write that armed it.
  const seen = Promise.resolve()
    .then(() => pluginJobsFailures(pluginId))
    .then((list) => new Set(list.map(key)))
    .catch(() => new Set<string>());
  armed.set(pluginId, seen);
  return seen;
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
