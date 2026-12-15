/**
 * Plugin background jobs and recognized handwriting. Mirror of
 * `plugin_jobs.rs` and `handwriting.rs` in storage-core. The app runs jobs in
 * its backend, so the queue operations are called only by the browser host;
 * Background work, the Recognized text sheet and Settings → Search call the
 * rest in both.
 */

import type { RenderInkStroke } from '$lib/ink/render-png';
import {
  assertBoolean,
  assertRecord,
  assertString,
  assertVoid,
  invokeOrFallback,
  isTauri,
  TauriCommandName
} from './core';
import { emit, TauriEventName } from './events';

export interface NewJob {
  dedupeKey: string;
  payload: string;
  prepare: string;
  continuation: string;
  noteId?: string;
  pageId?: string;
}

export interface QueuedJobRow extends Required<
  Omit<NewJob, 'noteId' | 'pageId'>
> {
  id: number;
  pluginId: string;
  noteId: string | null;
  pageId: string | null;
  attempts: number;
}

export interface JobCounts {
  queued: number;
  running: number;
  failed: number;
}

export interface JobFailure {
  id: number;
  error: string;
  noteId: string | null;
  pageId: string | null;
  failedAt: number;
}

export interface SettingHeader {
  header: string;
  fromSetting: string;
  prefix: string;
}

export interface JobRequest {
  method: 'GET' | 'POST';
  url: string;
  contentType?: string | null;
  accept?: string | null;
  headers: SettingHeader[];
  body?: string | null;
  timeoutMs?: number | null;
}

/** `request::check`: nothing to send, a request to send, or why not. */
export type CheckedRequest =
  | { done: true }
  | { request: JobRequest; context: unknown }
  | { error: string };

export interface InkRecognized {
  text: string;
  signature: string;
  plugin: string;
}

export interface InkPageInfo {
  id: string;
  signature: string;
  hasStrokes: boolean;
  recognized: InkRecognized | null;
}

export interface InkSubject {
  noteId: string;
  editable: boolean;
  active: boolean;
  pages: InkPageInfo[];
  render: {
    pageId: string;
    signature: string;
    png: number[];
    strokes?: RenderInkStroke[];
  } | null;
}

export type WriteOutcome =
  | 'written'
  | 'stale'
  | 'not-active-recognizer'
  | 'read-only';

export type PageStatus = 'current' | 'outdated' | 'not-read' | 'blank';

export interface RecognizedPage {
  id: string;
  status: PageStatus;
  text: string | null;
}

export interface Removal {
  notes: number;
  readOnly: number;
}

const none = () => undefined;
const asVoid = (context: string) => (value: unknown) =>
  assertVoid(value, context);
const asNumber = (value: unknown, context: string) => {
  if (typeof value !== 'number') throw new Error(`${context} must be a number`);
  return value;
};

function counts(value: unknown): JobCounts {
  const r = assertRecord(value, 'plugin_jobs_counts response');
  return {
    queued: asNumber(r.queued, 'queued'),
    running: asNumber(r.running, 'running'),
    failed: asNumber(r.failed, 'failed')
  };
}

function failures(value: unknown): JobFailure[] {
  if (!Array.isArray(value))
    throw new Error('plugin_jobs_failures response must be an array');
  return value.map((item) => {
    const r = assertRecord(item, 'job failure');
    return {
      id: asNumber(r.id, 'id'),
      error: assertString(r.error, 'error'),
      noteId: (r.noteId as string | null) ?? null,
      pageId: (r.pageId as string | null) ?? null,
      failedAt: asNumber(r.failedAt, 'failedAt')
    };
  });
}

// ---- Background work, both hosts --------------------------------------

export function pluginJobsCounts(pluginId: string): Promise<JobCounts> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsCounts,
    { pluginId },
    () => ({ queued: 0, running: 0, failed: 0 }),
    counts
  );
}

export function pluginJobsFailures(pluginId: string): Promise<JobFailure[]> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsFailures,
    { pluginId },
    () => [],
    failures
  );
}

export function pluginJobsRetry(pluginId: string, id: number): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsRetry,
    { pluginId, id },
    none,
    asVoid('plugin_jobs_retry response')
  );
}

export function pluginJobsDismiss(pluginId: string, id: number): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsDismiss,
    { pluginId, id },
    none,
    asVoid('plugin_jobs_dismiss response')
  );
}

/** Drops queued and running jobs. The caller aborts the request in flight. */
export function pluginJobsCancelAll(pluginId: string): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsCancelAll,
    { pluginId },
    none,
    asVoid('plugin_jobs_cancel_all response')
  );
}

// ---- Recognized text, both hosts --------------------------------------

export function inkRecognizedText(noteId: string): Promise<RecognizedPage[]> {
  return invokeOrFallback(
    TauriCommandName.InkRecognizedText,
    { noteId },
    () => [],
    (value) => {
      if (!Array.isArray(value))
        throw new Error('ink_recognized_text response must be an array');
      return value as RecognizedPage[];
    }
  );
}

export async function inkRemoveRecognizedText(
  apply: boolean
): Promise<Removal> {
  const removal = await invokeOrFallback(
    TauriCommandName.InkRemoveRecognizedText,
    { apply },
    () => ({ notes: 0, readOnly: 0 }),
    (value) => {
      const r = assertRecord(value, 'ink_remove_recognized_text response');
      return {
        notes: asNumber(r.notes, 'notes'),
        readOnly: asNumber(r.readOnly, 'readOnly')
      };
    }
  );
  // The backend emits these itself.
  if (apply && !isTauri()) {
    await emit(TauriEventName.IndexStale, []);
    await emit(TauriEventName.PluginsChanged, null);
  }
  return removal;
}

export function inkActiveRecognizer(): Promise<string | null> {
  return invokeOrFallback(
    TauriCommandName.InkActiveRecognizer,
    {},
    () => null,
    (value) =>
      value === null ? null : assertString(value, 'ink_active_recognizer')
  );
}

export function inkSetActiveRecognizer(pluginId: string | null): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.InkSetActiveRecognizer,
    { pluginId },
    none,
    asVoid('ink_set_active_recognizer response')
  );
}

// ---- Browser host only -------------------------------------------------

export function pluginJobsQueue(
  pluginId: string,
  jobs: NewJob[]
): Promise<boolean> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsQueue,
    { pluginId, jobs },
    () => true,
    (value) => assertBoolean(value, 'plugin_jobs_queue response')
  );
}

export function pluginJobsReady(): Promise<string[]> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsReady,
    {},
    () => [],
    (value) => {
      if (!Array.isArray(value))
        throw new Error('plugin_jobs_ready response must be an array');
      return value.map((id) => assertString(id, 'plugin id'));
    }
  );
}

export function pluginJobsClaim(
  pluginId: string
): Promise<QueuedJobRow | null> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsClaim,
    { pluginId },
    () => null,
    (value) =>
      value === null
        ? null
        : (assertRecord(value, 'plugin_jobs_claim') as unknown as QueuedJobRow)
  );
}

export function pluginJobsIsRunning(id: number): Promise<boolean> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsIsRunning,
    { id },
    () => false,
    (value) => assertBoolean(value, 'plugin_jobs_is_running response')
  );
}

export function pluginJobsFinish(id: number): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsFinish,
    { id },
    none,
    asVoid('plugin_jobs_finish response')
  );
}

export function pluginJobsFail(id: number, error: string): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsFail,
    { id, error },
    none,
    asVoid('plugin_jobs_fail response')
  );
}

/** False when the job's retries are used up. */
export function pluginJobsRetryLater(id: number): Promise<boolean> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsRetryLater,
    { id },
    () => false,
    (value) => assertBoolean(value, 'plugin_jobs_retry_later response')
  );
}

export function pluginJobsRecover(): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsRecover,
    {},
    none,
    asVoid('plugin_jobs_recover response')
  );
}

export function pluginJobsRelease(id: number): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsRelease,
    { id },
    none,
    asVoid('plugin_jobs_release response')
  );
}

export function pluginJobsCheckRequest(
  output: unknown,
  destination: string | undefined
): Promise<CheckedRequest> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsCheckRequest,
    { output, destination },
    () => ({ error: 'jobs need the vault' }),
    (value) =>
      assertRecord(
        value,
        'plugin_jobs_check_request response'
      ) as CheckedRequest
  );
}

export function pluginJobsForget(pluginId: string): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.PluginJobsForget,
    { pluginId },
    none,
    asVoid('plugin_jobs_forget response')
  );
}

export function inkSubject(
  pluginId: string,
  noteId: string,
  render: string | undefined
): Promise<InkSubject | null> {
  return invokeOrFallback(
    TauriCommandName.InkSubject,
    { pluginId, noteId, render },
    () => null,
    (value) =>
      value === null
        ? null
        : (assertRecord(value, 'ink_subject response') as unknown as InkSubject)
  );
}

export function inkSetRecognizedText(
  pluginId: string,
  noteId: string,
  pageId: string,
  signature: string,
  text: string
): Promise<WriteOutcome> {
  return invokeOrFallback(
    TauriCommandName.InkSetRecognizedText,
    { pluginId, noteId, pageId, signature, text },
    () => 'stale' as const,
    (value) =>
      assertString(value, 'ink_set_recognized_text response') as WriteOutcome
  );
}

export function inkRecognizerEnabled(pluginId: string): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.InkRecognizerEnabled,
    { pluginId },
    none,
    asVoid('ink_recognizer_enabled response')
  );
}

export function inkRecognizerDisabled(
  pluginId: string,
  others: string[]
): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.InkRecognizerDisabled,
    { pluginId, others },
    none,
    asVoid('ink_recognizer_disabled response')
  );
}
