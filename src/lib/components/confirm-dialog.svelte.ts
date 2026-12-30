/**
 * Queue + imperative API for the themed `confirm()` dialog. Lives in a
 * standalone `.svelte.ts` file (not the component's <script module>)
 * because TypeScript's ambient `declare module '*.svelte'` shim only
 * exposes the default export — named exports from a `<script module>`
 * block work at runtime through Vite but show as missing to plain `tsc`
 * / IDE checks. Same pattern as button-variants.ts.
 *
 * Bonus: this file imports nothing from bits-ui, so non-component
 * callers (registry.svelte.ts) can static-import `confirm()` here
 * without dragging bits-ui's re-export chain into their static graph —
 * which was the reason the previous code reached for a dynamic import.
 */

import type { Problem } from '$lib/error-details';

export interface ConfirmOptions {
  title: string;
  message?: string;
  /** Shown below the message in the warning colour. */
  warning?: string;
  /** Opened in the system browser, below the message. */
  link?: { label: string; href: string };
  /** The error it tells of. Adds a button that copies the details. */
  problem?: Omit<Problem, 'message'>;
  confirmLabel?: string;
  cancelLabel?: string;
  /** Renders the confirm button with the destructive (red) variant. */
  destructive?: boolean;
  /**
   * Seconds to keep the confirm button disabled after the dialog opens,
   * with a live countdown in its label. A speed-bump for irreversible
   * actions (e.g. deleting a vault) so the user can't reflexively
   * confirm. Ignored for `infoOnly` dialogs.
   */
  confirmDelaySeconds?: number;
  /**
   * Info-only dialog: shows a single dismiss button instead of the
   * confirm/cancel pair. Use `alert()` rather than setting this flag
   * directly — it returns Promise<void> for caller convenience and
   * makes the intent obvious at the call site.
   */
  infoOnly?: boolean;
  /** No buttons, and nothing closes it but its caller. See `showBusy()`. */
  busy?: boolean;
}

export interface PendingConfirm extends ConfirmOptions {
  resolve: (ok: boolean) => void;
}

/**
 * Reactive queue consumed by `ConfirmDialog.svelte`. Module-level
 * `$state` means a single shared instance regardless of how many
 * `ConfirmDialog` mounts exist (in practice: exactly one, in the root
 * layout).
 */
export const confirmQueue = $state<{ items: PendingConfirm[] }>({
  items: []
});

/**
 * Pop the themed confirm dialog and await the user's decision. Concurrent
 * calls are queued in order — a second `confirm()` while one is open
 * waits for the user's first decision before showing.
 */
export function confirm(opts: ConfirmOptions): Promise<boolean> {
  return new Promise((resolve) => {
    confirmQueue.items = [...confirmQueue.items, { ...opts, resolve }];
  });
}

/**
 * Info-only popup with a single dismiss button. Equivalent to
 * `window.alert` but themed and queued like `confirm()`. Returns when
 * the user dismisses — the resolve value is ignored.
 *
 * Use this for "you're up to date", "something failed, no action you
 * can take" — anything where the user has no decision to make. Don't
 * use it to confirm destructive actions; that's `confirm()` with
 * `destructive: true`.
 */
export function alert(
  opts: Omit<ConfirmOptions, 'cancelLabel' | 'destructive' | 'infoOnly'>
): Promise<void> {
  return new Promise((resolve) => {
    confirmQueue.items = [
      ...confirmQueue.items,
      { ...opts, infoOnly: true, resolve: () => resolve() }
    ];
  });
}

/**
 * Keep the user from doing anything until the returned function is called.
 * The caller has to call it on every way out.
 */
export function showBusy(
  opts: Pick<ConfirmOptions, 'title' | 'message'>
): () => void {
  const resolve = () => {};
  confirmQueue.items = [
    ...confirmQueue.items,
    { ...opts, busy: true, resolve }
  ];
  return () => {
    confirmQueue.items = confirmQueue.items.filter(
      (item) => item.resolve !== resolve
    );
  };
}
