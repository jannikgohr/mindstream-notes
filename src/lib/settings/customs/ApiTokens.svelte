<script lang="ts">
  /**
   * The API tokens of this vault: what each may do, when it was made and
   * last used and when it ends, and making and revoking them.
   */
  import { KeyRound, Plus, X } from '@lucide/svelte';
  import { formatDeviceTime } from '$lib/account/devices';
  import { describeRefusal } from '$lib/account/refusal';
  import SecretReveal from '$lib/account/SecretReveal.svelte';
  import { FIELD_CLASS, FIELD_LABEL_CLASS } from '$lib/account/styles';
  import {
    createApiToken,
    listApiTokens,
    revokeApiToken,
    type ApiPermission,
    type ApiToken
  } from '$lib/api/local-api';
  import { confirm } from '$lib/components/confirm-dialog.svelte';
  import FieldError from '$lib/components/FieldError.svelte';
  import { Button } from '$lib/components/ui/button';
  import { folderPathLabel } from '$lib/notes/folder-path';
  import { i18n, tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { tree } from '$lib/stores/tree.svelte';
  import { shortName } from '$lib/utils';
  import PickerSelect from '../PickerSelect.svelte';
  import { folderOptions } from '../pickers.svelte';
  import SettingSelect from '../SettingSelect.svelte';
  import { settingsDialog } from '../store.svelte';
  import CopyButton from './CopyButton.svelte';

  const PERMISSIONS: ApiPermission[] = ['read', 'write', 'trash'];
  const LIFETIMES = ['30', '90', '365', 'never'] as const;
  type Lifetime = (typeof LIFETIMES)[number];
  const DAY_MS = 24 * 60 * 60 * 1000;

  let tokens = $state<ApiToken[] | null>(null);
  let error = $state<string | null>(null);
  let revoking = $state<string | null>(null);

  let step = $state<'idle' | 'form' | 'reveal'>('idle');
  let secret = $state('');
  let mcpUrl = $state('');
  let name = $state('');
  let permissions = $state<ApiPermission[]>(['read', 'write']);
  let wholeVault = $state(false);
  let folders = $state<string[]>([]);
  let lifetime = $state<Lifetime>('365');
  let creating = $state(false);

  /** The entry that agent programs keep for a server, as most of them read it. */
  const mcpEntry = $derived(
    JSON.stringify(
      {
        mcpServers: {
          mindstream: {
            url: mcpUrl,
            headers: { Authorization: `Bearer ${secret}` }
          }
        }
      },
      null,
      2
    )
  );

  const canCreate = $derived(
    name.trim() !== '' &&
      permissions.length > 0 &&
      (wholeVault || folders.length > 0)
  );

  async function load() {
    try {
      tokens = await listApiTokens();
      error = null;
    } catch (err) {
      error = describeRefusal(err);
    }
  }

  $effect(() => {
    if (settingsDialog.open) void load();
  });

  function open() {
    name = '';
    permissions = ['read', 'write'];
    wholeVault = false;
    folders = [];
    lifetime = '365';
    error = null;
    step = 'form';
  }

  async function create() {
    if (!canCreate || creating) return;
    creating = true;
    error = null;
    try {
      const made = await createApiToken({
        name,
        folders: wholeVault ? null : $state.snapshot(folders),
        permissions: PERMISSIONS.filter((p) => permissions.includes(p)),
        expires:
          lifetime === 'never' ? null : Date.now() + Number(lifetime) * DAY_MS
      });
      secret = made.secret;
      mcpUrl = made.mcp_url;
      step = 'reveal';
      await load();
    } catch (err) {
      error = describeRefusal(err);
    } finally {
      creating = false;
    }
  }

  async function revoke(token: ApiToken) {
    const sure = await confirm({
      title: tUiFormat('api.tokens.revokeTitle', {
        name: shortName(token.name)
      }),
      message: tUi('api.tokens.revokeMessage'),
      confirmLabel: tUi('api.tokens.revoke'),
      destructive: true
    });
    if (!sure) return;
    revoking = token.id;
    try {
      await revokeApiToken(token.id);
      await load();
    } catch (err) {
      error = describeRefusal(err);
    } finally {
      revoking = null;
    }
  }

  function folderLabel(id: string, was: string): string {
    return id in tree.collectionsById
      ? folderPathLabel(id, tree.collectionsById)
      : was;
  }

  function reach(token: ApiToken): string {
    if (!token.folders) return tUi('api.tokens.wholeVault');
    return token.folders.map((f) => folderLabel(f.id, f.name)).join(', ');
  }

  const expired = (token: ApiToken) =>
    token.expires !== null && token.expires <= Date.now();
  const time = (ms: number) => formatDeviceTime(ms / 1000, i18n.language);

  function toggle(permission: ApiPermission) {
    permissions = permissions.includes(permission)
      ? permissions.filter((p) => p !== permission)
      : [...permissions, permission];
  }
</script>

<div class="@container grid grid-cols-1 gap-2" data-testid="api-tokens">
  {#if tokens && tokens.length > 0}
    <ul class="grid grid-cols-1 gap-1.5">
      {#each tokens as token (token.id)}
        <li
          class="grid grid-cols-[auto_minmax(0,1fr)] items-center gap-x-3 gap-y-1 rounded-md border border-border bg-background/60 px-3 py-2 @md:grid-cols-[auto_minmax(0,1fr)_auto]"
          data-testid="api-token"
        >
          <KeyRound class="size-4 shrink-0 text-muted-foreground" />
          <div class="min-w-0 [overflow-wrap:anywhere]">
            <div class="flex flex-wrap items-center gap-2">
              <span class="min-w-0 text-sm">{token.name}</span>
              {#if expired(token)}
                <span
                  class="rounded-full bg-destructive/15 px-2 py-0.5 text-[10px] font-medium uppercase tracking-wide text-destructive"
                >
                  {tUi('api.tokens.expired')}
                </span>
              {/if}
            </div>
            <div class="text-xs text-muted-foreground">
              {reach(token)} · {token.permissions
                .map((p) => tUi(`api.permission.${p}.short`))
                .join(', ')}
            </div>
            <div class="text-xs text-muted-foreground">
              {tUiFormat('api.tokens.created', { time: time(token.created) })} ·
              {token.last_used === null
                ? tUi('api.tokens.neverUsed')
                : tUiFormat('api.tokens.lastUsed', {
                    time: time(token.last_used)
                  })} ·
              {token.expires === null
                ? tUi('api.tokens.neverExpires')
                : tUiFormat('api.tokens.expires', {
                    time: time(token.expires)
                  })}
            </div>
          </div>
          <Button
            class="col-start-2 -ml-3 justify-self-start @md:col-start-3 @md:ml-0"
            size="sm"
            variant="ghost"
            onclick={() => revoke(token)}
            disabled={revoking !== null}
            busy={revoking === token.id}
            aria-label={tUiFormat('api.tokens.revokeNamed', {
              name: token.name
            })}
          >
            {tUi('api.tokens.revoke')}
          </Button>
        </li>
      {/each}
    </ul>
  {:else if tokens && step === 'idle'}
    <p class="text-xs text-muted-foreground">{tUi('api.tokens.empty')}</p>
  {/if}

  {#if step === 'idle'}
    <div>
      <Button size="sm" variant="secondary" onclick={open}>
        <span class="inline-flex items-center">
          <Plus class="mr-1.5 size-3.5" />
          {tUi('api.tokens.new')}
        </span>
      </Button>
    </div>
  {:else if step === 'form'}
    <div class="rounded-md border border-border bg-background/60 p-3">
      <form
        class="grid gap-3"
        onsubmit={(e) => {
          e.preventDefault();
          void create();
        }}
      >
        <label class="grid gap-1">
          <span class={FIELD_LABEL_CLASS}>{tUi('api.tokens.name')}</span>
          <input
            bind:value={name}
            maxlength="100"
            placeholder={tUi('api.tokens.namePlaceholder')}
            disabled={creating}
            class={FIELD_CLASS}
          />
        </label>

        <fieldset class="grid gap-1.5" disabled={creating}>
          <legend class="{FIELD_LABEL_CLASS} mb-1">
            {tUi('api.tokens.permissions')}
          </legend>
          {#each PERMISSIONS as permission (permission)}
            <label class="flex items-center gap-2 text-sm">
              <input
                type="checkbox"
                class="accent-primary"
                checked={permissions.includes(permission)}
                onchange={() => toggle(permission)}
              />
              {tUi(`api.permission.${permission}`)}
            </label>
          {/each}
        </fieldset>

        <fieldset class="grid gap-1.5" disabled={creating}>
          <legend class="{FIELD_LABEL_CLASS} mb-1">
            {tUi('api.tokens.folders')}
          </legend>
          {#if !wholeVault}
            {#if folders.length > 0}
              <div class="flex flex-wrap gap-1.5">
                {#each folders as id (id)}
                  <span
                    class="inline-flex min-w-0 items-center gap-1 rounded-md border border-border px-2 py-1 text-xs [overflow-wrap:anywhere]"
                  >
                    {folderLabel(id, id)}
                    <Button
                      variant="ghost"
                      size="sm"
                      class="size-4 shrink-0 p-0"
                      onclick={() =>
                        (folders = folders.filter((f) => f !== id))}
                      aria-label={tUiFormat('api.tokens.removeFolder', {
                        folder: folderLabel(id, id)
                      })}
                    >
                      <X class="size-3" />
                    </Button>
                  </span>
                {/each}
              </div>
            {/if}
            <PickerSelect
              value=""
              items={folderOptions().filter((f) => !folders.includes(f.value))}
              onChange={(id) => {
                if (id) folders = [...folders, id];
              }}
              unsetLabel={tUi('api.tokens.addFolder')}
              searchLabel={tUi('api.tokens.searchFolders')}
              noItemsLabel={tUi('api.tokens.noFolders')}
              ariaLabel={tUi('api.tokens.addFolder')}
            />
          {/if}
          <label class="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              class="accent-primary"
              bind:checked={wholeVault}
            />
            {tUi('api.tokens.wholeVault')}
          </label>
          <p class="text-xs text-muted-foreground">
            {tUi(
              wholeVault
                ? 'api.tokens.wholeVaultExplanation'
                : 'api.tokens.foldersExplanation'
            )}
          </p>
        </fieldset>

        <div class="grid gap-1">
          <span class={FIELD_LABEL_CLASS}>{tUi('api.tokens.lifetime')}</span>
          <SettingSelect
            settingId="api.lifetime"
            value={lifetime}
            options={[...LIFETIMES]}
            labelFor={(option) =>
              tUi(`api.tokens.lifetime.${option as Lifetime}`)}
            onChange={(next) => (lifetime = next as Lifetime)}
            ariaLabel={tUi('api.tokens.lifetime')}
          />
        </div>

        <div class="flex flex-wrap gap-2">
          <Button type="submit" size="sm" disabled={!canCreate} busy={creating}>
            {tUi('api.tokens.create')}
          </Button>
          <Button
            type="button"
            size="sm"
            variant="ghost"
            disabled={creating}
            onclick={() => (step = 'idle')}
          >
            {tUi('api.tokens.cancel')}
          </Button>
        </div>
      </form>
    </div>
  {:else}
    <SecretReveal
      title={tUi('api.tokens.revealTitle')}
      explanation={tUi('api.tokens.revealExplanation')}
      lines={[secret]}
      onDone={() => {
        secret = '';
        step = 'idle';
      }}
    >
      <div class="grid gap-1.5 border-t border-border pt-2">
        <div class="text-sm font-medium">{tUi('api.tokens.agent')}</div>
        <p class="text-xs text-muted-foreground">
          {tUi('api.tokens.agentExplanation')}
        </p>
        <div class="flex flex-wrap items-center gap-2">
          <code
            class="select-all rounded-md border border-border bg-background px-2 py-1 font-mono text-xs"
            data-testid="api-mcp-url">{mcpUrl}</code
          >
          <CopyButton text={mcpUrl} />
          <CopyButton
            text={mcpEntry}
            label={tUi('api.tokens.copyEntry')}
            variant="secondary"
          />
        </div>
      </div>
    </SecretReveal>
  {/if}

  {#if error}
    <FieldError>{error}</FieldError>
  {/if}
</div>
