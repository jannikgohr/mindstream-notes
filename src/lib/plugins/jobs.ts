/**
 * Runs plugin background jobs in the browser. Mirror of the backend loop in
 * src-tauri/src/plugins/jobs.rs; the queue rules and the request check are
 * shared in storage-core. Only the tab that owns the vault can reach its
 * storage, so other tabs run nothing.
 */

import { isTauri } from '$lib/api/core';
import { emit, listen, TauriEventName } from '$lib/api/events';
import { showNewFailure } from './failure-toast';
import {
  inkSetRecognizedText,
  pluginJobsCheckRequest,
  pluginJobsClaim,
  pluginJobsFail,
  pluginJobsFinish,
  pluginJobsIsRunning,
  pluginJobsQueue,
  pluginJobsReady,
  pluginJobsRecover,
  pluginJobsRelease,
  pluginJobsRetryLater,
  type JobRequest,
  type QueuedJobRow
} from '$lib/api/plugin-jobs';
import { noteDataWrite } from '$lib/api/plugin-note-data';
import type { HostEffects } from './browser-host';
import { pluginById } from './registry.svelte';
import {
  browserPluginSettings,
  browserSettingValue,
  runBrowserExport,
  type CallSubject
} from './run-script';

/** `TICK` in jobs.rs. */
const TICK_MS = 1000;
/** `request::MAX_RESPONSE_BYTES` and `DEFAULT_TIMEOUT_MS`. */
const MAX_RESPONSE_BYTES = 1024 * 1024;
const DEFAULT_TIMEOUT_MS = 60_000;
export const QUEUE_FULL = 'queue-full';
/** A page cannot tell these causes apart, so one hint covers them. */
const BROWSER_HINT =
  'The browser could not reach the server. It must allow this page’s origin (CORS), and a page served over HTTPS cannot reach a plain HTTP server.';

/** `request::retryable_status`. */
export function retryableStatus(status: number): boolean {
  return status >= 500 || status === 408 || status === 429;
}

/**
 * Stores what a call asked for. Texts are written whatever happens to the
 * jobs; resolves false when the jobs did not fit in the queue.
 */
export async function applyEffects(
  pluginId: string,
  effects: HostEffects
): Promise<boolean> {
  const stale: string[] = [];
  for (const write of effects.texts) {
    const outcome = await inkSetRecognizedText(
      pluginId,
      write.noteId,
      write.pageId,
      write.signature,
      write.text
    );
    if (outcome === 'written') stale.push(write.noteId);
  }
  if (stale.length) await emit(TauriEventName.IndexStale, stale);
  // `write_note_data` in jobs.rs: one write per note, in the order made.
  const byNote = new Map<string, [string, string | null][]>();
  for (const { noteId, key, value } of effects.noteData ?? []) {
    const writes = byNote.get(noteId) ?? [];
    writes.push([key, value]);
    byNote.set(noteId, writes);
  }
  const written: string[] = [];
  try {
    for (const [noteId, writes] of byNote) {
      const outcome = await noteDataWrite(pluginId, noteId, writes);
      if (outcome === 'written') written.push(noteId);
      else
        console.debug(
          `[plugins] ${pluginId}: data for ${noteId} not stored: ${outcome}`
        );
    }
  } finally {
    if (written.length) await emit(TauriEventName.NoteDataChanged, written);
  }
  if (!effects.jobs.length) return true;
  const fit = await pluginJobsQueue(pluginId, effects.jobs);
  await emit(TauriEventName.PluginJobsChanged, pluginId);
  return fit;
}

const controllers = new Map<string, AbortController>();

/** Stops the request in flight, when a plugin is turned off or cancelled. */
export function abortPluginJobs(pluginId: string): void {
  controllers.get(pluginId)?.abort();
}

function stopped(pluginId: string): boolean {
  return !pluginById(pluginId)?.enabled;
}

export interface SendError {
  kind: 'timeout' | 'size' | 'transport';
  message: string;
}

export interface SendResponse {
  status: number;
  headers: Record<string, string>;
  body: string;
}

/**
 * Sends a checked request: no redirects, cookies or referrer, and a capped
 * response. Resolves `null` when `signal` aborted it.
 */
export async function send(
  request: JobRequest,
  headers: [string, string][],
  signal: AbortSignal
): Promise<
  { response: SendResponse } | { error: SendError } | { aborted: true }
> {
  let init: Headers;
  try {
    init = new Headers(headers);
    if (request.contentType) init.set('content-type', request.contentType);
    if (request.accept) init.set('accept', request.accept);
  } catch {
    // Some browsers put the value, which may be a key, in the message.
    throw new Error('a request header has a value that is not valid');
  }
  const timeout = request.timeoutMs ?? DEFAULT_TIMEOUT_MS;
  let response: Response;
  try {
    response = await fetch(request.url, {
      method: request.method,
      headers: init,
      body: request.body ?? undefined,
      redirect: 'manual',
      credentials: 'omit',
      cache: 'no-store',
      referrerPolicy: 'no-referrer',
      signal: AbortSignal.any([signal, AbortSignal.timeout(timeout)])
    });
  } catch (error) {
    if (signal.aborted) return { aborted: true };
    if (error instanceof DOMException && error.name === 'TimeoutError')
      return {
        error: {
          kind: 'timeout',
          message: `no response within ${Math.round(timeout / 1000)} s`
        }
      };
    return {
      error: {
        kind: 'transport',
        message: `${error instanceof Error ? error.message : String(error)}. ${BROWSER_HINT}`
      }
    };
  }
  if (response.type === 'opaqueredirect')
    return {
      error: {
        kind: 'transport',
        message: 'the server redirected, and redirects are not followed'
      }
    };
  const chunks: Uint8Array[] = [];
  let size = 0;
  const reader = response.body?.getReader();
  try {
    while (reader) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.length;
      if (size > MAX_RESPONSE_BYTES) {
        await reader.cancel();
        return {
          error: {
            kind: 'size',
            message: `the response is more than the ${MAX_RESPONSE_BYTES} bytes allowed`
          }
        };
      }
      chunks.push(value);
    }
  } catch (error) {
    if (signal.aborted) return { aborted: true };
    return {
      error: {
        kind: 'transport',
        message: error instanceof Error ? error.message : String(error)
      }
    };
  }
  const bytes = new Uint8Array(size);
  let at = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, at);
    at += chunk.length;
  }
  const out: Record<string, string> = {};
  let count = 0;
  for (const [name, value] of response.headers) {
    if (count++ >= 64) break;
    out[name] = value.slice(0, 1024);
  }
  return {
    response: {
      status: response.status,
      headers: out,
      body: new TextDecoder().decode(bytes)
    }
  };
}

/** `redact` in jobs.rs. */
export function redact(message: string, secrets: string[]): string {
  return secrets
    .filter(Boolean)
    .reduce((out, secret) => out.replaceAll(secret, '[redacted]'), message);
}

/** `fill_headers`: a setting that is not set leaves its header out. */
export function fillHeaders(
  request: JobRequest,
  setting: (key: string) => unknown
): [string, string][] {
  const out: [string, string][] = [];
  for (const header of request.headers) {
    const value = setting(header.fromSetting);
    if (typeof value === 'string' && value !== '')
      out.push([header.header, `${header.prefix ?? ''}${value}`]);
  }
  return out;
}

function subject(job: QueuedJobRow): CallSubject | undefined {
  return job.noteId
    ? { noteId: job.noteId, pageId: job.pageId ?? undefined }
    : undefined;
}

async function runJob(
  job: QueuedJobRow,
  signal: AbortSignal,
  secrets: string[]
): Promise<void> {
  const plugin = pluginById(job.pluginId);
  if (!plugin) throw new Error(`plugin ${job.pluginId} is not installed`);
  let payload: unknown = null;
  try {
    payload = JSON.parse(job.payload);
  } catch {
    // Checked when it was queued.
  }
  const prepared = await runBrowserExport(
    job.pluginId,
    job.prepare,
    { payload },
    subject(job)
  );
  if (!(await applyEffects(job.pluginId, prepared.effects)))
    throw new Error(QUEUE_FULL);
  const settings = browserPluginSettings(job.pluginId);
  const destinationKey = plugin.manifest.network?.destinations[0]?.setting;
  const destination = destinationKey ? settings[destinationKey] : undefined;
  const checked = await pluginJobsCheckRequest(
    prepared.output,
    typeof destination === 'string' ? destination : undefined
  );
  if ('error' in checked) throw new Error(checked.error);
  if ('done' in checked) {
    await pluginJobsFinish(job.id);
    return;
  }
  if (!plugin.granted.includes('network.settingOrigin'))
    throw new Error(
      'sending a request needs the network.settingOrigin permission'
    );
  const known = new Set(
    (plugin.manifest.contributes.settings ?? []).flatMap((section) =>
      section.settings.map((s) => s.id)
    )
  );
  for (const header of checked.request.headers)
    if (!known.has(header.fromSetting))
      throw new Error(
        `a header names '${header.fromSetting}', which is not a setting of this plugin`
      );
  // The check awaited the vault worker; the URL may have changed meanwhile.
  const current = destinationKey
    ? browserPluginSettings(job.pluginId)[destinationKey]
    : undefined;
  if (current !== destination) throw new Error('server URL changed');
  const secretKeys = new Set(
    (plugin.manifest.contributes.settings ?? []).flatMap((section) =>
      section.settings.filter((s) => s.type === 'secret').map((s) => s.id)
    )
  );
  const headers = fillHeaders(checked.request, (key) => {
    const value = browserSettingValue(job.pluginId, key);
    if (secretKeys.has(key) && typeof value === 'string') secrets.push(value);
    return value;
  });
  const sent = await send(checked.request, headers, signal);
  if ('aborted' in sent) return;
  const retryable =
    'response' in sent
      ? retryableStatus(sent.response.status)
      : sent.error.kind === 'transport' || sent.error.kind === 'timeout';
  // TODO: pass the error along, as `plugin_jobs::retry_later` should keep it.
  if (retryable && (await pluginJobsRetryLater(job.id))) return;
  if (!(await pluginJobsIsRunning(job.id))) return;
  const input: Record<string, unknown> = {
    payload,
    context: checked.context
  };
  if ('response' in sent) input.response = sent.response;
  else input.error = sent.error;
  const continued = await runBrowserExport(
    job.pluginId,
    job.continuation,
    input,
    subject(job)
  );
  // A job cancelled during its continuation leaves no trace.
  if (!(await pluginJobsIsRunning(job.id))) return;
  if (!(await applyEffects(job.pluginId, continued.effects)))
    throw new Error(QUEUE_FULL);
  await pluginJobsFinish(job.id);
}

/** One job of the plugin, from `prepare` to its continuation. */
export async function runNextJob(pluginId: string): Promise<void> {
  if (stopped(pluginId)) return;
  // Registered before the claim, so Cancel all or turning the plugin off
  // cannot fall between the two.
  const controller = new AbortController();
  controllers.set(pluginId, controller);
  const job = await pluginJobsClaim(pluginId).catch((error: unknown) => {
    controllers.delete(pluginId);
    throw error;
  });
  if (!job || controller.signal.aborted) {
    controllers.delete(pluginId);
    if (job) await pluginJobsRelease(job.id);
    return;
  }
  await emit(TauriEventName.PluginJobsChanged, pluginId);
  const secrets: string[] = [];
  try {
    await runJob(job, controller.signal, secrets);
  } catch (error) {
    if (stopped(pluginId)) {
      await pluginJobsRelease(job.id);
    } else {
      await pluginJobsFail(
        job.id,
        redact(error instanceof Error ? error.message : String(error), secrets)
      );
    }
  } finally {
    controllers.delete(pluginId);
  }
  await emit(TauriEventName.PluginJobsChanged, pluginId);
}

let started = false;

export function startPluginJobs(): void {
  if (started) return;
  started = true;
  void listen(TauriEventName.PluginJobsChanged, (pluginId) => {
    void showNewFailure(pluginId).catch((err) =>
      console.debug('[plugins] failures unreadable', err)
    );
  });
  if (isTauri()) return;
  const running = new Set<string>();
  let recovered = false;
  let ticking = false;
  setInterval(() => {
    if (ticking) return;
    ticking = true;
    (async () => {
      if (!recovered) {
        await pluginJobsRecover();
        recovered = true;
      }
      for (const pluginId of await pluginJobsReady()) {
        if (running.has(pluginId)) continue;
        running.add(pluginId);
        void runNextJob(pluginId)
          .catch((err) => console.debug('[plugins] jobs paused', err))
          .finally(() => running.delete(pluginId));
      }
    })()
      .catch((err) => console.debug('[plugins] jobs paused', err))
      .finally(() => (ticking = false));
  }, TICK_MS);
}
