import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import license from 'rollup-plugin-license';

// generate.mjs reads it from here.
const BUNDLED_PACKAGES = '.output/notices/web-packages.json';

/** @type {Map<string, object>} */
const found = new Map();

/** @returns {import('vite').Plugin} */
function collect() {
  let ssr = false;
  const plugin = license({
    thirdParty: {
      includePrivate: true,
      multipleVersions: true,
      output: (dependencies) => {
        if (ssr) return;
        for (const d of dependencies) {
          found.set(`${d.name}@${d.version}`, {
            name: d.name,
            version: d.version,
            license: d.license,
            licenseText: d.licenseText,
            noticeText: d.noticeText,
            author: d.author?.text() ?? null
          });
        }
      }
    }
  });
  return {
    ...plugin,
    apply: 'build',
    configResolved(config) {
      ssr = Boolean(config.build.ssr);
    }
  };
}

/**
 * Records the npm packages a client build bundles, the Web Workers' included,
 * with their licence texts. The worker builds run inside the client build, so
 * the client's writeBundle sees them all. Dev servers and the SSR build skip
 * it.
 * @returns {{ client: import('vite').Plugin[], worker: () => import('vite').Plugin }}
 */
export function bundledPackages() {
  let ssr = false;
  let root = '';
  return {
    client: [
      collect(),
      {
        name: 'bundled-packages',
        apply: 'build',
        configResolved(config) {
          ssr = Boolean(config.build.ssr);
          root = config.root;
        },
        writeBundle() {
          if (ssr) return;
          const file = join(root, BUNDLED_PACKAGES);
          mkdirSync(dirname(file), { recursive: true });
          const packages = [...found]
            .sort(([a], [b]) => a.localeCompare(b))
            .map(([, entry]) => entry);
          const lockfile = readFileSync(join(root, 'pnpm-lock.yaml'));
          writeFileSync(
            file,
            JSON.stringify({
              lockfiles: {
                'pnpm-lock.yaml': createHash('sha256')
                  .update(lockfile)
                  .digest('hex')
              },
              packages
            })
          );
        }
      }
    ],
    worker: collect
  };
}
