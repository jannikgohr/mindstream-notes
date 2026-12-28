/**
 * T4 — the collaboration matrix (docs/internal/e2e/flows.md, "two clients, shared
 * note") and flow 2.5. Two app instances (two profile dirs) signed into the
 * same test account, both open on the same note in a shared collection.
 *
 * Needs the backend stack up (`pnpm backend:test:up`) AND the two-client wdio
 * multiremote setup (`browserA` / `browserB`).
 */

import { expect } from '@wdio/globals';

import { provisionTwoAccounts } from '../../helpers/accounts.js';
import { backendUrl } from '../../helpers/backend.js';
import {
  clientHelpers,
  clickLastButtonText,
  loginClient,
  setBackgroundSync,
  syncClient,
  waitForClientsReady,
  type ClientHelpers
} from '../../helpers/harness.js';
import { invokeTauri } from '../../helpers/tauri.js';

declare const browserA: WebdriverIO.Browser;
declare const browserB: WebdriverIO.Browser;

declare global {
  interface Window {
    __mindstreamE2E?: {
      notePeerCount(noteId: string): number;
      setNoteCollabPaused(noteId: string, paused: boolean): Promise<void>;
    };
  }
}

interface NoteSummary {
  id: string;
  title: string;
}

interface VersionSummary {
  id: string;
  action: 'created' | 'edited' | 'reverted';
}

interface Version extends VersionSummary {
  body: string;
}

async function listNotes(client: WebdriverIO.Browser): Promise<NoteSummary[]> {
  return client.execute(async () => {
    const tauri = window as unknown as {
      __TAURI_INTERNALS__?: {
        invoke?: <R>(
          command: string,
          args?: Record<string, unknown>
        ) => Promise<R>;
      };
    };
    const invoke = tauri.__TAURI_INTERNALS__?.invoke;
    if (!invoke) throw new Error('Tauri invoke is not exposed in WebView');
    return invoke<NoteSummary[]>('list_notes', { includeTrashed: false });
  });
}

async function findNoteId(
  client: WebdriverIO.Browser,
  title: string
): Promise<string> {
  const notes = await listNotes(client);
  const note = notes.find((candidate) => candidate.title === title);
  if (!note) throw new Error(`note not found: ${title}`);
  return note.id;
}

async function notePeerCount(
  client: WebdriverIO.Browser,
  noteId: string
): Promise<number> {
  return client.execute((id: string) => {
    const e2e = window.__mindstreamE2E;
    if (!e2e) throw new Error('missing e2e diagnostics');
    return e2e.notePeerCount(id);
  }, noteId);
}

async function waitForPeer(client: WebdriverIO.Browser, noteId: string) {
  await client.waitUntil(
    async () => (await notePeerCount(client, noteId)) > 0,
    {
      timeout: 60_000,
      timeoutMsg: 'browserA did not observe browserB as a live peer'
    }
  );
}

async function waitForNoPeer(client: WebdriverIO.Browser, noteId: string) {
  await client.waitUntil(
    async () => (await notePeerCount(client, noteId)) === 0,
    {
      timeout: 60_000,
      timeoutMsg: 'client still observed a live peer after collab pause'
    }
  );
}

async function setNoteCollabPaused(
  client: WebdriverIO.Browser,
  noteId: string,
  paused: boolean
): Promise<void> {
  await client.execute(
    async (id: string, nextPaused: boolean) => {
      const e2e = window.__mindstreamE2E;
      if (!e2e) throw new Error('missing e2e diagnostics');
      await e2e.setNoteCollabPaused(id, nextPaused);
    },
    noteId,
    paused
  );
}

async function captureMarkdownVersion(
  client: WebdriverIO.Browser,
  noteId: string,
  markdown: string
): Promise<void> {
  await client.execute(
    async (id: string, snapshot: string) => {
      const tauri = window as unknown as {
        __TAURI_INTERNALS__?: {
          invoke?: <R>(
            command: string,
            args?: Record<string, unknown>
          ) => Promise<R>;
        };
      };
      const invoke = tauri.__TAURI_INTERNALS__?.invoke;
      if (!invoke) throw new Error('Tauri invoke is not exposed in WebView');
      await invoke('capture_note_version', {
        noteId: id,
        noteKind: 'markdown',
        action: 'edited',
        refVersionId: null,
        markdown: snapshot
      });
    },
    noteId,
    markdown
  );
}

async function noteVersions(
  client: WebdriverIO.Browser,
  noteId: string
): Promise<Version[]> {
  return client.execute(async (id: string) => {
    const tauri = window as unknown as {
      __TAURI_INTERNALS__?: {
        invoke?: <R>(
          command: string,
          args?: Record<string, unknown>
        ) => Promise<R>;
      };
    };
    const invoke = tauri.__TAURI_INTERNALS__?.invoke;
    if (!invoke) throw new Error('Tauri invoke is not exposed in WebView');
    const summaries = await invoke<VersionSummary[]>('list_note_versions', {
      noteId: id
    });
    const loaded: Version[] = [];
    for (const summary of summaries) {
      loaded.push(
        await invoke<Version>('load_note_version', { versionId: summary.id })
      );
    }
    return loaded;
  }, noteId);
}

async function restoreLabelForSnapshot(
  client: WebdriverIO.Browser,
  noteId: string,
  snapshot: string
): Promise<'Note created' | 'Edited'> {
  const versions = await noteVersions(client, noteId);
  const version = versions.find((candidate) => candidate.body === snapshot);
  if (!version) throw new Error('baseline history snapshot not found');
  return version.action === 'created' ? 'Note created' : 'Edited';
}

/** Wait until the client's open note has every text in `has`, none in `lacks`. */
async function waitForNoteText(
  client: WebdriverIO.Browser,
  has: string[],
  lacks: string[],
  timeoutMsg: string
): Promise<void> {
  await client.waitUntil(
    async () => {
      const text = await client.$('.ProseMirror').getText();
      return (
        has.every((part) => text.includes(part)) &&
        !lacks.some((part) => text.includes(part))
      );
    },
    { timeout: 60_000, timeoutMsg }
  );
}

async function prepareRestorableLiveMarkdownNote(
  A: ClientHelpers,
  B: ClientHelpers
): Promise<{
  baseText: string;
  changedText: string;
  restoreTargetLabel: 'Note created' | 'Edited';
  noteId: string;
}> {
  const title = `Collab restore ${Date.now()}`;
  const baseText = `Restore baseline ${Date.now()}`;
  const changedText = ` live change before restore ${Date.now()}`;

  await A.newRootNote(title);
  await A.click(title);
  await A.openDetailsPanel();
  const noteId = await findNoteId(browserA, title);
  await A.insertText(browserA.$('.ProseMirror'), baseText);
  await A.click('Refresh history');
  await captureMarkdownVersion(browserA, noteId, baseText);
  const restoreTargetLabel = await restoreLabelForSnapshot(
    browserA,
    noteId,
    baseText
  );

  await syncClient(browserA);
  await syncClient(browserB);

  await B.treeItem(title).waitForDisplayed({ timeout: 30_000 });
  await Promise.all([A.click(title), B.click(title)]);
  await expect(browserB.$('.ProseMirror')).toHaveText(
    expect.stringContaining(baseText)
  );
  await waitForPeer(browserA, noteId);

  await A.insertText(browserA.$('.ProseMirror'), changedText);
  await browserB.waitUntil(
    async () => {
      const text = await browserB.$('.ProseMirror').getText();
      return text.includes(changedText);
    },
    {
      timeout: 30_000,
      timeoutMsg: 'browserB did not receive the pre-restore live edit'
    }
  );

  return { baseText, changedText, restoreTargetLabel, noteId };
}

async function restoreFromHistoryTarget(
  A: ClientHelpers,
  restoreTargetLabel: string,
  options: { expectPrompt?: boolean } = {}
): Promise<void> {
  await A.click(restoreTargetLabel);
  await A.click('Restore this version');
  if (options.expectPrompt !== false) {
    await expect(A.byName('Restore while others are editing?')).toBeDisplayed();
    await clickLastButtonText(browserA, 'Restore');
  }
  // The comparison closes once the restore is recorded, which can be after B
  // has the text. Until then it takes the focus from anything behind it.
  await browserA
    .$('[role="dialog"]')
    .waitForExist({ reverse: true, timeout: 30_000 });
}

describe('T4 collaboration matrix', function () {
  let A: ClientHelpers;
  let B: ClientHelpers;
  let noteTitle: string;
  let baselineText: string;
  let noteId: string;

  before(async function () {
    await waitForClientsReady({ browserA, browserB });

    const server = backendUrl();
    const accounts = await provisionTwoAccounts(server);
    const sharedAccount = accounts.sender;

    await loginClient(browserA, {
      serverUrl: server,
      username: sharedAccount.username,
      password: sharedAccount.password
    });
    await loginClient(browserB, {
      serverUrl: server,
      username: sharedAccount.username,
      password: sharedAccount.password
    });

    A = clientHelpers(browserA);
    B = clientHelpers(browserB);

    noteTitle = `Collab ${Date.now()}`;
    baselineText = `Baseline synced body ${Date.now()}`;

    await A.newRootNote(noteTitle);
    await A.click(noteTitle);
    await A.insertText(browserA.$('.ProseMirror'), baselineText);

    await syncClient(browserA);
    await syncClient(browserB);

    await B.treeItem(noteTitle).waitForDisplayed({ timeout: 30_000 });
    noteId = await findNoteId(browserA, noteTitle);
    await Promise.all([A.click(noteTitle), B.click(noteTitle)]);
    await expect(browserB.$('.ProseMirror')).toHaveText(
      expect.stringContaining(baselineText)
    );
    await waitForPeer(browserA, noteId);
  });

  it('edit in A propagates to B', async function () {
    const liveText = ` live edit ${Date.now()}`;

    await A.insertText(browserA.$('.ProseMirror'), liveText);

    await browserB.waitUntil(
      async () => {
        const text = await browserB.$('.ProseMirror').getText();
        return text.includes(liveText);
      },
      {
        timeout: 30_000,
        timeoutMsg: 'browserB did not receive browserA live edit'
      }
    );
  });

  it('restore in A converges B on the restored content', async function () {
    const { baseText, changedText, restoreTargetLabel } =
      await prepareRestorableLiveMarkdownNote(A, B);
    await restoreFromHistoryTarget(A, restoreTargetLabel);

    await browserB.waitUntil(
      async () => {
        const text = await browserB.$('.ProseMirror').getText();
        return text.includes(baseText) && !text.includes(changedText);
      },
      {
        timeout: 30_000,
        timeoutMsg: 'browserB did not converge on restored content'
      }
    );
  });

  it('a paused peer keeps its concurrent edit through a restore (pins the limitation)', async function () {
    const { baseText, changedText, restoreTargetLabel, noteId } =
      await prepareRestorableLiveMarkdownNote(A, B);
    const concurrentText = ` concurrent offline edit ${Date.now()}`;

    await setNoteCollabPaused(browserB, noteId, true);
    await waitForNoPeer(browserA, noteId);
    // Pausing stops the live room only. A sync would hand A the edit within
    // seconds, and the restore would then remove it: see the next test.
    await setBackgroundSync(browserB, false);
    // One of its own may still be running. This one starts after it.
    await invokeTauri(browserB, 'sync_now');
    try {
      await B.insertText(browserB.$('.ProseMirror'), concurrentText);
      await expect(browserB.$('.ProseMirror')).toHaveText(
        expect.stringContaining(concurrentText)
      );

      await restoreFromHistoryTarget(A, restoreTargetLabel, {
        expectPrompt: false
      });
      await waitForNoteText(
        browserA,
        [baseText],
        [changedText],
        'browserA did not restore while B was paused'
      );
    } finally {
      await setBackgroundSync(browserB, true);
    }

    await setNoteCollabPaused(browserB, noteId, false);

    // The restored body wins over what the restorer could see, and the paused
    // peer's edit rides along as an orphan — the same shape freeform has. It
    // is NOT clobbered: a restore only deletes the range the restorer diffed,
    // and B's insert was never in it. Destroying it would mean silently losing
    // a collaborator's typing.
    //
    // This assertion used to expect the opposite, from when a restore replaced
    // the whole document; `minimalDocDiff` narrowed that (d4ed7c4) and the
    // expectation was never revisited, because this spec was marked pending.
    for (const client of [browserA, browserB]) {
      await waitForNoteText(
        client,
        [baseText, concurrentText],
        [changedText],
        'paused concurrent markdown edit did not converge on restore + orphan'
      );
    }

    // Convergence is already asserted above: the same content predicate holds
    // on *both* clients. Deliberately not comparing the two rendered texts
    // byte-for-byte — `.ProseMirror` text includes the remote caret's username
    // decoration and the trailing-node plugin's empty paragraph, so equality
    // there fails on presence artifacts rather than on document state.

    // Undo puts back the note from before the restore, which never had B's
    // edit. The history has to keep it.
    await clickLastButtonText(browserA, 'Undo');
    await waitForNoteText(
      browserA,
      [changedText],
      [concurrentText],
      'browserA did not undo the restore'
    );
    const bodies = (await noteVersions(browserA, noteId)).map((v) => v.body);
    expect(bodies.some((body) => body.includes(concurrentText))).toBe(true);
  });

  it('a restore keeps an edit that came by sync in the history', async function () {
    const { baseText, changedText, restoreTargetLabel, noteId } =
      await prepareRestorableLiveMarkdownNote(A, B);
    const syncedText = ` synced edit ${Date.now()}`;

    await setNoteCollabPaused(browserB, noteId, true);
    await waitForNoPeer(browserA, noteId);
    await B.insertText(browserB.$('.ProseMirror'), syncedText);
    await waitForNoteText(
      browserA,
      [changedText, syncedText],
      [],
      "browserA did not get browserB's edit by sync"
    );

    await restoreFromHistoryTarget(A, restoreTargetLabel, {
      expectPrompt: false
    });
    for (const client of [browserA, browserB]) {
      await waitForNoteText(
        client,
        [baseText],
        [changedText, syncedText],
        'the restore did not reach both clients by sync'
      );
    }
    // Only on A, which restored: B's own history is a known gap.
    const bodies = (await noteVersions(browserA, noteId)).map((v) => v.body);
    expect(bodies.some((body) => body.includes(syncedText))).toBe(true);

    await clickLastButtonText(browserA, 'Undo');
    for (const client of [browserA, browserB]) {
      await waitForNoteText(
        client,
        [baseText, changedText, syncedText],
        [],
        'undoing the restore did not bring the synced edit back'
      );
    }
    await setNoteCollabPaused(browserB, noteId, false);
  });

  it('undo of the restore in A converges B back', async function () {
    const { baseText, changedText, restoreTargetLabel } =
      await prepareRestorableLiveMarkdownNote(A, B);
    await restoreFromHistoryTarget(A, restoreTargetLabel);

    await browserB.waitUntil(
      async () => {
        const text = await browserB.$('.ProseMirror').getText();
        return text.includes(baseText) && !text.includes(changedText);
      },
      {
        timeout: 30_000,
        timeoutMsg: 'browserB did not converge before undoing the restore'
      }
    );

    await clickLastButtonText(browserA, 'Undo');

    await browserB.waitUntil(
      async () => {
        const text = await browserB.$('.ProseMirror').getText();
        return text.includes(changedText);
      },
      {
        timeout: 30_000,
        timeoutMsg: 'browserB did not converge after undoing the restore'
      }
    );
  });

  it('offline edits on both sides converge on reconnect', async function () {
    const title = `Collab offline ${Date.now()}`;
    const baseText = `Offline baseline ${Date.now()}`;
    const offlineAText = ` offline A ${Date.now()}`;
    const onlineBText = ` online B ${Date.now()}`;

    await A.newRootNote(title);
    await A.click(title);
    const offlineNoteId = await findNoteId(browserA, title);
    await A.insertText(browserA.$('.ProseMirror'), baseText);

    await syncClient(browserA);
    await syncClient(browserB);

    await B.treeItem(title).waitForDisplayed({ timeout: 30_000 });
    await Promise.all([A.click(title), B.click(title)]);
    await expect(browserB.$('.ProseMirror')).toHaveText(
      expect.stringContaining(baseText)
    );
    await waitForPeer(browserA, offlineNoteId);

    await setNoteCollabPaused(browserA, offlineNoteId, true);
    await waitForNoPeer(browserB, offlineNoteId);

    await A.insertText(browserA.$('.ProseMirror'), offlineAText);
    await B.insertText(browserB.$('.ProseMirror'), onlineBText);

    await expect(browserA.$('.ProseMirror')).toHaveText(
      expect.stringContaining(offlineAText)
    );
    await expect(browserB.$('.ProseMirror')).toHaveText(
      expect.stringContaining(onlineBText)
    );

    await setNoteCollabPaused(browserA, offlineNoteId, false);

    for (const client of [browserA, browserB]) {
      await client.waitUntil(
        async () => {
          const text = await client.$('.ProseMirror').getText();
          return (
            text.includes(baseText) &&
            text.includes(offlineAText) &&
            text.includes(onlineBText)
          );
        },
        {
          timeout: 60_000,
          timeoutMsg: 'offline edits did not converge after reconnect'
        }
      );
    }
  });
});
