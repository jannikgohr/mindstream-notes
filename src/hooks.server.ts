import type { Handle } from '@sveltejs/kit';

const manifestLink = /\s*<link rel="manifest"[^>]*>/;

/** Runs only while prerendering: the build has no server. The Pages demo is
 * not an app to install, so its pages leave the manifest out. */
export const handle: Handle = ({ event, resolve }) =>
  import.meta.env.VITE_BROWSER_DEMO === '1'
    ? resolve(event, {
        transformPageChunk: ({ html }) => html.replace(manifestLink, '')
      })
    : resolve(event);
