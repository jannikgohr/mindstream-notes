import { test as base, expect } from '@playwright/test';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

export const test = base.extend({
  context: async (
    {
      context,
      browserName,
      playwright,
      baseURL,
      userAgent,
      viewport,
      hasTouch,
      serviceWorkers
    },
    use
  ) => {
    if (browserName !== 'webkit') {
      await use(context);
      return;
    }
    // Playwright's WebKit on Linux has no OPFS API at all, so every test
    // here skips. Find that out before launching a persistent context: on
    // CI, about 3% of closes outlast the test timeout. An OPFS build still
    // shows the method here, though calling it fails while ephemeral.
    const probe = await context.newPage();
    await probe.goto('/favicon.ico');
    const opfs = await probe.evaluate(
      () => typeof navigator.storage?.getDirectory === 'function'
    );
    await probe.close();
    test.skip(!opfs, 'This WebKit build has no OPFS API');
    // WebKit disables OPFS in ephemeral contexts. Each test gets its own
    // persistent profile, including independent OPFS storage and Web Locks.
    const profile = await mkdtemp(join(tmpdir(), 'sqlite-proof-'));
    let persistent;
    try {
      persistent = await playwright.webkit.launchPersistentContext(profile, {
        baseURL,
        userAgent,
        viewport: viewport ?? { width: 1280, height: 720 },
        hasTouch,
        serviceWorkers
      });
      await use(persistent);
    } finally {
      await persistent?.close();
      await rm(profile, { recursive: true, force: true });
    }
  }
});

export { expect };
