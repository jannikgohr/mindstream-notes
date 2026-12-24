import { defineConfig, devices } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  outputDir: '../../.output/test-results/sqlite',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  use: {
    baseURL: 'http://localhost:1450',
    trace: 'retain-on-failure',
    // The PWA suite covers the service worker; here it would only cache.
    serviceWorkers: 'block',
    // Chromium reads non-ASCII file paths through the locale, and a shell may
    // not have one. Picked files with such names then read as empty.
    launchOptions: { env: { ...process.env, LC_ALL: 'C.UTF-8' } }
  },
  projects: [
    { name: 'chromium', use: { ...devices['Desktop Chrome'] } },
    { name: 'firefox', use: { ...devices['Desktop Firefox'] } },
    { name: 'webkit', use: { ...devices['Desktop Safari'] } }
  ],
  webServer: {
    command: 'pnpm build && pnpm preview --port 1450 --strictPort',
    url: 'http://localhost:1450/sqlite-proof/',
    reuseExistingServer: false,
    timeout: 240_000,
    env: {
      VITE_BROWSER_MOCKS: '0',
      VITE_BROWSER_TEST_VAULT: '',
      MINDSTREAM_WEB_CSP: '1'
    }
  }
});
