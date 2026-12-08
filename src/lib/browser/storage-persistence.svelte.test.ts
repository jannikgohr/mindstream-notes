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
    // The stubs resolve at once, so a request settles within one task.
    const settled = () => new Promise((resolve) => setTimeout(resolve));
    (await freshPage()).askToPersistAfterReload();
    await settled();
    expect(persist).not.toHaveBeenCalled();

    const reloaded = await freshPage();
    reloaded.askIfCarriedOverReload();
    await settled();
    expect(persist).toHaveBeenCalledOnce();
    reloaded.askIfCarriedOverReload();
    (await freshPage()).askIfCarriedOverReload();
    await settled();
    expect(persist).toHaveBeenCalledOnce();
  });
});
