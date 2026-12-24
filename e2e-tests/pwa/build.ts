import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, rmSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));
export const builds = {
  a: `${root}.output/pwa/a`,
  b: `${root}.output/pwa/b`,
  sub: `${root}.output/pwa/sub`
};
export const subpath = '/mindstream-notes';

/** Two builds of the same code with different ids, as two deploys would be,
 * and one under a subpath. `PWA_REUSE_BUILDS=1` keeps the last ones while
 * iterating on the tests. */
export default function buildAll() {
  if (
    process.env.PWA_REUSE_BUILDS === '1' &&
    Object.values(builds).every((dir) => existsSync(dir))
  )
    return;
  for (const [name, dir] of Object.entries(builds)) {
    const result = spawnSync(
      process.execPath,
      ['scripts/browser/run.mjs', 'normal', 'build', '--skip-wasm'],
      {
        cwd: root,
        stdio: 'inherit',
        env: {
          ...process.env,
          MINDSTREAM_WEB_CSP: '1',
          VITE_APP_BUILD: `${Date.now()}${name}`,
          BROWSER_BASE_PATH: name === 'sub' ? subpath : ''
        }
      }
    );
    if (result.status !== 0) throw new Error(`Build ${name} failed`);
    rmSync(dir, { recursive: true, force: true });
    cpSync(`${root}.output/build`, dir, { recursive: true });
  }
}
