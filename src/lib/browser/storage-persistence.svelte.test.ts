import { afterEach, describe, expect, it, vi } from 'vitest';

async function freshPage() {
  vi.resetModules();
  return import('./storage-persistence.svelte');
}

afterEach(() => {
  vi.unstubAllGlobals();
  sessionStorage.clear();
});

describe('keeping the vault after a restore', () => {
  it('asks once on the page the restore reloads into', async () => {
    const persist = vi.fn(async () => true);
    vi.stubGlobal('navigator', {
      ...navigator,
      storage: {
        persisted: async () => false,
        persist,
        estimate: async () => ({})
      }
    });
    (await freshPage()).askToPersistAfterReload();
    expect(persist).not.toHaveBeenCalled();

    const reloaded = await freshPage();
    reloaded.askIfCarriedOverReload();
    await vi.waitFor(() => expect(persist).toHaveBeenCalledOnce());
    reloaded.askIfCarriedOverReload();
    (await freshPage()).askIfCarriedOverReload();
    expect(persist).toHaveBeenCalledOnce();
  });
});
