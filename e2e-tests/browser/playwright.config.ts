import { defineConfig, devices } from '@playwright/test';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/**
 * Playwright drives the SvelteKit frontend in its **browser-fallback**
 * mode — when the app runs outside Tauri it serves a fully working SPA
 * backed by the in-memory mock store (src/lib/api/mock-store.ts), seeded
 * with the same Welcome / Personal / Work demo content the Rust side
 * inserts on first run. That makes the whole UI — tree, editor, search,
 * settings, trash — exercisable end to end without a Rust build.
 *
 * These tests cover the `.svelte` components that unit tests can't reach
 * (vitest coverage shows them at 0%), which is exactly where the unit
 * suite stops paying off.
 *
 * Port 1440 is deliberately not Vite's dev port (1420), so an e2e run
 * never fights a dev server the developer already has open.
 *
 * The web server builds the SPA and serves it with `vite preview` rather
 * than `vite dev`: prebuilt static assets load deterministically, so the
 * fully-parallel run doesn't stampede a cold dev server still compiling
 * modules on demand (which made the first wave of tests flake).
 */

if (
  process.env.NO_COLOR !== undefined &&
  process.env.FORCE_COLOR !== undefined
) {
  delete process.env.NO_COLOR;
}

const PORT = 1440;
const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, '../..');

export default defineConfig({
  testDir: './',
  outputDir: resolve(repoRoot, '.output/test-results/browser'),
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: process.env.CI ? 1 : undefined,
  reporter: process.env.CI
    ? [
        ['github'],
        [
          'html',
          {
            open: 'never',
            outputFolder: resolve(repoRoot, '.output/playwright-report/browser')
          }
        ]
      ]
    : 'list',
  expect: { timeout: 10_000 },
  use: {
    baseURL: `http://localhost:${PORT}`,
    trace: 'on-first-retry',
    // The PWA suite covers the service worker; here it would only cache.
    serviceWorkers: 'block'
  },
  projects: [
    {
      name: 'chromium',
      use: { ...devices['Desktop Chrome'] }
    },
    {
      name: 'webkit',
      testMatch: [
        'import-notes.spec.ts',
        'long-file-tree.spec.ts',
        'note-link-clipboard.spec.ts',
        'pdf-navigation.spec.ts'
      ],
      use: { ...devices['Desktop Safari'] }
    }
  ],
  webServer: {
    command: `pnpm build:fixtures && pnpm preview --port ${PORT} --strictPort`,
    url: `http://localhost:${PORT}`,
    // A reused preview can serve an older build and hide a regression locally.
    reuseExistingServer: false,
    timeout: 240_000,
    env: {
      VITE_BROWSER_MOCKS: '1',
      VITE_BROWSER_TEST_VAULT: '',
      // CI builds no Typst compiler here, so a local one must not count.
      MINDSTREAM_TYPST_COMPILER: 'off',
      FORCE_COLOR: '0',
      NODE_OPTIONS: '--max-old-space-size=4096'
    }
  }
});
