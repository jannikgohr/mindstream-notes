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
  import FieldError from '$lib/components/FieldError.svelte';
  import { Button } from '$lib/components/ui/button';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { newPasswordCheck } from './field-checks.svelte';
  import { describeRefusal, refusalReason } from './refusal';
  import { FIELD_CLASS, FIELD_LABEL_CLASS } from './styles';

  interface Props {
    overview: SecurityOverview;
    onChanged: () => void;
  }

  let { overview, onChanged }: Props = $props();

  const uid = $props.id();
  let open = $state(false);
  let currentPassword = $state('');
  let password = $state('');
  let passwordAgain = $state('');
  let code = $state('');
  let busy = $state(false);
  let error = $state<string | null>(null);
  let wrongPassword = $state<string | null>(null);
  let changed = $state(false);

  const newPassword = newPasswordCheck(
    () => password,
    () => passwordAgain
  );

  const canSubmit = $derived(
    !busy &&
      currentPassword.length > 0 &&
      newPassword.filled &&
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
    newPassword.tell();
    if (!newPassword.good) return;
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
        oninput={() => (error = null)}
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
            aria-describedby={wrongPassword ? `${uid}-current` : undefined}
            bind:value={currentPassword}
            oninput={() => (wrongPassword = null)}
            disabled={busy}
            class={FIELD_CLASS}
          />
          {#if wrongPassword}
            <FieldError id="{uid}-current">{wrongPassword}</FieldError>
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
            aria-invalid={newPassword.tooShort !== null}
            aria-describedby={newPassword.tooShort ? `${uid}-new` : undefined}
            onblur={newPassword.left}
            disabled={busy}
            class={FIELD_CLASS}
          />
          {#if newPassword.tooShort}
            <FieldError id="{uid}-new">{newPassword.tooShort}</FieldError>
          {/if}
        </label>
        <label class="grid gap-1">
          <span class={FIELD_LABEL_CLASS}>{tUi('account.passwordAgain')}</span>
          <input
            type="password"
            autocomplete="new-password"
            aria-label={tUi('account.passwordAgain')}
            bind:value={passwordAgain}
            aria-invalid={newPassword.mismatch !== null}
            aria-describedby={newPassword.mismatch
              ? `${uid}-repeat`
              : undefined}
            onblur={newPassword.left}
            disabled={busy}
            class={FIELD_CLASS}
          />
          {#if newPassword.mismatch}
            <FieldError id="{uid}-repeat">{newPassword.mismatch}</FieldError>
          {/if}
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
        {#if error}
          <FieldError>{error}</FieldError>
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
