/**
 * T4 — sharing a folder, part two: docs/internal/e2e/flows.md §4.11, §4.12,
 * §4.15 and §4.16. Joining by an invite link, keys that changed, and changing
 * a member's access down to removal and the links left after it. Split from sharing.e2e.ts so the two run in
 * parallel; these flows make their own folders and need none of its state.
 * Accessible names are listed in sharing.e2e.ts.
 */

import { invokeTauri } from '../../helpers/tauri.js';
import { expect } from '@wdio/globals';

import { type TwoAccounts } from '../../helpers/accounts.js';
import { backendUrl } from '../../helpers/backend.js';
import {
  clientHelpers,
  syncClient,
  type ClientHelpers
} from '../../helpers/harness.js';
import {
  signInSenderAndRecipient,
  setSharePermission,
  submitShareInvite,
  expectSharedByMeBadge,
  selectTreeSource,
  clickDialogButton,
  answerConfirmation,
  closeSharingDialogs,
  openTreeBackgroundMenu,
  ShareLinkRow,
  MemberRow,
  UserKeyRow,
  refusalOf,
  IncomingShareFixture,
  listCollections,
  findCollectionId,
  createCollectionFixture,
  createNoteFixture,
  loadNoteFixture,
  expectNoteBodyContains
} from '../../helpers/sharing.js';

// wdio multiremote exposes each capability key as a global browser instance.
// `browserA` = sender (device A), `browserB` = recipient (device B). See
// e2e-tests/app/wdio.multiremote.conf.ts.
declare const browserA: WebdriverIO.Browser;
declare const browserB: WebdriverIO.Browser;

describe('T4 sharing a folder: links, keys and access', function () {
  this.timeout(360_000);

  // `sender` shares; `recipient` receives. Signed in once for the whole file.
  let accounts: TwoAccounts;
  let A: ClientHelpers;
  let B: ClientHelpers;

  before(async function () {
    ({ accounts, A, B } = await signInSenderAndRecipient(browserA, browserB));
  });

  const RUN_ID = Date.now();

  const LINK_FOLDER = `Link Folder ${RUN_ID}`;

  // --- 4.11 Joining by an invite link (P1) ---
  it('A makes an invite link → B looks at it, joins and gets the folder', async () => {
    // A folder of A's own with a note in it, shared with nobody.
    await closeSharingDialogs(browserA);
    await selectTreeSource(browserA, 'Home');
    await A.newRootFolder(LINK_FOLDER);
    const folderId = await findCollectionId(browserA, LINK_FOLDER);
    const noteTitle = `Linked note ${RUN_ID}`;
    const noteBody = `linked body ${RUN_ID}`;
    const note = await createNoteFixture(
      browserA,
      noteTitle,
      noteBody,
      folderId
    );

    // "Sharing" ▸ "Share folder…" ▸ "Invite with a link" leads to the links
    // of a folder that is not shared yet. Making one shares it.
    await A.clickElement(A.treeItem(LINK_FOLDER), { button: 'right' });
    await A.clickMenuItem('Sharing');
    await A.clickMenuItem('Share folder…');
    await clickDialogButton(
      browserA,
      'share-collection-title',
      'Invite with a link'
    );
    await browserA
      .$('[data-testid="share-links"]')
      .waitForDisplayed({ timeout: 30_000 });
    await browserA.execute(() => {
      const select = document.querySelector<HTMLSelectElement>(
        '[data-testid="share-links"] select[aria-label="Permission"]'
      );
      if (!select) throw new Error('link permission select not found');
      select.value = 'read_write';
      select.dispatchEvent(new Event('change', { bubbles: true }));
    });
    await clickDialogButton(browserA, 'manage-access-title', 'Create link');

    // The link is shown once, with its secret after the `#`.
    const linkText = browserA.$('[data-testid="share-link-text"]');
    await linkText.waitForDisplayed({ timeout: 60_000 });
    const link = (await linkText.getText()).trim();
    expect(link).toMatch(/\/join\/[A-Za-z0-9_-]+#[A-Za-z0-9_-]{43}$/);
    expect(link.startsWith(backendUrl().replace(/\/+$/, ''))).toBe(true);

    await expectSharedByMeBadge(browserA, LINK_FOLDER);
    const made = await invokeTauri<ShareLinkRow[]>(
      browserA,
      'list_share_links',
      { collectionId: folderId }
    );
    expect(made).toHaveLength(1);
    expect(made[0].uses).toBe(0);
    expect(made[0].max_uses).toBe(1);
    expect(made[0].access_level).toBe('read_write');
    await closeSharingDialogs(browserA);

    // The folder moves into its own collection with A's next sync.
    await syncClient(browserA);

    // B pastes the link where the shared folders are listed.
    await closeSharingDialogs(browserB);
    await selectTreeSource(browserB, 'Shared');
    await openTreeBackgroundMenu(browserB);
    await B.clickMenuItem('Join shared folder…');
    await B.setValue('Invite link', link);
    await clickDialogButton(browserB, 'join-link-title', 'Continue');

    // Looking shows who invites to what, and takes nothing.
    const preview = browserB.$('[data-testid="join-link-preview"]');
    await preview.waitForDisplayed({ timeout: 60_000 });
    const shown = await preview.getText();
    expect(shown).toContain(
      `${accounts.sender.username} invites you to “${LINK_FOLDER}”`
    );
    expect(shown).toContain('Can edit');
    const before = await listCollections(browserB);
    expect(before.some((folder) => folder.name === LINK_FOLDER)).toBe(false);
    const unused = await invokeTauri<ShareLinkRow[]>(
      browserA,
      'list_share_links',
      { collectionId: folderId }
    );
    expect(unused.map((row) => row.uses)).toEqual([0]);

    // Joining closes the dialog and asks for a sync that pulls the folder in.
    await clickDialogButton(browserB, 'join-link-title', 'Join');
    await preview.waitForExist({ reverse: true, timeout: 60_000 });
    await browserB.waitUntil(
      async () => {
        await syncClient(browserA);
        await syncClient(browserB);
        return B.isDisplayed(LINK_FOLDER, 1_000);
      },
      {
        timeout: 180_000,
        timeoutMsg: 'the folder did not arrive after joining by a link'
      }
    );
    await expect(B.treeItem(LINK_FOLDER)).toBeDisplayed();
    await expectNoteBodyContains(browserB, note.id, noteBody);

    // B holds the folder as a shared one, with the rights the link gave.
    const joined = (await listCollections(browserB)).find(
      (folder) => folder.name === LINK_FOLDER
    );
    expect(joined?.shared_role).toBe('read_write');
    expect(joined?.share_id).toBeTruthy();

    // A sees B among the members, and the link for one person is used up.
    // It stays listed until it expires, so that A sees it was used.
    const members = await invokeTauri<MemberRow[]>(
      browserA,
      'list_collection_members',
      { collectionId: folderId }
    );
    expect(
      members.find(
        (member) =>
          member.username.toLowerCase() ===
          accounts.recipient.username.toLowerCase()
      )?.access_level
    ).toBe('read_write');
    const left = await invokeTauri<ShareLinkRow[]>(
      browserA,
      'list_share_links',
      { collectionId: folderId }
    );
    expect(left.map((row) => [row.uses, row.max_uses])).toEqual([[1, 1]]);
    // Used up means it lets nobody else in, not even to look.
    expect(await refusalOf(browserB, 'open_share_link', { link })).toBe(
      'link_used'
    );

    // It is a shared folder like any other: not in Home.
    await selectTreeSource(browserB, 'Home');
    await expect(B.treeItem(LINK_FOLDER)).not.toBeDisplayed();
  });

  const KEY_FOLDER = `Key Folder ${RUN_ID}`;

  // --- 4.12 A key that is not the one remembered (P1) ---
  it('a changed key holds an invitation back, both ways, until it was seen', async () => {
    // B remembers a sender's key once it accepts an invitation from them, and
    // joining by a link does not count. So B first accepts one from A.
    const intro = await createCollectionFixture(
      browserA,
      `Key Intro ${RUN_ID}`,
      null
    );
    await invokeTauri(browserA, 'invite_collection', {
      input: {
        collection_id: intro.id,
        username: accounts.recipient.username,
        access_level: 'read_only'
      }
    });
    let introInvite: IncomingShareFixture | undefined;
    await browserB.waitUntil(
      async () => {
        introInvite = (
          await invokeTauri<IncomingShareFixture[]>(
            browserB,
            'list_incoming_shares'
          )
        ).find((share) => share.name === `Key Intro ${RUN_ID}`);
        return introInvite !== undefined;
      },
      { timeout: 60_000, timeoutMsg: 'the first invitation did not reach B' }
    );
    await invokeTauri(browserB, 'accept_share', {
      invitationId: introInvite?.invitation_id
    });

    // Now B remembers A's key, and it is the key A's own app shows.
    const senderKey = await invokeTauri<UserKeyRow>(browserB, 'user_key_info', {
      username: accounts.sender.username
    });
    expect(senderKey.standing).toBe('known');
    expect(senderKey.fingerprint).toBe(
      await invokeTauri<string>(browserA, 'own_key_fingerprint')
    );

    // Sending. A's device is made to remember another key for B, as it would
    // if the server had given A a different key before.
    await invokeTauri(browserA, 'e2e_remember_other_key', {
      username: accounts.recipient.username
    });
    await closeSharingDialogs(browserA);
    await selectTreeSource(browserA, 'Home');
    await A.newRootFolder(KEY_FOLDER);
    const folderId = await findCollectionId(browserA, KEY_FOLDER);
    await A.clickElement(A.treeItem(KEY_FOLDER), { button: 'right' });
    await A.clickMenuItem('Sharing');
    await A.clickMenuItem('Share folder…');
    await A.setValue('Users', accounts.recipient.username);
    await setSharePermission(browserA, 'Can view');
    await submitShareInvite(browserA);

    // The dialog shows what changed, with both keys, and nothing was made
    // or sent.
    const notice = browserA.$('[data-testid="key-changed-notice"]');
    await notice.waitForDisplayed({ timeout: 60_000 });
    await browserA.waitUntil(
      async () =>
        (await notice.$$('[data-testid="key-fingerprint"]').length) === 2,
      { timeout: 60_000, timeoutMsg: 'the two keys were not shown' }
    );
    const state = await invokeTauri<{ share_id: string | null }>(
      browserA,
      'get_collection_share_state',
      { collectionId: folderId }
    );
    expect(state.share_id).toBeNull();
    const none = await invokeTauri<IncomingShareFixture[]>(
      browserB,
      'list_incoming_shares'
    );
    expect(none.some((share) => share.name === KEY_FOLDER)).toBe(false);

    // Saying to share with the new key sends it, and A remembers that key.
    await clickDialogButton(
      browserA,
      'share-collection-title',
      'Share with the new key'
    );
    await expectSharedByMeBadge(browserA, KEY_FOLDER);
    const trusted = await invokeTauri<UserKeyRow>(browserA, 'user_key_info', {
      username: accounts.recipient.username
    });
    expect(trusted.standing).toBe('known');
    await closeSharingDialogs(browserA);
    await syncClient(browserA);

    // Receiving. B's device is made to remember another key for A.
    await invokeTauri(browserB, 'e2e_remember_other_key', {
      username: accounts.sender.username
    });
    await browserB.reloadSession();
    await browserB.$('aria/Welcome').waitForDisplayed({ timeout: 30_000 });
    B = clientHelpers(browserB);

    // The invitation is listed with the change, and the backend will not
    // accept it as if nothing had happened.
    let waiting: (IncomingShareFixture & { sender_key: UserKeyRow | null })[] =
      [];
    await browserB.waitUntil(
      async () => {
        waiting = await invokeTauri(browserB, 'list_incoming_shares');
        return waiting.some((share) => share.name === KEY_FOLDER);
      },
      { timeout: 60_000, timeoutMsg: 'the invitation did not reach B' }
    );
    const invitation = waiting.find((share) => share.name === KEY_FOLDER);
    expect(invitation?.sender_key?.standing).toBe('changed');
    expect(invitation?.sender_key?.fingerprint).toBe(senderKey.fingerprint);
    expect(
      await refusalOf(browserB, 'accept_share', {
        invitationId: invitation?.invitation_id
      })
    ).toBe('key_changed');

    // The notification says so, and offers only "Accept anyway".
    await browserB.waitUntil(
      async () => {
        await B.openNotifications();
        return browserB
          .$('[data-testid="share-invite-key-changed"]')
          .isDisplayed();
      },
      { timeout: 60_000, timeoutMsg: 'the changed key was not shown to B' }
    );
    await expect(B.byName('Accept')).not.toBeDisplayed();
    await B.click('Accept anyway');

    // Accepted by choice: the folder arrives, and B remembers A's key again.
    await selectTreeSource(browserB, 'Shared');
    await browserB.waitUntil(
      async () => {
        await syncClient(browserA);
        await syncClient(browserB);
        return B.isDisplayed(KEY_FOLDER, 1_000);
      },
      {
        timeout: 180_000,
        timeoutMsg: 'the folder did not arrive after accepting anyway'
      }
    );
    const again = await invokeTauri<UserKeyRow>(browserB, 'user_key_info', {
      username: accounts.sender.username
    });
    expect(again.standing).toBe('known');
  });

  // --- 4.15 More access for a member, then less, then none (P1) ---
  it('A changes what B may do and then removes B, each in one step', async () => {
    const folderOnA = await findCollectionId(browserA, KEY_FOLDER);
    const member = accounts.recipient.username;
    const accessOfB = async () =>
      (
        await invokeTauri<MemberRow[]>(browserA, 'list_collection_members', {
          collectionId: folderOnA
        })
      ).find(
        (candidate) => candidate.username.toLowerCase() === member.toLowerCase()
      )?.access_level;
    const folderOnB = async () =>
      (await listCollections(browserB)).find(
        (candidate) => candidate.name === KEY_FOLDER
      );
    // One request to the server and nothing after it. No key changes: the
    // server is what holds B to the new level, in the folder and its rooms.
    const setAccess = async (level: 'read_only' | 'read_write') => {
      await invokeTauri(browserA, 'set_collection_member_access', {
        input: {
          collection_id: folderOnA,
          username: member,
          access_level: level
        }
      });
      expect(await accessOfB()).toBe(level);
      // B's device reads the new level off the folder with its next sync.
      await browserB.waitUntil(
        async () => {
          await syncClient(browserB);
          return (await folderOnB())?.shared_role === level;
        },
        { timeout: 120_000, timeoutMsg: `B was not told: ${level}` }
      );
    };

    // 4.12 shared this folder with B to look at only.
    expect(await accessOfB()).toBe('read_only');
    expect((await folderOnB())?.shared_role).toBe('read_only');

    await setAccess('read_write');
    await setAccess('read_only');

    await invokeTauri(browserA, 'remove_collection_member', {
      input: { collection_id: folderOnA, username: member }
    });
    expect(await accessOfB()).toBeUndefined();

    // B's device drops its copy of the folder with its next sync.
    await browserB.waitUntil(
      async () => {
        await syncClient(browserB);
        return (await folderOnB()) === undefined;
      },
      { timeout: 120_000, timeoutMsg: 'B kept a folder it was removed from' }
    );

    // A is where it was: the folder is still shared by A, and what A writes
    // into it still goes up.
    await expectSharedByMeBadge(browserA, KEY_FOLDER);
    const after = await createNoteFixture(
      browserA,
      `After the removal ${RUN_ID}`,
      'still syncs',
      folderOnA
    );
    await syncClient(browserA);
    expect((await loadNoteFixture(browserA, after.id)).pushed).toBe(true);
  });

  // --- 4.16 Someone taken out, and the links they may have kept (P1) ---
  it('A removes B in the dialog and is offered the links that still work', async () => {
    const folderId = await findCollectionId(browserA, LINK_FOLDER);
    const { link } = await invokeTauri<{ link: string }>(
      browserA,
      'create_share_link',
      {
        input: {
          collection_id: folderId,
          access_level: 'read_only',
          max_uses: 5
        }
      }
    );
    const open = async () =>
      (
        await invokeTauri<ShareLinkRow[]>(browserA, 'list_share_links', {
          collectionId: folderId
        })
      ).filter((row) => row.uses < row.max_uses);
    expect(await open()).toHaveLength(1);

    await closeSharingDialogs(browserA);
    await A.clickElement(A.treeItem(LINK_FOLDER), { button: 'right' });
    await A.clickMenuItem('Sharing');
    await A.clickMenuItem('Manage access…');
    const remove =
      '[role="dialog"][aria-labelledby="manage-access-title"] button[aria-label="Remove"]';
    await browserA.$(remove).waitForDisplayed({ timeout: 30_000 });
    await browserA.execute((selector: string) => {
      document.querySelector<HTMLButtonElement>(selector)?.click();
    }, remove);
    await answerConfirmation(browserA, 'Remove');

    const asked = await answerConfirmation(browserA, 'Revoke links');
    expect(asked).toContain('Revoke open links?');
    expect(asked).toContain(accounts.recipient.username);

    await browserA.waitUntil(async () => (await open()).length === 0, {
      timeout: 60_000,
      timeoutMsg: 'the open link was not revoked'
    });
    await browserA
      .$('[data-testid="share-links"]')
      .waitForDisplayed({ timeout: 30_000 });
    await closeSharingDialogs(browserA);
    expect(await refusalOf(browserB, 'open_share_link', { link })).toBe(
      'does_not_exist'
    );
  });

  // --- The root only where a note can leave its share (#247) ---
  it('offers moving to the root to the owner, not to a member', async () => {
    const folderName = `Root Move ${RUN_ID}`;
    const folder = await createCollectionFixture(browserA, folderName, null);
    const noteTitle = `Root move note ${RUN_ID}`;
    const note = await createNoteFixture(browserA, noteTitle, '', folder.id);
    await invokeTauri(browserA, 'invite_collection', {
      input: {
        collection_id: folder.id,
        username: accounts.recipient.username,
        access_level: 'read_write'
      }
    });
    await syncClient(browserA);
    let invite: IncomingShareFixture | undefined;
    await browserB.waitUntil(
      async () => {
        invite = (
          await invokeTauri<IncomingShareFixture[]>(
            browserB,
            'list_incoming_shares'
          )
        ).find((share) => share.name === folderName);
        return invite !== undefined;
      },
      { timeout: 60_000, timeoutMsg: 'the invitation did not reach B' }
    );
    await invokeTauri(browserB, 'accept_share', {
      invitationId: invite?.invitation_id
    });
    await selectTreeSource(browserB, 'Shared');
    await browserB.waitUntil(
      async () => {
        await syncClient(browserB);
        return B.isDisplayed(folderName, 1_000);
      },
      { timeout: 180_000, timeoutMsg: 'the shared folder did not reach B' }
    );

    const moveTargets = async (
      client: WebdriverIO.Browser,
      helpers: ClientHelpers
    ) => {
      await helpers.clickElement(helpers.treeItem(noteTitle), {
        button: 'right'
      });
      let targets: string[] = [];
      await client.waitUntil(async () => {
        targets = await client.execute(() => {
          const items = (selector: string) =>
            Array.from(document.querySelectorAll<HTMLElement>(selector));
          items('[role="menuitem"]')
            .find((item) => item.textContent?.trim() === 'Move to')
            ?.click();
          return items('[role="menu"] [role="menu"] [role="menuitem"]').map(
            (item) => item.ariaLabel ?? item.textContent?.trim() ?? ''
          );
        });
        return targets.includes(folderName);
      });
      await client.keys('Escape');
      await client.$('[role="menuitem"]').waitForExist({ reverse: true });
      return targets;
    };

    await B.openFolder(folderName);
    expect(await moveTargets(browserB, B)).not.toContain('Root');
    await browserB.execute((id: string) => {
      document
        .querySelector<HTMLButtonElement>(
          `[data-note-id="${id}"] button[aria-label="Add to favourites"]`
        )
        ?.click();
    }, note.id);
    await B.clickElement(
      browserB.$('nav[aria-label="Primary"] button[aria-label="Favourites"]')
    );
    expect(await moveTargets(browserB, B)).not.toContain('Root');
    await selectTreeSource(browserB, 'Home');

    await selectTreeSource(browserA, 'Home');
    await A.openFolder(folderName);
    expect(await moveTargets(browserA, A)).toContain('Root');
  });
});
