import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { vaultNamespace } from './namespace';
import { parseRequest } from './protocol';

const INDEX_KEY = 'mindstream:browser-vaults:v1';

/** Web Locks as one tab sees them; `held` stands for other tabs' locks too. */
function fakeLocks(held = new Set<string>()) {
  const queues = new Map<string, Promise<unknown>>();
  const clients = new Map<string, string>();
  return {
    held,
    /** Another client takes `name` until the returned function lets go. */
    holdAs(name: string, clientId: string): () => void {
      let release = () => {};
      const run = (queues.get(name) ?? Promise.resolve()).then(
        () =>
          new Promise<void>((resolve) => {
            held.add(name);
            clients.set(name, clientId);
            release = () => {
              held.delete(name);
              clients.delete(name);
              resolve();
            };
          })
      );
      queues.set(name, run);
      return () => release();
    },
    async request(
      name: string,
      ...rest: [unknown, unknown?]
    ): Promise<unknown> {
      const [options, callback] = (
        rest.length === 1 ? [{}, rest[0]] : rest
      ) as [
        { ifAvailable?: boolean; signal?: AbortSignal },
        (lock: unknown) => unknown
      ];
      if (options.ifAvailable && held.has(name)) return callback(null);
      const before = queues.get(name) ?? Promise.resolve();
      const { signal } = options;
      const waited = signal
        ? Promise.race([
            before,
            new Promise((_, reject) =>
              signal.addEventListener('abort', () => reject(signal.reason))
            )
          ])
        : before;
      const run = waited.then(async () => {
        held.add(name);
        try {
          return await callback({ name });
        } finally {
          held.delete(name);
        }
      });
      // An aborted request leaves the lock to whoever held it.
      queues.set(
        name,
        run.catch(() => before)
      );
      return run;
    },
    async query() {
      return {
        held: [...held].map((name) => ({ name, clientId: clients.get(name) }))
      };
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

describe('a tab that reloads while a vault lock is held', () => {
  const lock = vaultNamespace().lock;
  /** The picker's grace on the lock, which the test ends by hand. */
  let grace: AbortController;
  /** Settles once the picker has asked for the vault lock `count` times. */
  let asked: (count?: number) => Promise<void>;

  beforeEach(() => {
    sessionStorage.clear();
    setIndex({ last: 'default', vaults: [vault('default')] });
    vi.spyOn(AbortSignal, 'timeout').mockImplementation(
      () => (grace = new AbortController()).signal
    );
    const request = locks.request;
    let requests = 0;
    const waiting: { count: number; resolve: () => void }[] = [];
    asked = (count = 1) =>
      new Promise((resolve) => {
        waiting.push({ count, resolve });
        if (requests >= count) resolve();
      });
    vi.spyOn(locks, 'request').mockImplementation((name, ...rest) => {
      if (name === lock) {
        requests++;
        for (const wait of waiting) if (requests >= wait.count) wait.resolve();
      }
      return request(name, ...rest);
    });
  });
  afterEach(() => vi.restoreAllMocks());
  const graceEnds = () =>
    grace.abort(new DOMException('Timed out', 'TimeoutError'));

  it('waits for the worker it ended to let go of the vault', async () => {
    const release = locks.holdAs(lock, 'ended-worker');
    (await load()).vaults.rememberEndedWorker(lock, 'ended-worker');
    const reason = (await load()).vaults.browserPickerReason();
    await asked();
    // Past the grace, the ended worker still holds the vault.
    graceEnds();
    await asked(2);
    release();
    expect(await reason).toBeUndefined();
    expect(sessionStorage.length).toBe(0);
  });

  it('stops waiting when a live tab takes the vault from the ended worker', async () => {
    locks.holdAs(lock, 'ended-worker');
    (await load()).vaults.rememberEndedWorker(lock, 'ended-worker');
    vi.spyOn(locks, 'query').mockResolvedValueOnce({
      held: [{ name: lock, clientId: 'other-tab' }]
    });
    const reason = (await load()).vaults.browserPickerReason();
    await asked();
    graceEnds();
    expect(await reason).toEqual({ kind: 'otherTab', id: 'default' });
  });

  it('still shows the picker when another tab owns the vault', async () => {
    locks.holdAs(lock, 'other-tab');
    (await load()).vaults.rememberEndedWorker(lock, 'ended-worker');
    const reason = (await load()).vaults.browserPickerReason();
    await asked();
    graceEnds();
    expect(await reason).toEqual({ kind: 'otherTab', id: 'default' });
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
      [`${first.log}l1:0`]: '1',
      'notes-app:settings:v1:vault:default': '{}',
      'notes-app:browser-plugins-enabled:v1': '{}',
      'notes-app:settings:v1': '{}'
    };
    const forgotten = {
      [`${work.draft}n1`]: '1',
      [`${work.log}l1:0`]: '1',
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

  it('lists a vault again under the name it had', async () => {
    const { vaults, manage } = await load();
    const { createBrowserVault, renameBrowserVault } = await manage;
    const { id } = await createBrowserVault('Work');
    const work = await renameBrowserVault(id, 'Office');
    directories = [vaultNamespace().directory, dir(id)];
    // The list from before vaults kept their own names.
    const kept = `mindstream:vault-entry:v1:vault:${id}`;
    localStorage.removeItem(kept);
    await vaults.reconcileVaults();

    for (const damaged of [
      '{"last":',
      JSON.stringify({ last: id, vaults: [{ id }] })
    ]) {
      localStorage.setItem(INDEX_KEY, damaged);
      await vaults.reconcileVaults();
      expect(vaults.readVaultIndex().vaults).toContainEqual(work);
    }

    for (const unusable of ['not json', '{"name":" "}']) {
      localStorage.setItem(kept, unusable);
      localStorage.setItem(INDEX_KEY, '{"last":');
      await vaults.reconcileVaults();
      expect(vaults.readVaultIndex().vaults).toContainEqual(vault(id));
    }
  });

  it('loads again on the vault its link names once that is listed', async () => {
    localStorage.setItem(INDEX_KEY, '{"last":');
    directories = [vaultNamespace().directory, dir('work')];
    const { vaults } = await load('?vault=work');
    const reloaded = new Promise<void>((resolve) =>
      vi.spyOn(window.location, 'reload').mockImplementation(() => resolve())
    );
    expect(vaults.browserTabVaultId()).toBe('default');
    void vaults.browserPickerReason();
    await reloaded;
    expect((await load('?vault=work')).vaults.browserTabVaultId()).toBe('work');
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
