import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  vi,
  type MockInstance
} from 'vitest';

const { isTauri, invokeTauri, open } = vi.hoisted(() => ({
  isTauri: vi.fn<() => boolean>(),
  invokeTauri: vi.fn(),
  open: vi.fn<(url: string) => Promise<void>>()
}));

vi.mock('./core', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./core')>()),
  isTauri,
  invokeTauri
}));
vi.mock('@tauri-apps/plugin-shell', () => ({ open }));

import { openExternalUrl } from './external-url';

let windowOpen: MockInstance<typeof window.open>;

beforeEach(() => {
  isTauri.mockReset().mockReturnValue(true);
  open.mockReset().mockResolvedValue(undefined);
  windowOpen = vi.spyOn(window, 'open').mockReturnValue(null);
});

afterEach(() => {
  windowOpen.mockRestore();
});

describe('openExternalUrl', () => {
  it('hands web, mail and phone links to the system', async () => {
    await openExternalUrl('https://example.com/a');
    await openExternalUrl('mailto:someone@example.com');
    await openExternalUrl('tel:123');
    expect(open.mock.calls).toEqual([
      ['https://example.com/a'],
      ['mailto:someone@example.com'],
      ['tel:123']
    ]);
  });

  it('ignores links that are not navigation', async () => {
    await openExternalUrl('javascript:alert(1)');
    await openExternalUrl('file:///etc/passwd');
    expect(open).not.toHaveBeenCalled();
    expect(windowOpen).not.toHaveBeenCalled();
  });

  it('opens links through an Android intent on Android', async () => {
    const agent = vi
      .spyOn(navigator, 'userAgent', 'get')
      .mockReturnValue(
        'Mozilla/5.0 (Linux; Android 15; wv) AppleWebKit/537.36'
      );
    await openExternalUrl('https://example.com/a');
    expect(invokeTauri).toHaveBeenCalledWith('open_external_url', {
      url: 'https://example.com/a'
    });
    expect(open).not.toHaveBeenCalled();
    agent.mockRestore();
  });

  it('opens a new tab outside the desktop app', async () => {
    isTauri.mockReturnValue(false);
    await openExternalUrl('https://example.com/');
    expect(open).not.toHaveBeenCalled();
    expect(windowOpen).toHaveBeenCalledWith(
      'https://example.com/',
      '_blank',
      'noopener,noreferrer'
    );
  });

  it('logs instead of throwing when the browser cannot be opened', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    open.mockRejectedValue(new Error('denied'));
    await expect(
      openExternalUrl('https://example.com/')
    ).resolves.toBeUndefined();
    expect(warn).toHaveBeenCalled();
    warn.mockRestore();
  });
});
