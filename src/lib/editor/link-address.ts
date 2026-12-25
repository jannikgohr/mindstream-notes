/**
 * Which addresses in a note become links, and where a click on one goes.
 * Every place that turns a note's address into something clickable asks here.
 */
import { isTauri } from '$lib/api/core';
import { openExternalUrl } from '$lib/api/external-url';

/** The scheme of `address`, however it is hidden, or null without one. */
export function schemeOf(address: string): string | null {
  // Browsers skip tabs, line breaks and leading control characters.
  const read = address.replace(/[\s\p{C}]/gu, '');
  return /^([a-z][a-z\d+.-]*):/i.exec(read)?.[1].toLowerCase() ?? null;
}

/**
 * Whether `address` may be a link. A `javascript:`, `data:` or `vbscript:`
 * address holds the code or page itself. Any other scheme stays a link, also
 * one that the native apps do not open.
 */
export function isLinkAddress(address: string): boolean {
  return !['javascript', 'data', 'vbscript'].includes(schemeOf(address) ?? '');
}

/**
 * Where a click on `address` leads outside the app, or null when it stays.
 * Without a scheme the address is a page of the app itself, `about:`, `blob:`
 * and `file:` pages would take the app's place, and `mindstream:` links to
 * notes have their own click handling.
 */
export function outsideUrl(address: string): URL | null {
  let url: URL;
  try {
    url = new URL(address);
  } catch {
    return null;
  }
  const stays = ['about:', 'blob:', 'file:', 'mindstream:'];
  return isLinkAddress(address) && !stays.includes(url.protocol) ? url : null;
}

/**
 * Follow the links inside `host` without giving up the page the app runs in.
 * A web view would load the website in place of the app, so there the system
 * opens the links listed in `src-tauri/src/external_url.rs` and the rest do
 * nothing. A browser opens web links in a new tab, and asks before it starts
 * another app.
 *
 * `addressOf` names the address of a link element, or null to leave the click
 * alone.
 */
export function followLinks(
  host: HTMLElement,
  addressOf: (link: HTMLAnchorElement) => string | null = (link) =>
    link.getAttribute('href') ?? ''
): { destroy(): void } {
  const follow = (event: MouseEvent) => {
    if (event.type === 'auxclick' && event.button !== 1) return;
    const link =
      event.target instanceof Element ? event.target.closest('a') : null;
    const address = link && addressOf(link);
    if (!link || address === null) return;
    // Whatever holds the link has its own click, and the shell plugin's
    // listener on `body` would open the address a second time.
    event.stopPropagation();
    const url = outsideUrl(address);
    if (url && !isTauri() && /^https?:$/.test(url.protocol)) {
      link.href = url.href;
      link.target = '_blank';
      link.rel = 'noopener noreferrer';
      return;
    }
    event.preventDefault();
    if (!url) return;
    if (isTauri()) void openExternalUrl(url.href);
    // A new tab would stay empty once another app has the address.
    else location.assign(url.href);
  };
  host.addEventListener('click', follow, true);
  host.addEventListener('auxclick', follow, true);
  return {
    destroy() {
      host.removeEventListener('click', follow, true);
      host.removeEventListener('auxclick', follow, true);
    }
  };
}
