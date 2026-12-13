<script lang="ts">
  /**
   * Setting a new password from a device that is signed in. The current
   * password and, where there is one, a second factor are asked for, so
   * whoever picks up an unlocked device cannot take the account over. The
   * server checks both. A forgotten password goes through the recovery key
   * on the sign-in form.
   */
  import { Loader2 } from '@lucide/svelte';
  import {
    accountChangePassword,
    type SecurityOverview
  } from '$lib/api/account';
  import { Button } from '$lib/components/ui/button';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { describeRefusal, refusalReason } from './refusal';
  import {
    FIELD_CLASS,
    FIELD_LABEL_CLASS,
    MIN_PASSWORD_LENGTH
  } from './styles';

  interface Props {
    overview: SecurityOverview;
    onChanged: () => void;
  }

  let { overview, onChanged }: Props = $props();

  let open = $state(false);
  let currentPassword = $state('');
  let password = $state('');
  let passwordAgain = $state('');
  let code = $state('');
  let busy = $state(false);
  let error = $state<string | null>(null);
  let wrongPassword = $state<string | null>(null);
  let changed = $state(false);

  const problem = $derived.by(() => {
    if (password.length === 0) return null;
    if (password.length < MIN_PASSWORD_LENGTH) {
      return tUiFormat('account.password.tooShort', {
        count: MIN_PASSWORD_LENGTH
      });
    }
    if (passwordAgain.length > 0 && password !== passwordAgain) {
      return tUi('account.password.mismatch');
    }
    return null;
  });

  const canSubmit = $derived(
    !busy &&
      currentPassword.length > 0 &&
      password.length >= MIN_PASSWORD_LENGTH &&
      password === passwordAgain &&
      (!overview.authenticator || code.trim().length > 0)
  );

  function close() {
    open = false;
    currentPassword = '';
    password = '';
    passwordAgain = '';
    code = '';
    error = null;
    wrongPassword = null;
  }

  async function submit() {
    if (!canSubmit) return;
    busy = true;
    error = null;
    wrongPassword = null;
    try {
      await accountChangePassword(currentPassword, password, code);
      close();
      changed = true;
      onChanged();
    } catch (err) {
      if (refusalReason(err) === 'login_bad_signature') {
        wrongPassword = describeRefusal(err);
      } else {
        error = describeRefusal(err);
      }
    } finally {
      busy = false;
    }
  }
</script>

<div class="grid gap-2" data-testid="account-password">
  <div>
    <div class="text-sm font-medium">{tUi('account.password')}</div>
    <p class="text-xs text-muted-foreground">
      {tUi(
        changed
          ? 'account.password.changed'
          : 'account.password.changeExplanation'
      )}
    </p>
  </div>

  {#if !open}
    <div>
      <Button
        size="sm"
        variant="secondary"
        onclick={() => {
          open = true;
          changed = false;
        }}
      >
        {tUi('account.password.change')}
      </Button>
    </div>
  {:else}
    <div class="rounded-md border border-border bg-background/60 p-3">
      <form
        class="grid gap-2"
        onsubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <label class="grid gap-1">
          <span class={FIELD_LABEL_CLASS}>
            {tUi('account.currentPassword')}
          </span>
          <input
            type="password"
            autocomplete="current-password"
            aria-label={tUi('account.currentPassword')}
            aria-invalid={wrongPassword !== null}
            bind:value={currentPassword}
            disabled={busy}
            class={FIELD_CLASS}
          />
          {#if wrongPassword}
            <span class="text-xs text-destructive">{wrongPassword}</span>
          {/if}
          {#if overview.recoveryKey}
            <span class="text-xs text-muted-foreground">
              {tUi('account.password.forgot')}
            </span>
          {/if}
        </label>
        <label class="grid gap-1">
          <span class={FIELD_LABEL_CLASS}>{tUi('account.newPassword')}</span>
          <input
            type="password"
            autocomplete="new-password"
            aria-label={tUi('account.newPassword')}
            bind:value={password}
            disabled={busy}
            class={FIELD_CLASS}
          />
        </label>
        <label class="grid gap-1">
          <span class={FIELD_LABEL_CLASS}>{tUi('account.passwordAgain')}</span>
          <input
            type="password"
            autocomplete="new-password"
            aria-label={tUi('account.passwordAgain')}
            bind:value={passwordAgain}
            disabled={busy}
            class={FIELD_CLASS}
          />
        </label>
        {#if overview.authenticator}
          <label class="grid gap-1">
            <span class={FIELD_LABEL_CLASS}>{tUi('account.code')}</span>
            <input
              type="text"
              inputmode="numeric"
              autocomplete="one-time-code"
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
        {#if problem || error}
          <p class="text-xs text-destructive">{problem ?? error}</p>
        {/if}
        <div class="flex flex-wrap items-center gap-2">
          <Button type="submit" size="sm" disabled={!canSubmit}>
            <span class="inline-flex items-center">
              {#if busy}
                <Loader2 class="mr-1.5 size-3.5 animate-spin" />
              {/if}
              {tUi('account.password.change')}
            </span>
          </Button>
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onclick={close}
            disabled={busy}
          >
            {tUi('account.cancel')}
          </Button>
        </div>
      </form>
    </div>
  {/if}
</div>
