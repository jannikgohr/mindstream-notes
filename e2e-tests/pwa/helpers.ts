import { expect, type Page } from '@playwright/test';

export function welcome(page: Page) {
  return page
    .getByRole('group', { name: 'File tree' })
    .getByRole('button', { name: 'Welcome', exact: true });
}

/** Opens the app and waits until its service worker controls the page. */
export async function bootControlled(page: Page, url: string): Promise<void> {
  await page.goto(url);
  await expect(welcome(page)).toBeVisible({ timeout: 30_000 });
  await page.evaluate(
    () =>
      navigator.serviceWorker.controller ??
      new Promise((resolve) =>
        navigator.serviceWorker.addEventListener('controllerchange', resolve, {
          once: true
        })
      )
  );
}

export function controllerVersion(page: Page): Promise<string> {
  return page.evaluate(
    () =>
      new Promise<string>((resolve) => {
        const channel = new MessageChannel();
        channel.port1.onmessage = (event) => resolve(event.data.version);
        navigator.serviceWorker.controller!.postMessage({ type: 'version' }, [
          channel.port2
        ]);
      })
  );
}

/** What switching to another tab or app does, as far as the page can tell. */
export async function hide(page: Page): Promise<void> {
  await page.evaluate(() => {
    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      get: () => 'hidden'
    });
    Object.defineProperty(document, 'hidden', {
      configurable: true,
      get: () => true
    });
    document.dispatchEvent(new Event('visibilitychange'));
  });
}

/** The manifest parses, names the app and its icons load. */
export async function expectManifest(page: Page): Promise<void> {
  const manifest = await page.evaluate(async () => {
    const link = document.querySelector<HTMLLinkElement>(
      'link[rel="manifest"]'
    )!;
    const response = await fetch(link.href);
    const body = await response.json();
    const icons = await Promise.all(
      body.icons.map(async (icon: { src: string; purpose: string }) => ({
        purpose: icon.purpose,
        status: (await fetch(new URL(icon.src, link.href))).status
      }))
    );
    return {
      name: body.name,
      display: body.display,
      start: new URL(body.start_url, link.href).href,
      icons
    };
  });
  expect(manifest).toMatchObject({
    name: 'Mindstream Notes',
    display: 'standalone',
    start: page.url().replace(/[?#].*$/, '')
  });
  expect(manifest.icons.map((icon) => icon.purpose).sort()).toEqual([
    'any',
    'any',
    'maskable',
    'maskable'
  ]);
  expect(manifest.icons.every((icon) => icon.status === 200)).toBe(true);
  if (page.context().browser()?.browserType().name() !== 'chromium') return;
  const cdp = await page.context().newCDPSession(page);
  expect(await cdp.send('Page.getInstallabilityErrors')).toEqual({
    installabilityErrors: []
  });
}
