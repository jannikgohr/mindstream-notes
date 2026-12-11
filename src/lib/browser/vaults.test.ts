import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { vaultNamespace } from './namespace';
import { parseRequest } from './protocol';

const INDEX_KEY = 'mindstream:browser-vaults:v1';

/** Web Locks as one tab sees them; `held` stands for other tabs' locks too. */
function fakeLocks(held = new Set<string>()) {
  const queues = new Map<string, Promise<unknown>>();
  return {
    held,
    async request(
      name: string,
      ...rest: [unknown, unknown?]
    ): Promise<unknown> {
      const [options, callback] = (
        rest.length === 1 ? [{}, rest[0]] : rest
      ) as [{ ifAvailable?: boolean }, (lock: unknown) => unknown];
      if (options.ifAvailable && held.has(name)) return callback(null);
      const before = queues.get(name) ?? Promise.resolve();
      const run = before.then(async () => {
        held.add(name);
        try {
          return await callback({ name });
        } finally {
          held.delete(name);
        }
      });
      queues.set(
        name,
        run.catch(() => {})
      );
      return run;
    },
    async query() {
      return { held: [...held].map((name) => ({ name })) };
    }
  };
}

function setIndex(index: unknown) {
  localStorage.setItem(INDEX_KEY, JSON.stringify(index));
}

const vault = (id: string, name = id) => ({ id, name, created_at: '' });

async function load(search = '') {
  vi.resetModules();
  window.history.replaceState(null, '', `/${search}`);
  // Deleting is a write, so the app runs it only once this tab's vault is open.
  const access = await import('$lib/storage/vault-access.svelte');
  access.resetVaultAccessForTests('ready');
  const vaults = await import('./vaults');
  return {
    vaults,
    // Pulls in the settings store, so only the tests that need it load it.
    get manage() {
      return import('./vault-manage');
    }
  };
}

let removed: string[];
/** The OPFS root's directories, and its files. */
let directories: string[];
let files: string[];
let locks: ReturnType<typeof fakeLocks>;

beforeEach(() => {
  vi.stubEnv('MODE', 'development');
  vi.stubEnv('VITE_BROWSER_DEMO', '0');
  vi.stubEnv('VITE_BROWSER_MOCKS', '0');
  vi.stubEnv('VITE_BROWSER_TEST_VAULT', '');
  removed = [];
  directories = [];
  files = [];
  locks = fakeLocks();
  vi.stubGlobal('navigator', {
    ...navigator,
    locks,
    storage: {
      getDirectory: async () => ({
        removeEntry: async (name: string) => {
          removed.push(name);
          directories = directories.filter((entry) => entry !== name);
        },
        async *values() {
          for (const name of directories) yield { kind: 'directory', name };
          for (const name of files) yield { kind: 'file', name };
        }
      })
    }
  });
  localStorage.clear();
});

afterEach(() => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  localStorage.clear();
});

describe('which vault a tab opens', () => {
  it('opens the first vault, unmoved, when the origin has no list yet', async () => {
    const { vaults } = await load();
    expect(vaults.browserTabVaultId()).toBe('default');
    expect(vaults.browserVaultTarget()).toEqual({});
    expect(vaultNamespace(vaults.browserVaultTarget()).directory).toBe(
      '.mindstream-browser-vault'
    );
  });

  it('opens the vault the URL names, else the last one used', async () => {
    setIndex({ last: 'work', vaults: [vault('default'), vault('work')] });
    expect((await load()).vaults.browserTabVaultId()).toBe('work');
    expect((await load('?vault=default')).vaults.browserTabVaultId()).toBe(
      'default'
    );
    // A deleted or made-up vault is never opened, which would create it.
    expect((await load('?vault=gone')).vaults.browserTabVaultId()).toBe('work');
  });

  it('opens the vaults a damaged list still names', async () => {
    setIndex({
      last: 'gone',
      vaults: [vault('default'), { id: '../x' }, { id: 'work', name: ' ' }]
    });
    expect((await load('?vault=work')).vaults.browserTabVaultId()).toBe('work');
    expect((await load()).vaults.browserTabVaultId()).toBe('default');
  });

  it('keeps a QA or demo build on its own vault', async () => {
    vi.stubEnv('VITE_BROWSER_TEST_VAULT', 'qa');
    setIndex({ last: 'work', vaults: [vault('default'), vault('work')] });
    const { vaults } = await load('?vault=work');
    expect(vaults.browserVaultsEnabled()).toBe(false);
    expect(vaults.browserVaultTarget()).toEqual({ testId: 'qa' });
  });
});

describe('vault storage names', () => {
  it('keeps each vault apart from the first vault and from test vaults', () => {
    const named = vaultNamespace({ vaultId: 'a1b2' });
    const first = vaultNamespace();
    const test = vaultNamespace('a1b2');
    for (const key of ['directory', 'lock', 'draft', 'archive'] as const) {
      expect(named[key]).not.toBe(first[key]);
      expect(named[key]).not.toBe(test[key]);
    }
    // Recovery scans keys by prefix, so no vault's keys may match another's.
    for (const key of ['draft', 'source', 'archive'] as const)
      expect(named[key].startsWith(first[key])).toBe(false);
    expect(() => vaultNamespace({ vaultId: '../x' })).toThrow();
  });

  it('opens one vault per worker, never a test and a named one at once', () => {
    expect(
      parseRequest({
        id: 1,
        method: 'open',
        args: { scope: 'vault', vaultId: 'a1b2' }
      })
    ).toMatchObject({ args: { vaultId: 'a1b2' } });
    for (const args of [
      { scope: 'vault', vaultId: '../x' },
      { scope: 'vault', vaultId: 'a1', testId: 'qa' }
    ])
      expect(() => parseRequest({ id: 1, method: 'open', args })).toThrow();
  });
});

describe('managing vaults', () => {
  it('creates vaults with their own colours and keeps the first one', async () => {
    const manage = await (await load()).manage;
    const work = await manage.createBrowserVault('  Work ');
    const home = await manage.createBrowserVault('Home');
    expect(work.name).toBe('Work');
    expect(work.id).toMatch(/^[0-9a-f-]{36}$/);
    const listed = manage.listBrowserVaults();
    expect(listed.active).toBe('default');
    expect(listed.profiles.map((entry) => entry.name)).toEqual([
      'Default',
      'Work',
      'Home'
    ]);
    expect(new Set(listed.profiles.map((entry) => entry.color)).size).toBe(3);
    await expect(manage.renameBrowserVault(home.id, ' ')).rejects.toThrow();
    expect((await manage.renameBrowserVault(home.id, 'House')).name).toBe(
      'House'
    );
  });

  it('deletes another vault with everything it kept, and nothing else', async () => {
    setIndex({ last: 'work', vaults: [vault('default'), vault('work')] });
    const manage = await (await load('?vault=default')).manage;
    const work = vaultNamespace({ vaultId: 'work' });
    const first = vaultNamespace();
    const kept = {
      [`${first.draft}n1`]: '1',
      'notes-app:settings:v1:vault:default': '{}',
      'notes-app:browser-plugins-enabled:v1': '{}',
      'notes-app:settings:v1': '{}'
    };
    const forgotten = {
      [`${work.draft}n1`]: '1',
      [`${work.source}n1`]: '1',
      [`${work.archive}n1`]: '1',
      'notes-app:settings:v1:vault:work': '{}',
      'notes-app:dock-layout:v1:vault:work': '{}',
      'notes-app:preferences:v1:vault:work': '{}',
      'notes-app:browser-plugins-enabled:v1:vault:work': '{}'
    };
    for (const [key, value] of Object.entries({ ...kept, ...forgotten }))
      localStorage.setItem(key, value);
    // Setup was left running in the vault being deleted.
    const setup = {
      version: 1,
      id: '00000000-0000-4000-8000-000000000000',
      status: 'inProgress',
      step: 'account',
      vaultId: 'work',
      freshInstall: false
    };
    localStorage.setItem('mindstream:onboarding:v1', JSON.stringify(setup));

    await manage.deleteBrowserVault('work');

    expect(removed).toEqual([work.directory]);
    for (const key of Object.keys(kept))
      expect(localStorage.getItem(key)).not.toBeNull();
    for (const key of Object.keys(forgotten))
      expect(localStorage.getItem(key)).toBeNull();
    // Another vault can start setup again.
    expect(
      JSON.parse(localStorage.getItem('mindstream:onboarding:v1')!)
    ).toEqual({ ...setup, vaultId: null });
    // New tabs open this tab's vault instead of the deleted one.
    expect(JSON.parse(localStorage.getItem(INDEX_KEY)!)).toEqual({
      last: 'default',
      vaults: [vault('default')]
    });
  });

  it('keeps a vault listed when its notes could not be removed', async () => {
    setIndex({ last: 'default', vaults: [vault('default'), vault('work')] });
    localStorage.setItem('notes-app:settings:v1:vault:work', '{}');
    const manage = await (await load()).manage;
    const root = await navigator.storage.getDirectory();
    root.removeEntry = async () => {
      throw new DOMException('busy', 'NoModificationAllowedError');
    };
    vi.spyOn(navigator.storage, 'getDirectory').mockResolvedValue(root);

    await expect(manage.deleteBrowserVault('work')).rejects.toThrow('busy');
    expect(manage.listBrowserVaults().profiles).toHaveLength(2);
    expect(localStorage.getItem('notes-app:settings:v1:vault:work')).toBe('{}');
  });

  it('refuses to delete a vault that is open, or the last one', async () => {
    setIndex({ last: 'default', vaults: [vault('default'), vault('work')] });
    const manage = await (await load()).manage;
    await expect(manage.deleteBrowserVault('default')).rejects.toThrow(
      /open in this tab/
    );
    locks.held.add(vaultNamespace({ vaultId: 'work' }).lock);
    expect((await manage.browserVaultWindowState()).vaults).toEqual([
      { vaultId: 'work', status: 'ready' }
    ]);
    await expect(manage.deleteBrowserVault('work')).rejects.toThrow(
      /another tab/
    );
    expect(removed).toEqual([]);
    expect(manage.listBrowserVaults().profiles).toHaveLength(2);

    setIndex({ last: 'work', vaults: [vault('work')] });
    await expect(manage.deleteBrowserVault('work')).rejects.toThrow(/last/);
  });
});

describe('bringing the list in line with storage', () => {
  const dir = (id: string) => vaultNamespace({ vaultId: id }).directory;

  it('keeps good entries, lists unlisted vaults and forgets what has neither', async () => {
    localStorage.setItem(
      INDEX_KEY,
      JSON.stringify({
        last: 'work',
        vaults: [vault('default', 'Default'), vault('work', 'Work'), 42]
      })
    );
    directories = [
      vaultNamespace().directory,
      dir('work'),
      dir('orphan'),
      vaultNamespace('qa').directory,
      '.mindstream-sqlite-proof'
    ];
    files = [dir('file')];
    const gone = vaultNamespace({ vaultId: 'gone' });
    const kept = {
      'notes-app:settings:v1:vault:work': '{}',
      'notes-app:settings:v1:vault:orphan': '{}',
      'notes-app:settings:v1:vault:default': '{}',
      'notes-app:settings:v1': '{}',
      // Drafts of live vaults, whatever their note ids end in.
      [`${vaultNamespace().draft}n:vault:gone`]: '1',
      [`${vaultNamespace({ vaultId: 'work' }).draft}n:vault:gone`]: '1',
      [`${vaultNamespace('qa').draft}n:vault:gone`]: '1'
    };
    const forgotten = {
      'notes-app:settings:v1:vault:gone': '{}',
      'notes-app:dock-layout:v1:vault:gone': '{}',
      [`${gone.draft}n1`]: '1'
    };
    for (const [key, value] of Object.entries({ ...kept, ...forgotten }))
      localStorage.setItem(key, value);

    const { vaults } = await load();
    await vaults.reconcileVaults();

    expect(JSON.parse(localStorage.getItem(INDEX_KEY)!)).toEqual({
      last: 'work',
      vaults: [
        vault('default', 'Default'),
        vault('work', 'Work'),
        vault('orphan')
      ]
    });
    for (const key of Object.keys(kept))
      expect(localStorage.getItem(key)).not.toBeNull();
    for (const key of Object.keys(forgotten))
      expect(localStorage.getItem(key)).toBeNull();
  });

  it('rebuilds an unreadable list from the vaults in storage', async () => {
    localStorage.setItem(INDEX_KEY, '{"last":');
    directories = [vaultNamespace().directory, dir('work')];
    localStorage.setItem('notes-app:settings:v1:vault:work', '{}');

    const { vaults } = await load();
    expect(vaults.browserTabVaultId()).toBe('default');
    await vaults.reconcileVaults();

    expect(JSON.parse(localStorage.getItem(INDEX_KEY)!)).toEqual({
      last: 'default',
      vaults: [vault('default', 'Default'), vault('work')]
    });
    expect(localStorage.getItem('notes-app:settings:v1:vault:work')).toBe('{}');
  });

  it('does not bring back a deleted first vault when the list is unreadable', async () => {
    localStorage.setItem(INDEX_KEY, 'not json');
    directories = [dir('work')];
    localStorage.setItem('notes-app:settings:v1:vault:default', '{}');
    await (await load()).vaults.reconcileVaults();
    expect(JSON.parse(localStorage.getItem(INDEX_KEY)!)).toEqual({
      last: 'work',
      vaults: [vault('work')]
    });
    expect(localStorage.getItem('notes-app:settings:v1:vault:default')).toBe(
      null
    );
  });

  it('leaves an origin without a list as it is', async () => {
    directories = [vaultNamespace().directory, dir('work')];
    localStorage.setItem('notes-app:settings:v1:vault:default', '{}');
    await (await load()).vaults.reconcileVaults();
    expect(localStorage.getItem(INDEX_KEY)).toBeNull();
    expect(localStorage.getItem('notes-app:settings:v1:vault:default')).toBe(
      '{}'
    );
  });

  it('lets a vault be created after the list was damaged', async () => {
    localStorage.setItem(INDEX_KEY, '{"last":"x","vaults":[]}');
    const manage = await (await load()).manage;
    await manage.createBrowserVault('New');
    expect(
      manage.listBrowserVaults().profiles.map((entry) => entry.name)
    ).toEqual(['Default', 'New']);
  });
});
