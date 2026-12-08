import { createHash } from 'node:crypto';
import { readFileSync, readdirSync } from 'node:fs';
import { join, relative, sep } from 'node:path';

/** @param {string} dir @returns {string[]} */
function filesIn(dir) {
  try {
    return readdirSync(dir, { withFileTypes: true }).flatMap((entry) =>
      entry.isDirectory()
        ? filesIn(join(dir, entry.name))
        : [join(dir, entry.name)]
    );
  } catch {
    return [];
  }
}

/**
 * Tells the service worker what to cache beyond Kit's list, and how to tell a
 * file of this build from one of the next.
 *
 * Kit builds `$service-worker`'s `build` from Vite's client manifest, which
 * leaves out the Web Workers and their chunks: the storage worker and the
 * plugin components among them. The files in `static/`, the storage Wasm
 * included, keep their names from build to build, so their digests let an
 * install that overlaps a deploy notice the newer copies and fail. The list
 * goes into a file named after the build, so a service worker always reads
 * the one of its own version.
 * @returns {import('vite').Plugin}
 */
export function precacheFiles() {
  let ssr = false;
  let root = '';
  return {
    name: 'precache-files',
    apply: 'build',
    configResolved(config) {
      ssr = Boolean(config.build.ssr);
      root = config.root;
    },
    generateBundle(_, bundle) {
      if (ssr) return;
      const assets = join(root, 'static');
      this.emitFile({
        type: 'asset',
        fileName: `_app/immutable/precache.${process.env.VITE_APP_BUILD}.json`,
        source: JSON.stringify({
          workers: Object.keys(bundle).filter((file) =>
            file.startsWith('_app/immutable/workers/')
          ),
          digests: Object.fromEntries(
            filesIn(assets).map((file) => [
              relative(assets, file).split(sep).join('/'),
              createHash('sha256').update(readFileSync(file)).digest('hex')
            ])
          )
        })
      });
    }
  };
}
