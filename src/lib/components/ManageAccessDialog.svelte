<script lang="ts">
  import { onMount } from 'svelte';
  import { Users, UserMinus, UserPlus, X } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import {
    getCollectionShareState,
    listCollectionMembers,
    listShareLinks,
    removeCollectionMember,
    revokeShareLink,
    setCollectionMemberAccess,
    type CollectionMember,
    type CollectionShareAccessLevel,
    type CollectionShareState
  } from '$lib/api/sharing';
  import { accountServerInfo } from '$lib/api/account';
  import { authSession, serverTypeForSession } from '$lib/api/auth.svelte';
  import { tree } from '$lib/stores/tree.svelte';
  import { tUi, tUiCount } from '$lib/settings/i18n.svelte';
  import {
    closeCollectionShareDialog,
    setShareDialogView,
    shareDialog
  } from './share-dialog.svelte';
  import { confirm } from './confirm-dialog.svelte';
  import ShareLinksSection from './ShareLinksSection.svelte';
  import { pushToast } from './toast.svelte';
  import { toErrorMessage } from '$lib/api/errors';
  import { tooltip } from '$lib/actions/tooltip';
  import { waitSign } from '$lib/wait-sign.svelte';

  let members = $state<CollectionMember[]>([]);
  let shareState = $state<CollectionShareState | null>(null);
  let loading = $state(false);
  const loadingSign = waitSign(() => loading && members.length === 0);
  let error = $state<string | null>(null);
  /** Username currently being mutated. One change at a time: each one reads
   *  the whole list again. */
  let busy = $state<string | null>(null);
  /** Bumped to have the links section read its list again. */
  let linksRead = $state(0);

  const collectionId = $derived(shareDialog.collectionId);
  const collection = $derived(
    collectionId ? tree.collectionsById[collectionId] : null
  );
  // Owners and admin recipients can change levels / remove people.
  const canManage = $derived(
    shareState?.shared_by_me === true || shareState?.shared_role === 'admin'
  );
  // Whoever manages a shared folder may make links into it. So may the
  // owner of a folder that is not shared yet: making a link shares it.
  const canMakeLinks = $derived(
    canManage ||
      (shareState !== null &&
        shareState.share_id === null &&
        shareState.shared_role === null)
  );
  /** The server lets a link create an account for someone without one. */
  let signupByLink = $state(false);
  const myUsername = $derived(authSession.current?.username ?? null);

  async function askServerAboutSignup() {
    const session = authSession.current;
    if (!session) return;
    try {
      const info = await accountServerInfo({
        serverType: serverTypeForSession(session),
        serverUrl: session.server_url
      });
      signupByLink = info.signup === 'invite';
    } catch (err) {
      // Not knowing is the same as no: the option is not offered.
      console.debug('[ManageAccess] server info', err);
      signupByLink = false;
    }
  }

  function isSelf(username: string): boolean {
    return (
      myUsername !== null && username.toLowerCase() === myUsername.toLowerCase()
    );
  }

  function isOwner(username: string): boolean {
    return (
      shareState?.shared_owner !== null &&
      shareState?.shared_owner !== undefined &&
      username.toLowerCase() === shareState.shared_owner.toLowerCase()
    );
  }

  function accessLabel(level: CollectionShareAccessLevel): string {
    if (level === 'admin') return tUi('sharing.access.admin');
    if (level === 'read_write') return tUi('sharing.access.readWrite');
    return tUi('sharing.access.readOnly');
  }

  async function refresh() {
    if (!collectionId) return;
    loading = true;
    error = null;
    try {
      const [state, list] = await Promise.all([
        getCollectionShareState(collectionId),
        listCollectionMembers(collectionId)
      ]);
      shareState = state;
      members = list;
    } catch (err) {
      error = toErrorMessage(err);
    } finally {
      loading = false;
    }
  }

  async function changeAccess(
    username: string,
    accessLevel: CollectionShareAccessLevel
  ): Promise<boolean> {
    if (!collectionId) return false;
    busy = username;
    try {
      await setCollectionMemberAccess({
        collection_id: collectionId,
        username,
        access_level: accessLevel
      });
      await refresh();
      return true;
    } catch (err) {
      console.error('[ManageAccess] change access failed', username, err);
      pushToast(tUi('sharing.access.changeFailed'), { variant: 'error' });
      return false;
    } finally {
      busy = null;
    }
  }

  async function remove(username: string) {
    if (!collectionId) return;
    if (
      !(await confirm({
        title: tUi('sharing.access.removeConfirm.title'),
        message: tUi('sharing.access.removeConfirm.message').replace(
          '{name}',
          username
        ),
        confirmLabel: tUi('sharing.access.removeConfirm.confirm'),
        destructive: true
      }))
    ) {
      return;
    }
    busy = username;
    try {
      await removeCollectionMember({ collection_id: collectionId, username });
      await refresh();
    } catch (err) {
      console.error('[ManageAccess] remove member failed', username, err);
      pushToast(tUi('sharing.access.removeFailed'), { variant: 'error' });
      return;
    } finally {
      busy = null;
    }
    await offerToRevokeLinks(collectionId, username);
  }

  /**
   * The server keeps someone who was removed from coming back by a link. It
   * cannot tell them from anyone else who holds the link, and on a server
   * that takes new accounts they can be someone else. So the admin is asked,
   * and decides what the links that can still be used are worth to them.
   */
  async function offerToRevokeLinks(collection: string, username: string) {
    const open = await listShareLinks(collection)
      .then((links) => links.filter((link) => link.uses < link.max_uses))
      .catch((err: unknown) => {
        // The removal stands. The links are in the section below.
        console.error('[ManageAccess] list links failed', err);
        return [];
      });
    if (open.length === 0) return;
    const revoke = await confirm({
      title: tUi('sharing.access.revokeLinks.title'),
      message: tUiCount('sharing.access.revokeLinks.message', open.length, {
        name: username
      }),
      confirmLabel: tUi('sharing.access.revokeLinks.confirm'),
      cancelLabel: tUi('sharing.access.revokeLinks.keep'),
      destructive: true
    });
    if (!revoke) return;
    const revoked = await Promise.allSettled(
      open.map((link) => revokeShareLink(link.uid))
    );
    if (revoked.some((outcome) => outcome.status === 'rejected')) {
      pushToast(tUi('sharing.links.removeFailed'), { variant: 'error' });
    }
    linksRead += 1;
  }

  onMount(() => {
    void refresh();
    void askServerAboutSignup();
  });
</script>

{#if collectionId}
  <div
    class="fixed inset-0 z-400 flex items-center justify-center bg-scrim p-4"
    role="presentation"
    onclick={(event) => {
      if (event.target === event.currentTarget) closeCollectionShareDialog();
    }}
  >
    <div
      class="w-full max-w-sm rounded-md border border-border bg-popover text-popover-foreground shadow-xl"
      role="dialog"
      aria-modal="true"
      aria-labelledby="manage-access-title"
    >
      <header
        class="flex items-center justify-between border-b border-border px-4 py-3"
      >
        <div class="flex min-w-0 items-center gap-2">
          <Users class="size-4 shrink-0 text-primary" />
          <h2 id="manage-access-title" class="truncate text-sm font-semibold">
            {tUi('sharing.access.dialogTitle').replace(
              '{name}',
              collection?.name ?? tUi('sharing.dialog.folderFallback')
            )}
          </h2>
        </div>
        <button
          type="button"
          class="rounded-md p-1 text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          aria-label={tUi('close')}
          onclick={closeCollectionShareDialog}
        >
          <X class="size-4" />
        </button>
      </header>

      <div class="p-4">
        {#if (loading && members.length === 0) || loadingSign.shown}
          <p class="min-h-4 text-xs text-muted-foreground" role="status">
            {#if loadingSign.shown}{tUi('fileTree.loading')}{/if}
          </p>
        {:else if error}
          <p
            class="rounded-md border border-destructive/30 bg-destructive/10 px-2 py-1.5 text-xs text-destructive"
          >
            {tUi('sharing.access.loadFailed')}
          </p>
        {:else if members.length === 0}
          <p class="text-xs text-muted-foreground">
            {tUi('sharing.access.empty')}
          </p>
        {:else}
          <ul class="space-y-2">
            {#each members as member (member.username)}
              {@const self = isSelf(member.username)}
              {@const owner = isOwner(member.username)}
              <li class="flex items-center gap-2 text-sm">
                <span class="min-w-0 flex-1 truncate">
                  {member.username}
                  {#if self}
                    <span class="text-muted-foreground"
                      >({tUi('sharing.access.you')})</span
                    >
                  {/if}
                </span>
                {#if canManage && !self && !owner}
                  <select
                    class="h-7 rounded-md border border-input bg-background px-1.5 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
                    value={member.access_level}
                    disabled={busy !== null}
                    onchange={async (e) => {
                      const select = e.currentTarget;
                      const changed = await changeAccess(
                        member.username,
                        select.value as CollectionShareAccessLevel
                      );
                      // `value` did not change, so nothing sets it back.
                      if (!changed) select.value = member.access_level;
                    }}
                  >
                    <option value="read_only"
                      >{tUi('sharing.access.readOnly')}</option
                    >
                    <option value="read_write"
                      >{tUi('sharing.access.readWrite')}</option
                    >
                    <option value="admin">{tUi('sharing.access.admin')}</option>
                  </select>
                  <button
                    type="button"
                    class="shrink-0 rounded p-1 text-muted-foreground transition-colors hover:text-destructive focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
                    disabled={busy !== null}
                    aria-label={tUi('sharing.access.remove')}
                    use:tooltip={tUi('sharing.access.remove')}
                    onclick={() => void remove(member.username)}
                  >
                    <UserMinus class="size-3.5" />
                  </button>
                {:else}
                  <span class="shrink-0 text-xs text-muted-foreground">
                    {owner
                      ? tUi('metadata.permission.owner')
                      : accessLabel(member.access_level)}
                  </span>
                {/if}
              </li>
            {/each}
          </ul>
        {/if}
      </div>

      {#if canMakeLinks}
        <div class="border-t border-border p-4">
          {#key linksRead}
            <ShareLinksSection {collectionId} {signupByLink} />
          {/key}
        </div>
      {/if}

      <div class="flex items-center border-t border-border px-4 py-3">
        <Button
          type="button"
          variant="ghost"
          size="sm"
          class="gap-1.5"
          onclick={() => setShareDialogView('invite')}
        >
          <UserPlus class="size-3.5" />
          {tUi('sharing.access.toInvite')}
        </Button>
      </div>
    </div>
  </div>
{/if}
