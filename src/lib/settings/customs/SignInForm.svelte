<script lang="ts">
  /**
   * Sign-in, signup, recovery and sign-out panel. Only mounted when the
   * surrounding `account.serverType` is "managed" or "self-hosted" (see
   * schema.json).
   *
   * Rendering branches:
   *   - a recovery key waiting to be acknowledged → the key, nothing else
   *   - signed in  → "Signed in as X" + server URL + sync/logout
   *   - signed out → the server (fixed for managed, an input for
   *                  self-hosted) and one of three forms: sign in, create
   *                  an account, or get back in with a recovery key
   *
   * The URL field used to live as its own setting in schema.json. Moving
   * it in here means the user only sees it where it's actually relevant
   * (the sign-in flow), and we can lock it implicitly once signed in by
   * just not rendering the input — the value the user actually used is
   * shown in the signed-in card below.
   *
   * The Rust side stashes the encrypted session on disk and the
   * encryption key in the OS keystore — see src-tauri/host/src/session.rs.
   * In a browser the server is the one that hosts the page, and the
   * session is kept in the browser if the user asks for it, see
   * $lib/browser/credentials.
   * We never send the password anywhere, the server included: what goes
   * out is a signature made with a key derived from it. And we never
   * persist it.
   */
  import { onMount } from 'svelte';
  import {
    parseInviteLink,
    sameServer,
    serverName
  } from '$lib/sharing/invite-link';
  import FieldError from '$lib/components/FieldError.svelte';
  import SyncWait from '$lib/components/SyncWait.svelte';
  import { Button } from '$lib/components/ui/button';
  import { CheckCircle2, LogOut, Loader2, RefreshCw } from '@lucide/svelte';
  import {
    accountRecover,
    accountServerInfo,
    accountSignup,
    type ServerInfo,
    type ServerTarget
  } from '$lib/api/account';
  import {
    adoptSession,
    authSession,
    checkEtebaseServerUrl,
    etebaseLogin,
    etebaseLogout,
    refreshAuthSession,
    MANAGED_SERVER_URL,
    type ServerType
  } from '$lib/api/auth.svelte';
  import { type SyncReport } from '$lib/api/sync';
  import { isTauri } from '$lib/api/core';
  import { listen, TauriEventName } from '$lib/api/events';
  import { browserStorageEnabled } from '$lib/browser/commands';
  import { hostingServer, type HostingServer } from '$lib/browser/server';
  import { normalizeServerUrl } from '$lib/api/server-urls';
  import SecretReveal from '$lib/account/SecretReveal.svelte';
  import { pendingReveal } from '$lib/account/pending-reveal.svelte';
  import { recoveryKeyFile } from '$lib/account/recovery-key-file';
  import {
    describeRefusal,
    describeSignInRefusal,
    refusalReason,
    REASON_CODE_REQUIRED
  } from '$lib/account/refusal';
  import {
    checkedField,
    leftForButton,
    newPasswordCheck
  } from '$lib/account/field-checks.svelte';
  import { FIELD_CLASS, FIELD_LABEL_CLASS } from '$lib/account/styles';
  import GenericNotificationWidget from '$lib/notifications/GenericNotificationWidget.svelte';
  import { accountProblems } from '$lib/notifications/problems';
  import {
    clearNotificationsByKind,
    upsertNotification
  } from '$lib/notifications/store.svelte';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { summariseSyncReport } from '$lib/sync/report-summary';
  import { pullProgress } from '$lib/sync/pull-progress.svelte';
  import { runSync } from '$lib/sync/runner';
  import { waitSign } from '$lib/wait-sign.svelte';
  import {
    getSettingValue,
    setSettingValue,
    settingsDialog
  } from '../store.svelte';
  import { tooltip } from '$lib/actions/tooltip';

  type Mode = 'signin' | 'signup' | 'recover';

  const uid = $props.id();
  const serverUrlId = uid;
  /** The browser app, which signs in to the server that hosts it. Unit tests
   *  and the UI fixtures keep the app's form. */
  const inBrowser = !isTauri() && browserStorageEnabled();
  /** The server that hosts this page, in a browser. Undefined while it is
   *  being asked, null where there is none. */
  let hosted = $state<HostingServer | null | undefined>(undefined);
  /** Browser only: keep the session past this tab. */
  let remember = $state(true);
  if (inBrowser) void hostingServer().then((server) => (hosted = server));

  let mode = $state<Mode>('signin');
  let username = $state('');
  let email = $state('');
  let password = $state('');
  let passwordAgain = $state('');
  let code = $state('');
  /** The server has said the account needs a code. Shown from then on. */
  let codeNeeded = $state(false);
  let signupCode = $state('');
  let recoveryKey = $state('');
  let busy = $state(false);
  let error = $state<string | null>(null);
  /** The address field has been typed in and not been left yet. */
  let typingAddress = $state(false);
  /** Why the server said nothing about itself. Belongs to the address, so
   *  filling in the rest of the form leaves it up. */
  let serverInfoError = $state<string | null>(null);
  let syncing = $state(false);
  /** Apart from `error`, which the form for signing in shows, too. */
  let syncError = $state<string | null>(null);
  let lastReport = $state<SyncReport | null>(null);
  let checkingUrl = $state(false);
  let checkUrlStatus = $state<string | null>(null);
  let checkUrlOk = $state(false);
  let checkUrlError = $state<string | null>(null);
  let checkUrlRevision = 0;
  let checkUrlButton = $state<HTMLButtonElement | null>(null);
  /** What the server said about itself, for the signup form. Null until
   *  asked, and again when it could not be asked. */
  let serverInfo = $state<ServerInfo | null>(null);

  const serverType = $derived(
    (getSettingValue('account.serverType') as string | undefined) ??
      'local-only'
  );
  /** Raw input as the user typed it — kept verbatim so the field
   *  doesn't fight them mid-typing. The submit path uses the
   *  normalised value below. */
  const serverUrlInput = $derived(
    (getSettingValue('account.serverUrl') as string | undefined) ?? ''
  );
  /** Result of running the raw input through the normaliser:
   *  canonical origin URL when parseable, plus an inline error
   *  string when the user typed something we can't accept. */
  const serverUrlValidation = $derived(normalizeServerUrl(serverUrlInput));
  /** Null for an empty field, which is "not yet configured": the prompt
   *  below, not an error. */
  const serverUrlCheck = checkedField(() => serverUrlValidation.error);

  const serverReady = $derived(
    inBrowser
      ? Boolean(hosted)
      : serverType === 'managed' ||
          (serverType === 'self-hosted' &&
            serverUrlValidation.url.length > 0 &&
            serverUrlValidation.error === null)
  );

  const target = $derived<ServerTarget>(
    inBrowser
      ? { serverType: 'self-hosted', serverUrl: hosted?.url, remember }
      : {
          serverType: serverType as ServerType,
          serverUrl:
            serverType === 'self-hosted' ? serverUrlValidation.url : undefined
        }
  );
  /** The server the form signs in to. */
  const formServerUrl = $derived(
    inBrowser
      ? (hosted?.url ?? '')
      : serverType === 'managed'
        ? MANAGED_SERVER_URL
        : serverUrlValidation.url
  );

  const checkingSign = waitSign(() => !authSession.initialised);

  const newPassword = newPasswordCheck(
    () => (mode === 'signin' ? '' : password),
    () => passwordAgain
  );

  /** A server that takes anyone needs no code. One this app could not ask
   *  gets the field anyway, left optional. */
  const signupCodeShown = $derived(
    serverInfo?.signup !== 'open' || signupCode.trim().length > 0
  );
  const signupCodeRequired = $derived(
    serverInfo !== null && serverInfo.signup !== 'open'
  );
  /** What is in the code field, if it is an invite link and not a code. A
   *  link is good on one server, so it only counts for the one above. */
  const signupLink = $derived(
    mode === 'signup' ? parseInviteLink(signupCode) : null
  );
  const signupLinkElsewhere = $derived(
    signupLink !== null && !sameServer(signupLink.serverUrl, formServerUrl)
  );

  /** Everything the form asks for is there. Whether it is right is said on
   *  leaving a field and on submitting. */
  const canSubmit = $derived.by(() => {
    if (busy || username.trim().length === 0) return false;
    if (!serverReady && !serverUrlValidation.error) return false;
    switch (mode) {
      case 'signin':
        return password.length > 0;
      case 'signup':
        return (
          newPassword.filled &&
          email.trim().length > 0 &&
          !signupLinkElsewhere &&
          (!signupCodeRequired || signupCode.trim().length > 0)
        );
      case 'recover':
        return newPassword.filled && recoveryKey.trim().length > 0;
    }
  });

  // Re-check whenever the settings dialog opens — covers the case where
  // a different window signed in or logged out while this one was idle.
  $effect(() => {
    if (settingsDialog.open) void refreshAuthSession();
  });

  // The signup form asks for a code only where the server wants one, so
  // it has to ask the server first. Asked again when the address changes,
  // but not while it is typed: a part of an address can be one, too.
  $effect(() => {
    if (mode !== 'signup' || !serverReady || typingAddress) {
      serverInfo = null;
      serverInfoError = null;
      return;
    }
    const asked = target;
    serverInfoError = null;
    let stale = false;
    accountServerInfo(asked)
      .then((info) => {
        if (!stale) serverInfo = info;
      })
      .catch((err) => {
        if (stale) return;
        serverInfo = null;
        serverInfoError = describeRefusal(err);
      });
    return () => {
      stale = true;
    };
  });

  function switchMode(next: Mode) {
    mode = next;
    error = null;
    password = '';
    passwordAgain = '';
    code = '';
    codeNeeded = false;
  }

  /** The browser does not reload on signing in or out, so a notice of the
   *  last change stays up and replaces the one before. */
  function notify(id: string, title: string, message: string) {
    clearNotificationsByKind('account');
    upsertNotification({
      id: `account:${id}`,
      kind: 'account',
      widgetType: 'generic',
      createdAt: Date.now(),
      data: { title, message }
    });
  }

  /** Persist the cleaned-up URL back so the next time the user opens
   *  settings they see the form the app actually uses. Only after the
   *  server accepted something: a network failure or wrong password
   *  doesn't prove the URL was right, and rewriting on failure would
   *  feel intrusive. */
  async function keepNormalizedUrl() {
    // The browser has no field: its server is the one that hosts it. The
    // editors read the address from the setting to open a note's room.
    if (inBrowser) {
      if (hosted) await setSettingValue('account.serverUrl', hosted.url);
      return;
    }
    const normalizedUrl = serverUrlValidation.url;
    if (
      serverType !== 'self-hosted' ||
      !normalizedUrl ||
      normalizedUrl === serverUrlInput.trim()
    ) {
      return;
    }
    try {
      await setSettingValue('account.serverUrl', normalizedUrl);
    } catch (err) {
      console.warn('[auth] persist normalized server URL', err);
    }
  }

  /** Point the form at the server an invite link belongs to. */
  async function useLinkServer() {
    if (!signupLink) return;
    try {
      if (sameServer(signupLink.serverUrl, MANAGED_SERVER_URL)) {
        await setSettingValue('account.serverType', 'managed');
      } else {
        await setSettingValue('account.serverType', 'self-hosted');
        await setSettingValue('account.serverUrl', signupLink.serverUrl);
      }
    } catch (err) {
      console.warn('[auth] use the server of an invite link', err);
    }
  }

  /** The server asked for a code: show the field and say so, as a prompt
   *  and not as a failure. */
  function askForCode(err: unknown): boolean {
    if (refusalReason(err) !== REASON_CODE_REQUIRED || codeNeeded) {
      return false;
    }
    codeNeeded = true;
    error = null;
    return true;
  }

  async function signIn() {
    const connectedTo = formServerUrl;
    await etebaseLogin({
      ...target,
      username: username.trim(),
      password,
      code: codeNeeded ? code : undefined
    });
    pullProgress.expect();
    notify(
      'signin',
      tUi('account.notify.signedIn.title'),
      tUiFormat('account.notify.signedIn.message', { server: connectedTo })
    );
    password = '';
    username = '';
    await keepNormalizedUrl();
  }

  async function signUp() {
    const created = await accountSignup({
      ...target,
      username: username.trim(),
      email: email.trim(),
      password,
      // The field takes either. A link also joins what it leads to.
      signupCode: signupLink === null ? signupCode : undefined,
      inviteLink: signupLink === null ? undefined : signupCode.trim()
    });
    // Only an invited account has something to get.
    pullProgress.expect(signupLink !== null);
    await keepNormalizedUrl();
    pendingReveal.current = created;
  }

  async function recover() {
    const recovered = await accountRecover({
      ...target,
      username: username.trim(),
      recoveryKey,
      newPassword: password,
      code: codeNeeded ? code : undefined
    });
    pullProgress.expect();
    await keepNormalizedUrl();
    pendingReveal.current = recovered;
  }

  async function submit() {
    if (!canSubmit) return;
    typingAddress = false;
    serverUrlCheck.tell();
    newPassword.tell();
    if (!serverReady || (mode !== 'signin' && !newPassword.good)) return;
    busy = true;
    error = syncError = null;
    try {
      if (mode === 'signin') await signIn();
      else if (mode === 'signup') await signUp();
      else await recover();
    } catch (err) {
      if (!askForCode(err)) error = describeSignInRefusal(err);
    } finally {
      busy = false;
    }
  }

  /** The key is stored: take the session over, which reloads the window. */
  function finishReveal() {
    const revealed = pendingReveal.current;
    if (!revealed) return;
    pendingReveal.current = null;
    password = '';
    passwordAgain = '';
    recoveryKey = '';
    adoptSession(revealed.session);
  }

  async function signOut() {
    busy = true;
    error = syncError = null;
    try {
      // A notification, since the form may give way to another panel now.
      if (await etebaseLogout())
        notify(
          'signout',
          tUi('account.notify.signOutIncomplete.title'),
          tUi('account.notify.signOutIncomplete.message')
        );
      else
        notify(
          'signout',
          tUi('account.notify.signedOut.title'),
          tUi('account.notify.signedOut.message')
        );
      lastReport = null;
    } catch (err) {
      error = describeRefusal(err);
    } finally {
      busy = false;
    }
  }

  // The next sync may start elsewhere: on the schedule, or from the notice.
  onMount(() => {
    const listening = listen(TauriEventName.SyncCompleted, ({ report }) => {
      if (syncError === null) return;
      syncError = null;
      lastReport = report;
    });
    return () => void listening.then((unlisten) => unlisten());
  });

  async function triggerSync() {
    if (syncing) return;
    syncing = true;
    error = syncError = null;
    try {
      lastReport = await runSync();
    } catch (err) {
      syncError = describeRefusal(err);
    } finally {
      syncing = false;
    }
  }

  /** Two-way binding for the URL input. We can't `bind:value` against a
   *  `$derived` (it's read-only by design), so the input drives
   *  setSettingValue and reads back through the same derived store. */
  function onServerUrlInput(event: Event): void {
    const target = event.currentTarget as HTMLInputElement;
    checkUrlRevision += 1;
    checkingUrl = false;
    checkUrlStatus = null;
    checkUrlOk = false;
    checkUrlError = null;
    typingAddress = true;
    void setSettingValue('account.serverUrl', target.value);
  }

  async function checkUrl() {
    if (
      busy ||
      checkingUrl ||
      serverType !== 'self-hosted' ||
      !serverUrlValidation.url ||
      serverUrlValidation.error
    ) {
      return;
    }
    const revision = ++checkUrlRevision;
    const url = serverUrlValidation.url;
    const isCurrent = () =>
      revision === checkUrlRevision &&
      serverType === 'self-hosted' &&
      url === serverUrlValidation.url;
    checkingUrl = true;
    checkUrlError = null;
    checkUrlStatus = null;
    checkUrlOk = false;
    try {
      const result = await checkEtebaseServerUrl(url);
      if (!isCurrent()) return;
      checkUrlOk = result.ok;
      checkUrlStatus = result.ok
        ? tUiFormat('account.server.replied', { url: result.url })
        : tUiFormat('account.server.unhealthy', {
            status: result.status,
            url: result.url
          });
    } catch (err) {
      if (isCurrent()) checkUrlError = describeRefusal(err);
    } finally {
      if (revision === checkUrlRevision) checkingUrl = false;
    }
  }
</script>

{#each accountProblems() as problem (problem.id)}
  <div
    class="mb-2 rounded-md border border-warning-border bg-warning-subtle [overflow-wrap:anywhere]"
    data-account-problem={problem.kind}
  >
    <GenericNotificationWidget notification={problem} onAccountPage />
  </div>
{/each}

<div
  class="min-w-0 rounded-md border border-border bg-muted/40 p-3 text-sm [overflow-wrap:anywhere]"
>
  {#if pendingReveal.current}
    <SecretReveal
      title={tUi('account.reveal.recoveryKey.title')}
      explanation={tUi('account.reveal.recoveryKey.explanation')}
      lines={[pendingReveal.current.recoveryKey]}
      file={recoveryKeyFile(
        pendingReveal.current.recoveryKey,
        pendingReveal.current.session
      )}
      onDone={finishReveal}
    />
  {:else if !authSession.initialised || checkingSign.shown}
    <div class="flex h-4 items-center gap-2 text-xs text-muted-foreground">
      {#if checkingSign.shown}
        <Loader2 class="size-3.5 animate-spin" />
        {tUi('account.session.checking')}
      {/if}
    </div>
  {:else if authSession.current}
    <div class="grid grid-cols-1 gap-2">
      <div>
        <div class="text-xs uppercase tracking-wide text-muted-foreground">
          {tUi('account.session.signedIn')}
        </div>
        <div class="mt-1 font-medium" data-testid="account-username">
          {authSession.current.username}
        </div>
        <div
          class="mt-0.5 truncate font-mono text-xs text-muted-foreground"
          use:tooltip={authSession.current.server_url}
        >
          {authSession.current.server_url}
        </div>
      </div>
      <div class="flex flex-wrap items-center gap-2 pt-1">
        <Button
          size="sm"
          onclick={triggerSync}
          disabled={syncing || busy}
          busy={syncing}
          busyLabel={tUi('account.session.syncing')}
        >
          <RefreshCw class="mr-1.5 size-3.5" />
          {tUi('account.session.syncNow')}
        </Button>
        <Button
          size="sm"
          variant="destructive"
          onclick={signOut}
          disabled={busy || syncing}
          {busy}
          busyLabel={tUi('account.session.loggingOut')}
        >
          <LogOut class="mr-1.5 size-3.5" />
          {tUi('account.session.logOut')}
        </Button>
      </div>
      <!-- In the app, signing out does not wait for a sync. -->
      <SyncWait pending={inBrowser && busy} />
      {#if lastReport && !syncError && !error}
        <p class="text-xs text-muted-foreground">
          {summariseSyncReport(lastReport)}
        </p>
      {/if}
      {#if syncError ?? error}
        <FieldError>{syncError ?? error}</FieldError>
      {/if}
    </div>
  {:else if inBrowser && hosted === undefined}
    <p class="text-xs text-muted-foreground">
      {tUi('account.browser.checking')}
    </p>
  {:else if inBrowser && hosted === null}
    <p class="text-xs text-muted-foreground" data-testid="account-unavailable">
      {tUi('account.browserUnavailable')}
    </p>
  {:else}
    <div>
      <form
        class="grid grid-cols-1 gap-2"
        data-testid="account-form"
        data-mode={mode}
        oninput={() => (error = null)}
        onsubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        {#if inBrowser}
          <div class="grid gap-1">
            <span class={FIELD_LABEL_CLASS}>{tUi('account.server.label')}</span>
            <div
              class="flex h-8 items-center rounded-md border border-input bg-background/40 px-2 font-mono text-xs text-muted-foreground"
              data-testid="account-browser-server"
            >
              {formServerUrl}
            </div>
          </div>
        {:else if serverType === 'self-hosted'}
          <div class="grid gap-1">
            <label class={FIELD_LABEL_CLASS} for={serverUrlId}
              >{tUi('account.serverUrl')}</label
            >
            <div class="flex gap-2">
              <input
                id={serverUrlId}
                type="text"
                inputmode="url"
                autocomplete="url"
                autocapitalize="none"
                spellcheck="false"
                aria-label={tUi('account.serverUrl')}
                aria-invalid={serverUrlCheck.shown !== null}
                aria-describedby={serverUrlCheck.shown
                  ? `${uid}-server-problem`
                  : undefined}
                value={serverUrlInput}
                oninput={onServerUrlInput}
                onblur={(event) => {
                  typingAddress = false;
                  if (!leftForButton(event)) serverUrlCheck.tell();
                  if (event.relatedTarget !== checkUrlButton) void checkUrl();
                }}
                placeholder="https://collab.example.com"
                disabled={busy}
                class="h-8 min-w-0 flex-1 rounded-md border border-input bg-background px-2 font-mono text-xs focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-60"
              />
              <Button
                bind:ref={checkUrlButton}
                type="button"
                size="icon"
                variant="secondary"
                class="shrink-0"
                aria-label={tUi(
                  checkingUrl
                    ? 'account.server.checking'
                    : 'account.server.check'
                )}
                title={tUi('account.server.check')}
                aria-busy={checkingUrl}
                onclick={checkUrl}
                disabled={busy ||
                  checkingUrl ||
                  !serverUrlValidation.url ||
                  serverUrlValidation.error !== null}
              >
                {#if checkingUrl}
                  <Loader2 class="size-4 animate-spin" />
                {:else}
                  <RefreshCw class="size-4" />
                {/if}
              </Button>
            </div>
            {#if serverUrlCheck.shown}
              <FieldError id="{uid}-server-problem">
                {serverUrlCheck.shown}
              </FieldError>
            {/if}
            <div role="status" class="text-xs">
              {#if checkUrlError || (checkUrlStatus && !checkUrlOk)}
                <FieldError role={undefined}>
                  {checkUrlError ?? checkUrlStatus}
                </FieldError>
              {:else if checkUrlStatus}
                <p class="flex items-start gap-1 text-muted-foreground">
                  <CheckCircle2 class="mt-0.5 size-3.5 shrink-0 text-primary" />
                  <span>{checkUrlStatus}</span>
                </p>
              {/if}
            </div>
          </div>
        {:else if serverType === 'managed'}
          <div class="grid gap-1">
            <span class={FIELD_LABEL_CLASS}>{tUi('account.server.label')}</span>
            <div
              class="flex h-8 items-center rounded-md border border-input bg-background/40 px-2 font-mono text-xs text-muted-foreground"
              use:tooltip={tUi('account.managedHint')}
            >
              {tUiFormat('account.server.managed', { url: MANAGED_SERVER_URL })}
            </div>
          </div>
        {/if}

        {#if mode === 'signup'}
          <p class="text-xs text-muted-foreground">
            {tUi('account.signup.explanation')}
          </p>
        {:else if mode === 'recover'}
          <p class="text-xs text-muted-foreground">
            {tUi('account.recover.explanation')}
          </p>
        {/if}

        <label class="grid gap-1">
          <span class={FIELD_LABEL_CLASS}>{tUi('account.username')}</span>
          <input
            type="text"
            autocomplete="username"
            autocapitalize="none"
            spellcheck="false"
            aria-label={tUi('account.username')}
            bind:value={username}
            disabled={busy}
            class={FIELD_CLASS}
          />
        </label>

        {#if mode === 'signup'}
          <label class="grid gap-1">
            <span class={FIELD_LABEL_CLASS}>{tUi('account.email')}</span>
            <input
              type="email"
              autocomplete="email"
              aria-label={tUi('account.email')}
              bind:value={email}
              placeholder="you@example.com"
              disabled={busy}
              class={FIELD_CLASS}
            />
          </label>
        {/if}

        {#if mode === 'recover'}
          <label class="grid gap-1">
            <span class={FIELD_LABEL_CLASS}>{tUi('account.recoveryKey')}</span>
            <textarea
              rows="2"
              autocomplete="off"
              autocapitalize="characters"
              spellcheck="false"
              aria-label={tUi('account.recoveryKey')}
              bind:value={recoveryKey}
              placeholder="ABCD-EFGH-…"
              disabled={busy}
              class="min-w-0 w-full resize-none rounded-md border border-input bg-background px-2 py-1 font-mono text-xs focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-60"
            ></textarea>
          </label>
        {/if}

        <label class="grid gap-1">
          <span class={FIELD_LABEL_CLASS}>
            {tUi(
              mode === 'recover' ? 'account.newPassword' : 'account.password'
            )}
          </span>
          <input
            type="password"
            autocomplete={mode === 'signin'
              ? 'current-password'
              : 'new-password'}
            aria-label={tUi(
              mode === 'recover' ? 'account.newPassword' : 'account.password'
            )}
            bind:value={password}
            aria-invalid={newPassword.tooShort !== null}
            aria-describedby={newPassword.tooShort
              ? `${uid}-password-problem`
              : undefined}
            onblur={newPassword.left}
            disabled={busy}
            class={FIELD_CLASS}
          />
          {#if newPassword.tooShort}
            <FieldError id="{uid}-password-problem">
              {newPassword.tooShort}
            </FieldError>
          {/if}
        </label>

        {#if mode !== 'signin'}
          <label class="grid gap-1">
            <span class={FIELD_LABEL_CLASS}>{tUi('account.passwordAgain')}</span
            >
            <input
              type="password"
              autocomplete="new-password"
              aria-label={tUi('account.passwordAgain')}
              bind:value={passwordAgain}
              aria-invalid={newPassword.mismatch !== null}
              aria-describedby={newPassword.mismatch
                ? `${uid}-repeat-problem`
                : undefined}
              onblur={newPassword.left}
              disabled={busy}
              class={FIELD_CLASS}
            />
            {#if newPassword.mismatch}
              <FieldError id="{uid}-repeat-problem">
                {newPassword.mismatch}
              </FieldError>
            {/if}
          </label>
        {/if}

        {#if mode === 'signup' && signupCodeShown}
          <label class="grid gap-1">
            <span class={FIELD_LABEL_CLASS}>{tUi('account.signupCode')}</span>
            <input
              type="text"
              autocomplete="off"
              autocapitalize="characters"
              spellcheck="false"
              aria-label={tUi('account.signupCode')}
              bind:value={signupCode}
              disabled={busy}
              class="{FIELD_CLASS} font-mono"
            />
            {#if !signupLinkElsewhere}
              <span class="text-xs text-muted-foreground">
                {tUi(
                  signupLink
                    ? 'account.signupLink.hint'
                    : 'account.signupCode.hint'
                )}
              </span>
            {/if}
          </label>
          <!-- Outside the label, so the button is not part of the field's
               name and a click on it does not land in the field. -->
          {#if signupLinkElsewhere && signupLink}
            <div class="grid gap-1" data-testid="signup-link-elsewhere">
              <FieldError>
                {tUiFormat('account.signupLink.elsewhere', {
                  server: serverName(signupLink.serverUrl)
                })}
              </FieldError>
              <!-- A browser talks to the server that hosts it alone. -->
              {#if !inBrowser}
                <button
                  type="button"
                  class="justify-self-start text-xs text-primary underline-offset-2 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
                  disabled={busy}
                  onclick={() => void useLinkServer()}
                >
                  {tUiFormat('account.signupLink.useServer', {
                    server: serverName(signupLink.serverUrl)
                  })}
                </button>
              {/if}
            </div>
          {/if}
        {/if}

        {#if codeNeeded && mode !== 'signup'}
          <label class="grid gap-1">
            <span class={FIELD_LABEL_CLASS}>{tUi('account.code')}</span>
            <!-- svelte-ignore a11y_autofocus -->
            <input
              type="text"
              inputmode="numeric"
              autocomplete="one-time-code"
              autofocus
              aria-label={tUi('account.code')}
              bind:value={code}
              disabled={busy}
              class="{FIELD_CLASS} font-mono"
            />
            <span class="text-xs text-muted-foreground">
              {tUi('account.code.hint')}
            </span>
          </label>
        {/if}

        {#if inBrowser}
          <label class="flex items-start gap-2 text-xs">
            <input
              type="checkbox"
              class="mt-0.5"
              bind:checked={remember}
              disabled={busy}
              data-testid="account-remember"
            />
            <span class="grid gap-0.5">
              <span>{tUi('account.remember')}</span>
              {#if !remember}
                <span class="text-muted-foreground">
                  {tUi('account.remember.hint')}
                </span>
              {/if}
            </span>
          </label>
        {/if}

        <div class="flex flex-wrap items-center justify-between gap-3 pt-1">
          <Button
            type="submit"
            size="sm"
            disabled={!canSubmit}
            {busy}
            busyLabel={tUi(`account.${mode}.busy`)}
          >
            {tUi(`account.${mode}.submit`)}
          </Button>
          {#if error ?? serverInfoError}
            <FieldError data-testid="account-error">
              {error ?? serverInfoError}
            </FieldError>
          {:else if !inBrowser && serverType === 'self-hosted' && !serverUrlInput.trim()}
            <span class="text-xs text-muted-foreground">
              {tUi('account.server.enterFirst')}
            </span>
          {/if}
        </div>

        <div class="flex flex-wrap gap-x-4 gap-y-1 pt-1 text-xs">
          {#if mode === 'signin'}
            <button
              type="button"
              class="text-muted-foreground underline underline-offset-2 hover:text-foreground"
              onclick={() => switchMode('signup')}
              disabled={busy}
            >
              {tUi('account.mode.signup')}
            </button>
            <button
              type="button"
              class="text-muted-foreground underline underline-offset-2 hover:text-foreground"
              onclick={() => switchMode('recover')}
              disabled={busy}
            >
              {tUi('account.mode.recover')}
            </button>
          {:else}
            <button
              type="button"
              class="text-muted-foreground underline underline-offset-2 hover:text-foreground"
              onclick={() => switchMode('signin')}
              disabled={busy}
            >
              {tUi('account.mode.signin')}
            </button>
          {/if}
        </div>
      </form>
    </div>
  {/if}
</div>
