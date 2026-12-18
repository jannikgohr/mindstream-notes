import { tUi } from '$lib/settings/i18n.svelte';

type UiKey = Parameters<typeof tUi>[0];

/** An installed web app runs in a window of its own, with no tabs. */
export function runsInstalled(): boolean {
  if (typeof window === 'undefined') return false;
  return (
    window.matchMedia?.('(display-mode: standalone)').matches === true ||
    // iOS Safari reports a Home Screen app only here.
    (navigator as Navigator & { standalone?: boolean }).standalone === true
  );
}

/** The `tab` text in a browser tab, the `window` text in an installed app. */
export function tTabOrWindow(tab: UiKey, window: UiKey): string {
  return tUi(runsInstalled() ? window : tab);
}
