import { defineConfig, devices } from '@playwright/test';
import { fileURLToPath } from 'node:url';

// Each test serves the builds itself (static-server.ts), so it can deploy a
// second build or go offline. Linux WebKit has no OPFS, so the app can't open
// a vault there; see docs/internal/browser-support.md.
export default defineConfig({
  testDir: '.',
  outputDir: '../../.output/test-results/pwa',
  globalSetup: fileURLToPath(new URL('./build.ts', import.meta.url)),
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  timeout: 90_000,
  use: {
    trace: 'retain-on-failure',
    launchOptions: { env: { ...process.env, LC_ALL: 'C.UTF-8' } }
  },
  projects: [
    { name: 'chromium', use: { ...devices['Desktop Chrome'] } },
    { name: 'firefox', use: { ...devices['Desktop Firefox'] } }
  ]
});
