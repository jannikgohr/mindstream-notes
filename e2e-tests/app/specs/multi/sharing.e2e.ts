/**
 * T4 — sharing a folder, docs/internal/e2e/flows.md §4.
 * Every flow here is network IO against the sync server with no unit
 * coverage, and the meaningful ones need **two distinct accounts** — a sender
 * (A) and a recipient (B) whose public key A resolves via `fetch_user_profile`.
 * That is a stronger requirement than the collab.e2e.ts matrix (one account,
 * two devices): these must provision two real users on the same backend.
 *
 * A shared folder is one collection on the server, so sharing is one
 * invitation. There is no state in which B holds part of a share, which is
 * why the old flow 4.5 (a share that arrived in part) has no successor here.
 *
 * Status: flows 4.1–4.4, 4.6, the core 4.7 subtree convergence path,
 * 4.7b move-out re-home and 4.14 a plan's limit in a shared folder are
 * IMPLEMENTED and validated against the live two-app + backend session.
 * 4.11 joining by an invite link, 4.12 keys that changed, 4.15 more access
 * for a member, then less, then none, and 4.16 a removed member's links live
 * in sharing-access.e2e.ts so the two files run in parallel. The owner-second-device 4.8–4.9 re-home cases live in
 * sharing-multi-device.e2e.ts because they require A1 + A2 + recipient B.
 * Plain-vault 4.10 lives in sync-history.e2e.ts.
 *
 * Accessible names referenced below (from src/lib/settings/i18n/en.json, the
 * same names the SvelteKit UI renders inside the WebView):
 *   - folder context menu:      "Sharing" ▸ "Share folder…"
 *                               (ui.sharing.menu.group ▸ ui.sharing.menu.shareFolder)
 *   - share dialog user field:  "Users"             (ui.sharing.dialog.userLabel;
 *                               plural since the dialog took comma-separated lists)
 *   - share dialog permission:  "Permission"        (ui.sharing.dialog.permissionLabel)
 *   - permission options:       "Can view" / "Can edit" / "Admin"
 *   - share dialog submit:      "Invite"            (ui.sharing.dialog.invite)
 *   - share notification:       "{sender} shared “{name}” with you"
 *                               (ui.notifications.shareInvite.title)
 *   - share actions:            "Accept" / "Decline"
 *   - shared tree section:      "Shared"            (ui.nav.shared)
 *   - share dialog, to links:   "Invite with a link" (ui.sharing.dialog.toLinks)
 *   - links section:            "Create link"       (ui.sharing.links.create)
 *   - tree background menu:     "Join shared folder…" (ui.sharing.menu.joinByLink)
 *   - folder's sharing menu:    "Manage access…"    (ui.sharing.menu.manageAccess)
 *   - after a removal:          "Revoke open links?" / "Revoke links"
 *                               (ui.sharing.access.revokeLinks.*)
 *   - join dialog:              "Invite link" / "Continue" / "Join"
 *                               (ui.sharing.join.*)
 *   - changed key, sending:     "Share with the new key"
 *                               (ui.sharing.key.trustAndInvite)
 *   - changed key, receiving:   "Accept anyway"
 *                               (ui.notifications.invite.acceptAnyway)
 *   - view-only editor banner:  ui.editor.viewonly.banner
 *   - a limit, the owner's own: "Your plan has ended"
 *                               (ui.notifications.sync.limit.planLapsed.title)
 *   - a limit, someone else's:  "{owner}'s plan has ended"
 *                               (ui.notifications.sync.limit.planLapsed.theirTitle)
 */

import { invokeTauri } from '../../helpers/tauri.js';
import { expect } from '@wdio/globals';

import { type TwoAccounts } from '../../helpers/accounts.js';
import {
  embeds,
  pasteOnCanvas,
  waitForCanvas,
  waitForEmbeds
} from '../../helpers/drawing-embeds.js';
import {
  lapsePlan,
  liftLimits,
  serverAdminAvailable
} from '../../helpers/server-admin.js';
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
  UserKeyRow,
  NoteRow,
  IncomingShareFixture,
  notificationsText,
  waitForNotification,
  waitForNoNotification,
  listCollections,
  findCollectionId,
  createCollectionFixture,
  createNoteFixture,
  loadNoteFixture,
  saveNoteBodyFixture,
  uploadAssetFixture,
  fetchAssetFixture,
  moveNoteFixture,
  drawingSceneText,
  expectNoteBodyContains
} from '../../helpers/sharing.js';

// wdio multiremote exposes each capability key as a global browser instance.
// `browserA` = sender (device A), `browserB` = recipient (device B). See
// e2e-tests/app/wdio.multiremote.conf.ts.
declare const browserA: WebdriverIO.Browser;
declare const browserB: WebdriverIO.Browser;

describe('T4 sharing a folder', function () {
  this.timeout(360_000);

  // `sender` shares; `recipient` receives. Signed in once for the whole file.
  let accounts: TwoAccounts;
  let A: ClientHelpers;
  let B: ClientHelpers;

  before(async function () {
    ({ accounts, A, B } = await signInSenderAndRecipient(browserA, browserB));
  });

  // The folder A seeds in 4.1 and shares to B; later flows assume it exists.
  const RUN_ID = Date.now();
  const SHARED_FOLDER = `Shared Project ${RUN_ID}`;
  let noteToMoveOut:
    | {
        id: string;
        title: string;
      }
    | undefined;

  // --- 4.1 Outgoing share creation (P1) ---
  it('A shares a folder → invite succeeds and folder flags shared-by-me', async () => {
    // Seed a folder on A via the validated draft-input flow. Subtree content
    // convergence is covered by 4.7 below; this path keeps to creating a
    // share and answering its invitation.
    await A.newRootFolder(SHARED_FOLDER);

    // Right-click the folder → "Sharing" ▸ "Share folder…" opens the dialog.
    await A.clickElement(A.treeItem(SHARED_FOLDER), { button: 'right' });
    await A.clickMenuItem('Sharing');
    await A.clickMenuItem('Share folder…');

    // A has shared nothing with B yet, so B's key is new to this device.
    const unseen = await invokeTauri<UserKeyRow>(browserA, 'user_key_info', {
      username: accounts.recipient.username
    });
    expect(unseen.standing).toBe('new');

    // Fill "Users" with B's real username, pick "Can edit", then "Invite".
    await A.setValue('Users', accounts.recipient.username);
    await setSharePermission(browserA, 'Can edit');
    await submitShareInvite(browserA);

    // Success: the dialog closes and the folder now carries the shared-by-me
    // badge — a Share2 icon whose accessible name is "Shared" (nav.shared),
    // rendered inside the folder's tree row (FileExplorer.svelte).
    await expectSharedByMeBadge(browserA, SHARED_FOLDER);

    // Sharing relied on B's key, so A remembers it now. And it is B's key:
    // the digits A is shown for B are the ones B's own app shows.
    const seen = await invokeTauri<UserKeyRow>(browserA, 'user_key_info', {
      username: accounts.recipient.username
    });
    expect(seen.standing).toBe('known');
    expect(seen.fingerprint).toBe(
      await invokeTauri<string>(browserB, 'own_key_fingerprint')
    );

    await A.click('Cancel');
  });

  // The invitation carries the folder's name, which B reads before
  // answering (ShareInviteNotificationWidget.svelte).
  const shareTitle = (folder: string) =>
    `${accounts.sender.username} shared “${folder}” with you`;

  // --- 4.2 An invitation is one notification that names the folder (P1) ---
  it('B is told which folder A shared before accepting anything', async () => {
    // The server tells B's device that an invitation arrived, and the
    // notifications list it without a restart.
    await browserB.waitUntil(
      async () => {
        await B.openNotifications();
        return B.isDisplayed(shareTitle(SHARED_FOLDER), 2_000);
      },
      {
        timeout: 60_000,
        timeoutMsg: 'the share invitation did not reach B on its own'
      }
    );
    await expect(
      B.allByName(shareTitle(SHARED_FOLDER))
    ).toBeElementsArrayOfSize(1);

    // Reading the name took nothing: the invitation still waits, B is not a
    // member, and nothing of the folder is on B's device.
    const waiting = await invokeTauri<IncomingShareFixture[]>(
      browserB,
      'list_incoming_shares'
    );
    expect(waiting.map((share) => share.name)).toEqual([SHARED_FOLDER]);
    expect(waiting[0].sender_username).toBe(accounts.sender.username);
    expect(waiting[0].access_level).toBe('read_write');
    const folders = await listCollections(browserB);
    expect(folders.some((folder) => folder.name === SHARED_FOLDER)).toBe(false);
  });

  // --- 4.3 Accept a share (P1) ---
  it('B accepts the share → shared root lands under "Shared", not Home', async () => {
    // Accept the (only) invitation → the notification dismisses and the sync
    // it asks for pulls the shared root in.
    await B.click('Accept');
    await expect(B.byName(shareTitle(SHARED_FOLDER))).not.toBeDisplayed();
    await browserB.reloadSession();
    await browserB.$('aria/Welcome').waitForDisplayed({ timeout: 30_000 });
    B = clientHelpers(browserB);

    // Accept asks for a sync that pulls the share's collection in.
    // Reloading immediately after can outrun it, and under this tier's
    // memory pressure a single push/pull round often finishes before the shared
    // root has crossed the wire. Re-sync (re-pushing A as well as re-pulling B)
    // until the folder lands under the "Shared" source, rather than trusting one
    // post-accept sync.
    await selectTreeSource(browserB, 'Shared');
    await browserB.waitUntil(
      async () => {
        await syncClient(browserA);
        await syncClient(browserB);
        return B.isDisplayed(SHARED_FOLDER, 1_000);
      },
      {
        timeout: 180_000,
        timeoutMsg: 'shared root did not land under "Shared" after accept'
      }
    );

    // The shared root lands under the "Shared" source, NOT Home.
    await expect(B.treeItem(SHARED_FOLDER)).toBeDisplayed();

    // Regression guard: the shared root must NOT show up in Home (that would
    // mean the "Shared" projection didn't run — shared_role/share_id unset).
    await selectTreeSource(browserB, 'Home');
    await expect(B.treeItem(SHARED_FOLDER)).not.toBeDisplayed();
  });

  // --- Embeds in a shared drawing ---
  // Anyone who can edit a shared drawing chooses its embeds, so there they
  // only load from Excalidraw's known sites and hosts the viewer allowed
  // (src/lib/freeform/embed-policy.ts). The owner is held to the same rule
  // as a guest, and allowing a host is one person's choice.
  it('a shared drawing loads only trusted embeds, for owner and guest', async () => {
    const sharedId = await findCollectionId(browserA, SHARED_FOLDER);
    const title = `Embeds ${RUN_ID}`;
    const drawing = await invokeTauri<NoteRow>(browserA, 'create_note', {
      input: {
        title,
        body: '',
        parent_collection_id: sharedId,
        note_kind: 'freeform'
      }
    });

    // The tree learns of a note created over IPC on its next load.
    await browserA.reloadSession();
    await browserA.$('aria/Welcome').waitForDisplayed({ timeout: 30_000 });
    A = clientHelpers(browserA);
    await A.openFolder(SHARED_FOLDER);
    await A.click(title);
    await waitForCanvas(browserA);
    await pasteOnCanvas(browserA, [
      'https://example.com/',
      'https://vimeo.com/76979871'
    ]);

    const ownerView = await waitForEmbeds(browserA, 2);
    expect(ownerView[0].kind).toBe('placeholder');
    expect(ownerView[0].text).toContain('Allow example.com');
    expect(ownerView[1].kind).toBe('iframe');
    expect(ownerView[1].src).toMatch(/^https:\/\/player\.vimeo\.com\/video\//);

    // Only a saved scene can sync.
    await browserA.waitUntil(
      async () =>
        (await drawingSceneText(browserA, drawing.id)).includes(
          'https://example.com/'
        ),
      { timeout: 30_000, timeoutMsg: 'the drawing did not save its embeds' }
    );
    await syncClient(browserA);

    await browserB.reloadSession();
    await browserB.$('aria/Welcome').waitForDisplayed({ timeout: 30_000 });
    B = clientHelpers(browserB);
    await syncClient(browserB);
    await selectTreeSource(browserB, 'Shared');
    await B.openFolder(SHARED_FOLDER);
    await B.click(title);
    await waitForCanvas(browserB);

    const guestView = await waitForEmbeds(browserB, 2);
    expect(guestView[0].kind).toBe('placeholder');
    expect(guestView[0].text).toContain('Allow example.com');
    expect(guestView[1].kind).toBe('iframe');

    // The button sits in the embed's frame, which takes pointer input only
    // once the embed is active; a DOM click is what reaches it here.
    await browserB.execute(() => {
      const allow = Array.from(
        document.querySelectorAll<HTMLButtonElement>(
          '.freeform-embed-placeholder button'
        )
      ).find((button) => button.textContent?.trim() === 'Allow example.com');
      if (!allow) throw new Error('the Allow button was not found');
      allow.click();
    });
    await browserB.waitUntil(
      async () => (await embeds(browserB))[0]?.kind === 'iframe',
      { timeout: 15_000, timeoutMsg: 'the allowed embed did not load' }
    );
    expect((await embeds(browserB))[0].src).toBe('https://example.com/');

    // B's choice stays on B's side.
    expect((await embeds(browserA))[0].kind).toBe('placeholder');
  });

  const SECOND_FOLDER = `Second Share ${RUN_ID}`;

  // --- 4.4 Decline a share (P2) ---
  it('B declines a second share → it does not come back on rescan', async () => {
    // A seeds and shares a SECOND folder to B.
    await A.newRootFolder(SECOND_FOLDER);
    await A.clickElement(A.treeItem(SECOND_FOLDER), { button: 'right' });
    await A.clickMenuItem('Sharing');
    await A.clickMenuItem('Share folder…');
    await A.setValue('Users', accounts.recipient.username);
    await setSharePermission(browserA, 'Can edit');
    await submitShareInvite(browserA);
    await expectSharedByMeBadge(browserA, SECOND_FOLDER);

    await browserB.reloadSession();
    await browserB.$('aria/Welcome').waitForDisplayed({ timeout: 30_000 });
    B = clientHelpers(browserB);

    // B sees the invitation and declines it.
    await B.openNotifications();
    await expect(B.byName(shareTitle(SECOND_FOLDER))).toBeDisplayed();
    await B.click('Decline');
    await expect(B.byName(shareTitle(SECOND_FOLDER))).not.toBeDisplayed();

    // No shared folder is added under "Shared".
    await selectTreeSource(browserB, 'Shared');
    await expect(B.treeItem(SECOND_FOLDER)).not.toBeDisplayed();

    // Regression guard: a rescan (a restart lists the invitations again)
    // must NOT bring the declined one back. The server has dropped it.
    await browserB.reloadSession();
    await browserB.$('aria/Welcome').waitForDisplayed({ timeout: 30_000 });
    B = clientHelpers(browserB);
    await B.openNotifications();
    await expect(B.byName(shareTitle(SECOND_FOLDER))).not.toBeDisplayed();
    const waiting = await invokeTauri<IncomingShareFixture[]>(
      browserB,
      'list_incoming_shares'
    );
    expect(waiting).toEqual([]);
  });

  // --- 4.6 An invitation to something that is not a shared folder (P3) ---
  it('an invitation to another kind of collection is never offered as a share', async () => {
    // Anyone on the server can invite B to a collection of their own making.
    // Only a shared folder is something this app shares, so only that is
    // shown. Offering anything else to accept would let its maker put a
    // collection of their choosing among B's.
    const foreign = await invokeTauri<{ collection_uid: string }>(
      browserA,
      'e2e_create_standalone_collection_invite',
      {
        input: {
          username: accounts.recipient.username,
          collection_type: `mindstream.e2e.foreign.${RUN_ID}`,
          name: `Foreign ${RUN_ID}`,
          access_level: 'read_write'
        }
      }
    );
    expect(foreign.collection_uid.length).toBeGreaterThan(0);

    await browserB.reloadSession();
    await browserB.$('aria/Welcome').waitForDisplayed({ timeout: 30_000 });
    B = clientHelpers(browserB);

    await B.openNotifications();
    await expect(
      B.allByName(shareTitle(`Foreign ${RUN_ID}`))
    ).toBeElementsArrayOfSize(0);
    const waiting = await invokeTauri<IncomingShareFixture[]>(
      browserB,
      'list_incoming_shares'
    );
    expect(waiting).toEqual([]);
  });

  // --- 4.7 Shared subtree content converges (P1) ---
  it('shared notes + assets converge, and post-share additions inherit the scope', async () => {
    const sharedId = await findCollectionId(browserA, SHARED_FOLDER);
    const sharedNoteTitle = `Scope note ${RUN_ID}`;
    const nestedFolderName = `Scope nested ${RUN_ID}`;
    const nestedNoteTitle = `Nested note ${RUN_ID}`;
    const movedNoteTitle = `Moved into scope ${RUN_ID}`;
    const assetNoteTitle = `Asset note ${RUN_ID}`;
    const sharedBody = `shared body ${RUN_ID}`;
    const nestedBody = `nested body ${RUN_ID}`;
    const movedBody = `moved body ${RUN_ID}`;
    const assetBody = `asset body ${RUN_ID}`;
    const recipientEdit = `recipient edit ${RUN_ID}`;
    const tinyPng = [
      137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1,
      0, 0, 0, 1, 8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84,
      120, 156, 99, 248, 255, 255, 63, 0, 5, 254, 2, 254, 167, 53, 129, 132, 0,
      0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130
    ];

    const sharedNote = await createNoteFixture(
      browserA,
      sharedNoteTitle,
      sharedBody,
      sharedId
    );
    const nestedFolder = await createCollectionFixture(
      browserA,
      nestedFolderName,
      sharedId
    );
    const nestedNote = await createNoteFixture(
      browserA,
      nestedNoteTitle,
      nestedBody,
      nestedFolder.id
    );
    const movedNote = await createNoteFixture(
      browserA,
      movedNoteTitle,
      movedBody,
      null
    );
    await moveNoteFixture(browserA, movedNote.id, sharedId);
    noteToMoveOut = { id: movedNote.id, title: movedNoteTitle };

    const assetNote = await createNoteFixture(
      browserA,
      assetNoteTitle,
      assetBody,
      sharedId
    );
    const asset = await uploadAssetFixture(browserA, assetNote.id, tinyPng);
    await saveNoteBodyFixture(
      browserA,
      assetNote.id,
      `${assetBody}\n\n![tiny test image](asset:mindstream/${asset.id})`
    );

    await syncClient(browserA);

    await browserB.reloadSession();
    await browserB.$('aria/Welcome').waitForDisplayed({ timeout: 30_000 });
    B = clientHelpers(browserB);
    await syncClient(browserB);
    await selectTreeSource(browserB, 'Shared');

    await B.openFolder(SHARED_FOLDER);
    await expect(B.treeItem(sharedNoteTitle)).toBeDisplayed();
    await expect(B.treeItem(nestedFolderName)).toBeDisplayed();
    await B.click(nestedFolderName);
    await expect(B.treeItem(nestedNoteTitle)).toBeDisplayed();
    await expect(B.treeItem(movedNoteTitle)).toBeDisplayed();
    await expect(B.treeItem(assetNoteTitle)).toBeDisplayed();

    await expectNoteBodyContains(browserB, sharedNote.id, sharedBody);
    await expectNoteBodyContains(browserB, nestedNote.id, nestedBody);
    await expectNoteBodyContains(browserB, movedNote.id, movedBody);
    await expectNoteBodyContains(browserB, assetNote.id, asset.id);
    const fetchedAsset = await fetchAssetFixture(
      browserB,
      assetNote.id,
      asset.id
    );
    expect(fetchedAsset.bytes).toEqual(tinyPng);

    await B.click(sharedNoteTitle);
    await B.insertText(browserB.$('.ProseMirror'), `\n\n${recipientEdit}`);
    await expectNoteBodyContains(browserB, sharedNote.id, recipientEdit);

    await syncClient(browserB);
    await syncClient(browserA);
    await expectNoteBodyContains(browserA, sharedNote.id, recipientEdit);
  });

  // --- 4.7b Move out of a shared folder re-homes back to the vault (P2) ---
  it('moving a note out of the shared folder removes it from the recipient', async function () {
    if (!noteToMoveOut) {
      throw new Error('4.7b requires the 4.7 shared note fixture');
    }

    await moveNoteFixture(browserA, noteToMoveOut.id, null);
    const ownerNote = await loadNoteFixture(browserA, noteToMoveOut.id);
    expect(ownerNote.parent_collection_id).toBeNull();

    await syncClient(browserA);

    await browserB.reloadSession();
    await browserB.$('aria/Welcome').waitForDisplayed({ timeout: 30_000 });
    B = clientHelpers(browserB);
    await syncClient(browserB);
    await selectTreeSource(browserB, 'Shared');
    await B.openFolder(SHARED_FOLDER);

    await expect(B.treeItem(noteToMoveOut.title)).not.toBeDisplayed();
  });

  // --- 4.14 A plan's limit in a shared folder is the owner's (P1) ---
  it('a lapsed plan is named as the plan of the owner, to the owner and to a guest', async function () {
    if (!serverAdminAvailable()) {
      // Limits are set with the server's own command, in its container.
      this.skip();
    }
    const owner = accounts.sender.username;
    const sharedOnB = await findCollectionId(browserB, SHARED_FOLDER);
    const guestTitle = `Held back ${RUN_ID}`;
    const guestBody = `typed while the plan had ended ${RUN_ID}`;
    const ownerTitle = `Owner held back ${RUN_ID}`;
    const theirs = `${owner}'s plan has ended`;
    const own = 'Your plan has ended';

    // B writes into A's folder after A's plan has ended. The folder counts
    // against A, so it is A's plan that stops the push, and B is told so by
    // name.
    lapsePlan(owner);
    const guestNote = await createNoteFixture(
      browserB,
      guestTitle,
      guestBody,
      sharedOnB
    ).catch((err: unknown) => {
      liftLimits(owner);
      throw err;
    });
    try {
      await syncClient(browserB);
      await waitForNotification(browserB, theirs);
      const told = await notificationsText(browserB);
      expect(told).toContain(`“${SHARED_FOLDER}”`);
      expect(told).toContain('stay on this device');

      // The sync itself did not fail, and the note is where B left it.
      const kept = await loadNoteFixture(browserB, guestNote.id);
      expect(kept.body).toContain(guestBody);

      // A's own vault runs on the same plan. A is told it is theirs.
      await createNoteFixture(browserA, ownerTitle, 'x', null);
      await syncClient(browserA);
      await waitForNotification(browserA, own);
      expect(await notificationsText(browserA)).not.toContain(theirs);

      // Nothing B typed reached the server, so A does not have it.
      await expect(loadNoteFixture(browserA, guestNote.id)).rejects.toThrow();

      // The limit still holds on the next sync, and the notice is the same
      // one, not a second.
      await syncClient(browserB);
      const again = await notificationsText(browserB);
      expect(again.split(theirs)).toHaveLength(2);
    } finally {
      // Later flows share and sync with this account.
      liftLimits(owner);
    }

    // With the plan back, the next sync sends what waited and takes the
    // notice away, on both devices.
    await syncClient(browserB);
    await waitForNoNotification(browserB, theirs);
    await syncClient(browserA);
    await waitForNoNotification(browserA, own);
    await expectNoteBodyContains(browserA, guestNote.id, guestBody);
  });

  // 4.8–4.9 require an owner second device (A2) and are covered by
  // sharing-multi-device.e2e.ts under test:e2e:app:multi:a2.
});
