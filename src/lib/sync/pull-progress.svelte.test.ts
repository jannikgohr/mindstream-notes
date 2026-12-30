import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Collection, NoteSummary } from '$lib/api';

let pullProgress: (typeof import('./pull-progress.svelte'))['pullProgress'];
let notesUnread: (typeof import('./pull-progress.svelte'))['notesUnread'];
let tree: (typeof import('$lib/stores/tree.svelte'))['tree'];
let authSession: (typeof import('$lib/api/auth.svelte'))['authSession'];

async function openWindow() {
  vi.resetModules();
  ({ pullProgress, notesUnread } = await import('./pull-progress.svelte'));
  ({ tree } = await import('$lib/stores/tree.svelte'));
  ({ authSession } = await import('$lib/api/auth.svelte'));
}
function loadTree(count: number) {
  tree.ready = true;
  tree.notesById = Object.fromEntries(
    Array.from({ length: count }, (_, index) => [
      `n${index}`,
      { id: `n${index}`, trashed: false } as NoteSummary
    ])
  );
  tree.loads++;
}
function signIn() {
  authSession.current = { username: 'ann', server_url: 'https://a.test/' };
  pullProgress.scheduled = true;
}

beforeEach(async () => {
  sessionStorage.clear();
  await openWindow();
});

describe('an empty vault', () => {
  it('waits for the first sync before it is called empty', () => {
    loadTree(0);
    signIn();
    expect(pullProgress.coming).toBe(true);
    expect(notesUnread()).toContain('Getting your notes');

    pullProgress.running(true);
    pullProgress.completed(false);
    pullProgress.running(false);
    expect(pullProgress.coming).toBe(false);
    expect(notesUnread()).toBeNull();
  });

  it('says that the first sync failed', () => {
    loadTree(0);
    signIn();
    pullProgress.running(true);
    pullProgress.running(false);
    expect(pullProgress.coming).toBe(false);
    expect(notesUnread()).toContain("Couldn't get");

    pullProgress.running(true);
    expect(pullProgress.awaited).toBe(true);
    expect(notesUnread()).toContain('Getting your notes');
    pullProgress.completed(false);
    pullProgress.running(false);
    expect(notesUnread()).toBeNull();
  });

  it('tells of a vault that cannot be read before anything else', () => {
    loadTree(0);
    signIn();
    tree.error = 'disk I/O error';
    expect(notesUnread()).toContain('disk I/O error');
  });

  it('says that a joined folder did not come, beside notes that did', () => {
    loadTree(3);
    signIn();
    pullProgress.running(true);
    pullProgress.completed(false);
    pullProgress.running(false);
    pullProgress.expect();
    pullProgress.running(true);
    pullProgress.running(false);
    expect(notesUnread()).toContain("Couldn't get");
  });

  it.each([true, false])(
    'waits for the sync after the one that ran when a folder was joined, went through: %s',
    (through) => {
      loadTree(3);
      signIn();
      pullProgress.running(true);
      pullProgress.expect();
      if (through) pullProgress.completed(false);
      pullProgress.running(false);
      expect(pullProgress.failed).toBe(false);
      expect(pullProgress.awaited).toBe(true);

      pullProgress.running(true);
      expect(pullProgress.awaited).toBe(true);
      pullProgress.completed(false);
      pullProgress.running(false);
      expect(pullProgress.awaited).toBe(false);
      expect(notesUnread()).toBeNull();
    }
  );

  it('counts the second of two syncs that overlap when a folder is joined', () => {
    loadTree(3);
    signIn();
    pullProgress.running(true);
    pullProgress.expect();
    pullProgress.completed(false);
    expect(pullProgress.awaited).toBe(true);
    pullProgress.completed(false);
    expect(pullProgress.awaited).toBe(false);
    pullProgress.running(false);
    expect(notesUnread()).toBeNull();
  });

  it('is not called empty before it is known who is signed in', () => {
    loadTree(0);
    pullProgress.scheduled = null;
    expect(notesUnread()).toContain('Loading');
  });

  it('counts as empty when what it has is in a folder in the trash', () => {
    tree.collectionsById = {
      f: { id: 'f', trashed: true, parent_collection_id: null } as Collection
    };
    loadTree(1);
    tree.notesById = {
      n0: { ...tree.notesById.n0, parent_collection_id: 'f' }
    };
    signIn();
    expect(pullProgress.awaited).toBe(true);
  });

  it('has failed when the sync started before this window listened', () => {
    loadTree(0);
    signIn();
    pullProgress.running(false);
    expect(pullProgress.failed).toBe(true);
  });

  it('knows nothing of the account that was signed in before', () => {
    loadTree(3);
    signIn();
    pullProgress.expect();
    pullProgress.running(true);
    pullProgress.running(false);
    expect(pullProgress.failed).toBe(true);
    authSession.current = null;
    pullProgress.scheduled = false;
    expect(notesUnread()).toBeNull();

    // A new account, made without an invitation.
    signIn();
    pullProgress.expect(false);
    expect(notesUnread()).toBeNull();
    expect(sessionStorage).toHaveLength(0);
  });

  it('is empty at once without an account', () => {
    loadTree(0);
    expect(pullProgress.coming).toBe(false);
    expect(notesUnread()).toBeNull();
  });
});

describe('a pull', () => {
  it('counts what came and lasts until the tree shows it', () => {
    loadTree(3);
    signIn();
    pullProgress.running(true);
    expect(pullProgress.coming).toBe(false);
    pullProgress.brought();
    loadTree(20);
    expect(pullProgress.coming).toBe(true);
    expect(pullProgress.soFar).toBe(17);

    pullProgress.completed(true);
    pullProgress.running(false);
    expect(pullProgress.coming).toBe(true);
    loadTree(24);
    expect(pullProgress.coming).toBe(false);
  });

  it('lasts until the tree shows it when it all came at the end', () => {
    loadTree(0);
    signIn();
    pullProgress.running(true);
    pullProgress.completed(true);
    pullProgress.running(false);
    expect(notesUnread()).toContain('Getting your notes');
    loadTree(5);
    expect(notesUnread()).toBeNull();
  });

  it('that brings the first notes later ends the empty vault at once', () => {
    loadTree(0);
    signIn();
    pullProgress.running(true);
    pullProgress.completed(false);
    pullProgress.running(false);
    expect(notesUnread()).toBeNull();

    pullProgress.running(true);
    expect(notesUnread()).toBeNull();
    pullProgress.brought();
    expect(notesUnread()).toContain('Getting your notes');
  });

  it('is still expected after signing in reloaded the window', async () => {
    pullProgress.expect();
    await openWindow();
    loadTree(3);
    signIn();
    expect(pullProgress.awaited).toBe(true);
    // A view that has none of these three, such as the shared folders.
    expect(notesUnread()).toContain('Getting your notes');

    pullProgress.running(true);
    pullProgress.completed(false);
    pullProgress.running(false);
    expect(pullProgress.awaited).toBe(false);
    expect(sessionStorage).toHaveLength(0);
  });
});
