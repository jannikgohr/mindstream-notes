<script lang="ts">
  /**
   * Host-owned "Background work" section: a plugin's queued, running and
   * failed jobs, each failure's error, and Retry, Dismiss and Cancel all.
   * Shown for a plugin that can send requests, or that has jobs.
   */
  import { onDestroy } from 'svelte';
  import { listen, TauriEventName } from '$lib/api/events';
  import {
    pluginJobsCancelAll,
    pluginJobsCounts,
    pluginJobsDismiss,
    pluginJobsFailures,
    pluginJobsRetry,
    type JobCounts,
    type JobFailure
  } from '$lib/api/plugin-jobs';
  import { toErrorMessage } from '$lib/api/errors';
  import { dateLocale } from '$lib/date-time';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { abortPluginJobs } from './jobs';
  import { pluginById } from './registry.svelte';

  let { pluginId }: { pluginId: string } = $props();

  let counts = $state<JobCounts>({ queued: 0, running: 0, failed: 0 });
  let failures = $state<JobFailure[]>([]);
  let error = $state<string | null>(null);

  const shown = $derived(
    pluginById(pluginId)?.manifest.network !== undefined ||
      counts.queued + counts.running + counts.failed > 0
  );

  async function refresh() {
    try {
      [counts, failures] = await Promise.all([
        pluginJobsCounts(pluginId),
        pluginJobsFailures(pluginId)
      ]);
      error = null;
    } catch (err) {
      error = toErrorMessage(err);
    }
  }

  async function act(task: () => Promise<void>) {
    try {
      await task();
    } catch (err) {
      error = toErrorMessage(err);
    }
    await refresh();
  }

  $effect(() => {
    void pluginId;
    void refresh();
  });

  const unlisten = listen(TauriEventName.PluginJobsChanged, (id) => {
    if (id === pluginId) void refresh();
  });
  onDestroy(() => void unlisten.then((stop) => stop()));
</script>

{#if shown}
  <div class="mt-5">
    <h3
      class="border-b border-border pb-1 text-xs font-semibold uppercase tracking-wide text-muted-foreground"
    >
      {tUi('plugins.jobs.title')}
    </h3>
    <div class="flex items-center justify-between gap-3 py-3">
      <p class="text-sm" data-testid="plugin-jobs-counts">
        {tUi('plugins.jobs.counts')
          .replace('{queued}', String(counts.queued))
          .replace('{running}', String(counts.running))
          .replace('{failed}', String(counts.failed))}
      </p>
      {#if counts.queued + counts.running > 0}
        <button
          type="button"
          class="shrink-0 rounded-md border border-border px-2.5 py-1 text-xs font-medium hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          onclick={() =>
            act(async () => {
              abortPluginJobs(pluginId);
              await pluginJobsCancelAll(pluginId);
            })}
        >
          {tUi('plugins.jobs.cancelAll')}
        </button>
      {/if}
    </div>
    {#if error}
      <p class="text-xs text-destructive">{error}</p>
    {/if}
    {#if failures.length > 0}
      <ul class="divide-y divide-border">
        {#each failures as failure (failure.id)}
          <li class="flex items-start justify-between gap-3 py-2">
            <div class="min-w-0">
              <p class="break-words text-xs text-destructive">
                {failure.error}
              </p>
              <p class="mt-0.5 text-[11px] text-muted-foreground">
                {new Date(failure.failedAt).toLocaleString(dateLocale())}
              </p>
            </div>
            <div class="flex shrink-0 gap-1.5">
              <button
                type="button"
                class="rounded-md border border-border px-2 py-0.5 text-xs hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                onclick={() => act(() => pluginJobsRetry(pluginId, failure.id))}
              >
                {tUi('plugins.jobs.retry')}
              </button>
              <button
                type="button"
                class="rounded-md border border-border px-2 py-0.5 text-xs hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                onclick={() =>
                  act(() => pluginJobsDismiss(pluginId, failure.id))}
              >
                {tUi('plugins.jobs.dismiss')}
              </button>
            </div>
          </li>
        {/each}
      </ul>
    {/if}
  </div>
{/if}
