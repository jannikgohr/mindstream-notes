/**
 * App-wide ephemeral toasts — the transient "it worked" / "it didn't"
 * confirmations that are too fleeting to belong in the persistent
 * notification center. A single `ToastHost` (mounted in LazyRootSingletons)
 * renders whatever is in `toasts.items`; anywhere else in the app calls
 * `pushToast` and forgets about it.
 *
 * Lives in a `.svelte.ts` because the queue is a `$state` rune the host reads
 * reactively. The auto-dismiss timer is owned here rather than in the host so a
 * toast's lifetime is independent of whether the host happens to be mounted at
 * the moment it fires.
 */

import { SIGN_AFTER_MS, SIGN_STAY_MS } from '$lib/wait-sign.svelte';

export type ToastVariant = 'success' | 'error' | 'info' | 'progress';

/** A single follow-up the toast offers, such as Undo. Running it dismisses
 *  the toast. */
export interface ToastAction {
  label: string;
  run: () => void;
}

export interface Toast {
  id: number;
  message: string;
  variant: ToastVariant;
  dismissible: boolean;
  action?: ToastAction;
  /** Adds a line for as long as it returns one. */
  detail?: () => string | null;
}

/** How long a toast stays up before auto-dismissing. */
export const TOAST_DURATION_MS = 4000;

export const toasts = $state<{ items: Toast[] }>({ items: [] });

let nextId = 0;

/**
 * Show a toast. Returns its id so a caller can dismiss it early. `durationMs` of
 * 0 keeps it up until dismissed manually (used for anything the user must
 * acknowledge); otherwise it auto-dismisses.
 */
export function pushToast(
  message: string,
  opts: {
    variant?: ToastVariant;
    durationMs?: number;
    dismissible?: boolean;
    action?: ToastAction;
    detail?: () => string | null;
  } = {}
): number {
  const id = ++nextId;
  toasts.items.push({
    id,
    message,
    variant: opts.variant ?? 'info',
    dismissible: opts.dismissible ?? true,
    action: opts.action,
    detail: opts.detail
  });

  const duration = opts.durationMs ?? TOAST_DURATION_MS;
  // Guard on `window` so a toast pushed during SSR/prerender doesn't schedule a
  // timer that never runs; the item simply isn't rendered server-side anyway.
  if (duration > 0 && typeof window !== 'undefined') {
    window.setTimeout(() => dismissToast(id), duration);
  }
  return id;
}

export function dismissToast(id: number): void {
  const index = toasts.items.findIndex((t) => t.id === id);
  if (index !== -1) toasts.items.splice(index, 1);
}

/** Update an operation's existing toast without adding another card. */
export function updateToast(id: number, message: string): void {
  const toast = toasts.items.find((entry) => entry.id === id);
  if (toast) toast.message = message;
}

/** Run something that can take a while, with a toast that says so if it does. */
export async function withProgressToast<T>(
  message: string,
  run: () => Promise<T>,
  detail?: () => string | null
): Promise<T> {
  let toast: number | null = null;
  let since = 0;
  const show = setTimeout(() => {
    toast = pushToast(message, {
      variant: 'progress',
      durationMs: 0,
      detail
    });
    since = performance.now();
  }, SIGN_AFTER_MS);
  try {
    return await run();
  } finally {
    clearTimeout(show);
    if (toast !== null) {
      const id = toast;
      const left = since + SIGN_STAY_MS - performance.now();
      setTimeout(() => dismissToast(id), Math.max(0, left));
    }
  }
}
