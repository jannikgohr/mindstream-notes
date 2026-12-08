/**
 * The sync server that hosts this page, if one does. A server serves the web
 * app at its own origin, so that is where the browser app signs in and syncs,
 * and there is no address to type. A copy of the app nobody hosts (the
 * GitHub Pages demo, `pnpm dev` without a backend) has none.
 */
import { browserStorageEnabled } from './commands';
import { isBrowserDemo } from './demo';

export interface HostingServer {
  /** The server's address, as the app's sessions name it. */
  url: string;
  /** "open", "invite" or "closed": who may create an account. */
  signup: string;
}

let probe: Promise<HostingServer | null> | undefined;

/** Whether a server may host this page. Saved sessions exist only where one
 *  may, whether or not it answers right now. */
export function pageMayBeHosted(): boolean {
  return (
    typeof window !== 'undefined' &&
    !('__TAURI_INTERNALS__' in window) &&
    browserStorageEnabled() &&
    !isBrowserDemo()
  );
}

export function hostingServer(): Promise<HostingServer | null> {
  if (!pageMayBeHosted()) return Promise.resolve(null);
  probe ??= ask(new URL('/', window.location.origin).href);
  return probe;
}

async function ask(url: string): Promise<HostingServer | null> {
  let response: Response;
  try {
    response = await fetch(new URL('api/v1/mindstream/info/', url));
  } catch {
    // Offline, most likely: ask again next time rather than for good.
    probe = undefined;
    return null;
  }
  if (response.status >= 500) {
    probe = undefined;
    return null;
  }
  try {
    if (!response.ok) return null;
    const info = (await response.json()) as Record<string, unknown> | null;
    if (info?.server !== 'mindstream-server') return null;
    return {
      url,
      signup: typeof info.signup === 'string' ? info.signup : 'closed'
    };
  } catch {
    return null;
  }
}
