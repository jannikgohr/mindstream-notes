import { defineConfig, devices } from '@playwright/test';

const port = process.env.BROWSER_SYNC_PORT ?? '18171';

export default defineConfig({
  testDir: '.',
  outputDir: '../../.output/test-results/browser-sync',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  // Signing in derives a key with Argon2 in the page, and a sync of a fresh
  // vault waits on the server several times.
  timeout: 120_000,
  use: {
    baseURL: `http://localhost:${port}`,
    trace: 'retain-on-failure',
    // The PWA suite covers the service worker; here it would only cache.
    serviceWorkers: 'block',
    launchOptions: { env: { ...process.env, LC_ALL: 'C.UTF-8' } }
  },
  projects: [
    { name: 'chromium', use: { ...devices['Desktop Chrome'] } },
    { name: 'firefox', use: { ...devices['Desktop Firefox'] } }
  ],
  webServer: {
    command: 'node e2e-tests/browser-sync/serve.mjs',
    cwd: '../..',
    url: `http://localhost:${port}/healthz`,
    reuseExistingServer: false,
    timeout: 60_000
  }
});
