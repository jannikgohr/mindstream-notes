/**
 * A browser gets an invite link from the server's join page, after the `#`
 * of its own address, which never reaches the server. It leaves the address
 * before the router starts, so no page state or history entry keeps the
 * link's secret.
 */
let captured: string | null = null;

export function captureJoinLink(): void {
  if (typeof window === 'undefined' || '__TAURI_INTERNALS__' in window) return;
  const link = new URLSearchParams(window.location.hash.slice(1)).get('join');
  if (link === null) return;
  captured = link;
  history.replaceState(
    history.state,
    '',
    window.location.pathname + window.location.search
  );
}

/** The link the address held, once. */
export function takeJoinLink(): string | null {
  const link = captured;
  captured = null;
  return link;
}

/** Put the link back in the address of a page that loads in this one's
 * place, which takes it out again the same way. */
export function carryJoinLink(url: URL): void {
  if (captured !== null)
    url.hash = new URLSearchParams({ join: captured }).toString();
}
