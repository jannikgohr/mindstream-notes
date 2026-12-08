import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('./commands', () => ({ browserStorageEnabled: () => true }));
vi.mock('./demo', () => ({ isBrowserDemo: () => false }));

const { hostingServer } = await import('./server');

describe('the hosting server probe', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('asks again after the network or the server failed', async () => {
    const fetch = vi
      .fn()
      .mockRejectedValueOnce(new TypeError('Failed to fetch'))
      .mockResolvedValueOnce(new Response(null, { status: 503 }))
      .mockResolvedValue(
        new Response(
          JSON.stringify({ server: 'mindstream-server', signup: 'open' })
        )
      );
    vi.stubGlobal('fetch', fetch);
    expect(await hostingServer()).toBeNull();
    expect(await hostingServer()).toBeNull();
    expect(await hostingServer()).toMatchObject({ signup: 'open' });
    expect(await hostingServer()).toMatchObject({ signup: 'open' });
    expect(fetch).toHaveBeenCalledTimes(3);
  });
});
