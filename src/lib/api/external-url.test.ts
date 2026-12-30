import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  vi,
  type MockInstance
} from 'vitest';

const { isTauri, invokeTauri } = vi.hoisted(() => ({
  isTauri: vi.fn<() => boolean>(),
  invokeTauri: vi.fn()
}));

vi.mock('./core', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./core')>()),
  isTauri,
  invokeTauri
}));

import { toasts } from '$lib/components/toast.svelte';
import { openExternalUrl } from './external-url';

let windowOpen: MockInstance<typeof window.open>;

beforeEach(() => {
  isTauri.mockReset().mockReturnValue(true);
  invokeTauri.mockReset().mockResolvedValue(undefined);
  windowOpen = vi.spyOn(window, 'open').mockReturnValue(null);
});

afterEach(() => {
  windowOpen.mockRestore();
});

describe('openExternalUrl', () => {
  it('leaves it to the native app which links the system opens', async () => {
    for (const url of ['https://example.com/a', 'zotero://select/items/1'])
      await openExternalUrl(url);
    expect(invokeTauri.mock.calls).toEqual([
      ['open_external_url', { url: 'https://example.com/a' }],
      ['open_external_url', { url: 'zotero://select/items/1' }]
    ]);
    expect(windowOpen).not.toHaveBeenCalled();
  });

  it('opens nothing but web, mail and phone links in a browser', async () => {
    isTauri.mockReturnValue(false);
    await openExternalUrl('javascript:alert(1)');
    await openExternalUrl('file:///etc/passwd');
    expect(windowOpen).not.toHaveBeenCalled();
  });

  it('opens a new tab outside the desktop app', async () => {
    isTauri.mockReturnValue(false);
    await openExternalUrl('https://example.com/');
    expect(invokeTauri).not.toHaveBeenCalled();
    expect(windowOpen).toHaveBeenCalledWith(
      'https://example.com/',
      '_blank',
      'noopener,noreferrer'
    );
  });

  it('names the link that nothing could open', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    invokeTauri.mockRejectedValue('No Activity found to handle Intent');
    await openExternalUrl('zotero://select/items/1');
    expect(toasts.items).toMatchObject([
      {
        variant: 'error',
        message:
          "Couldn't open the link “zotero://select/items/1”. This device may have no app for it."
      }
    ]);
    toasts.items.length = 0;
    warn.mockRestore();
  });
});
