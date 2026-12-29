<script module lang="ts">
  import { SvelteSet } from 'svelte/reactivity';

  /** Actions still at work. Outlives the dialog, which can close meanwhile. */
  const runningActions = new SvelteSet<string>();
</script>

<script lang="ts">
  /**
   * Renders one row of the settings dialog: label + optional description
   * on the left, the control on the right (or full-width below for
   * multiline / custom). Reads/writes through the store so all the
   * binding plumbing happens in one place.
   */
  import { onDestroy, type Component } from 'svelte';
  import { CircleHelp, Eye, EyeOff, Loader2 } from '@lucide/svelte';
  import { waitSign } from '$lib/wait-sign.svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { pushToast } from '$lib/components/toast.svelte';
  import FieldError from '$lib/components/FieldError.svelte';
  import { Button } from '$lib/components/ui/button';
  import { authSession } from '$lib/api/auth.svelte';
  import { isCommandError, toErrorMessage } from '$lib/api/errors';
  import {
    getSettingValue,
    isModified,
    isPending,
    setSettingValue,
    resetSettingValue
  } from './store.svelte';
  import {
    CUSTOM_COMPONENT_LOADERS,
    INFO_VALUES,
    SETTING_ACTIONS
  } from './registry.svelte';
  import { tDescription, tLabel, tUi, tUiFormat, tValue } from './i18n.svelte';
  import { notesUnread } from '$lib/sync/pull-progress.svelte';
  import { trashPaused } from '$lib/trash/notice.svelte';
  import { TRASH_RETENTION } from '$lib/trash/setting';
  import SettingSelect from './SettingSelect.svelte';
  import PickerSelect from './PickerSelect.svelte';
  import { folderOptions, noteOptions, tagOptions } from './pickers.svelte';
  import type {
    ButtonSetting,
    CustomSetting,
    MultiSelectSetting,
    NumericSetting,
    PathSetting,
    SelectSetting,
    Setting,
    TextSetting
  } from './types';

  interface Props {
    setting: Setting;
    searchQuery?: string;
    /** Save during a slider drag and while typing, for a view beside it. */
    live?: boolean;
    /**
     * Local slider position, available to previews without saving the setting.
     * Keeps the label live and the modified/reset controls stable during a
     * drag. Cleared on change so the stored value takes over on release.
     */
    sliderPreview?: number | null;
    /**
     * For a narrow panel: the control goes under its label, as on a phone,
     * and the description becomes the label's tooltip.
     */
    compact?: boolean;
  }
  let {
    setting,
    searchQuery = '',
    live = false,
    compact = false,
    sliderPreview = $bindable<number | null>(null)
  }: Props = $props();

  const label = $derived(tLabel('settings', setting.id));
  const description = $derived(
    setting.id === TRASH_RETENTION && authSession.current !== null
      ? tUi('data.trashRetention.account')
      : setting.id === TRASH_RETENTION && trashPaused.on
        ? tUi('data.trashRetention.signedOut')
        : tDescription('settings', setting.id)
  );
  const value = $derived(getSettingValue(setting.id));
  /** Changed from the default and worth offering to undo. */
  const modified = $derived(
    setting.resettable !== false && isModified(setting.id)
  );
  const pending = $derived(isPending(setting.id));
  const pendingSign = waitSign(() => pending);
  /** What is being typed into a text field. Saved when the field is left. */
  let textDraft = $state<string | null>(null);
  const warning = $derived(
    setting.type === 'text'
      ? (setting.warning?.(textDraft ?? value) ?? null)
      : null
  );

  /** The choices to render for a select/radio/multi-select. */
  const visibleOptions = $derived.by<string[]>(() => {
    const opts = (setting as SelectSetting).options;
    return Array.isArray(opts) ? opts : [];
  });

  /** Lock the server-type radio while a session is live. Changing the
   *  server type out from under an authenticated session would put the
   *  app in an incoherent state (managed creds against a self-hosted
   *  flow or vice versa); the user has to sign out first. */
  const lockedBySession = $derived(
    setting.id === 'account.serverType' && authSession.current !== null
  );

  /**
   * `commit` is async because some bindings (autostart in particular)
   * round-trip through Tauri IPC. We don't await at the call site — the
   * `pending` flag is what surfaces the in-flight state to the user. Errors
   * are already logged inside the store; we swallow here so an exception
   * doesn't crash the dialog.
   */
  function commit(v: unknown) {
    void setSettingValue(setting.id, v).catch(() => {});
  }

  function reset() {
    textDraft = null;
    secretDraft = '';
    secretError = null;
    secretSaves++;
    void resetSettingValue(setting.id).catch(() => {});
  }

  function saveText() {
    const draft = textDraft;
    textDraft = null;
    if (draft !== null && draft !== (value ?? '')) commit(draft);
  }

  /** What is being typed into a secret, kept only until it is saved. */
  let secretDraft = $state('');
  let secretVisible = $state(false);
  let secretError = $state<unknown>(null);
  const secretProblem = $derived(
    secretError === null ? null : secretFailure(secretError)
  );
  /** Tells a save that a later one or a Clear has replaced it. */
  let secretSaves = 0;
  let closed = false;

  function secretFailure(error: unknown) {
    return isCommandError(error) && error.reason === 'keystore_unavailable'
      ? tUi('settings.secret.noKeystore')
      : tUiFormat('settings.secret.failed', { error: toErrorMessage(error) });
  }

  function saveSecret() {
    const draft = secretDraft;
    secretDraft = '';
    secretVisible = false;
    secretError = null;
    if (draft === '') return;
    const save = ++secretSaves;
    setSettingValue(setting.id, draft).catch((error) => {
      if (save !== secretSaves) return;
      if (closed) {
        pushToast(`${label}: ${secretFailure(error)}`, {
          variant: 'error',
          durationMs: 0
        });
        return;
      }
      secretError = error;
      // Typed anew meanwhile: that is saved next.
      if (secretDraft === '') secretDraft = draft;
    });
  }

  // Firefox and WebKit fire no blur when closing the settings removes a field.
  onDestroy(() => {
    closed = true;
    saveText();
    saveSecret();
  });

  async function fireAction(event: MouseEvent) {
    if (setting.type !== 'button' || !setting.actionId) return;
    const id = setting.actionId;
    const fn = SETTING_ACTIONS[id];
    if (!fn || runningActions.has(id)) return;
    // WebKit does not always focus buttons on pointer clicks. Establish the
    // action's trigger before a dialog snapshots where focus should return.
    if (event.currentTarget instanceof HTMLElement) event.currentTarget.focus();
    runningActions.add(id);
    try {
      await fn();
    } finally {
      runningActions.delete(id);
    }
  }

  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let customComponent = $state<Component<any> | null>(null);
  let customComponentId = $state<string | null>(null);
  let customLoadToken = 0;

  $effect(() => {
    const id = setting.type === 'custom' ? setting.customId : null;
    customComponent = null;
    customComponentId = id;

    if (!id) return;
    const loader = CUSTOM_COMPONENT_LOADERS[id];
    if (!loader) return;

    const token = ++customLoadToken;
    void loader()
      .then((component) => {
        if (token === customLoadToken) customComponent = component;
      })
      .catch((err) => {
        if (token === customLoadToken) {
          console.error('[settings] failed to load custom component', id, err);
        }
      });

    return () => {
      customLoadToken++;
      customComponent = null;
    };
  });
</script>

<!-- On phones only a switch stays beside its label; every other control
     goes under it at full width, so long names and descriptions keep the
     row instead of wrapping word by word. -->
<div
  class="grid items-start gap-x-4 {compact
    ? 'gap-y-1 py-2'
    : 'gap-y-2 py-3'} {setting.type === 'toggle'
    ? 'grid-cols-[1fr_auto]'
    : compact
      ? 'grid-cols-1'
      : 'grid-cols-1 desk:grid-cols-[1fr_auto]'}"
>
  <!-- Custom and segmented settings take the full row, so their control
       ends on the same right edge as the switches and pickers. -->
  <div
    class="min-w-0"
    class:col-span-full={setting.type === 'custom' || setting.type === 'radio'}
  >
    <div class="flex items-center gap-2">
      <span
        class="text-sm font-medium"
        use:tooltip={compact ? description : undefined}>{label}</span
      >
      {#if modified}
        <span
          class="inline-block size-1.5 rounded-full bg-primary"
          use:tooltip={tUi('modified')}
          aria-label={tUi('modified')}
        ></span>
      {/if}
      {#if setting.help && compact}
        <button
          type="button"
          class="-my-1 rounded-md p-1 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          aria-label={tUi('help')}
          use:tooltip={tUi('help')}
          onclick={setting.help}
        >
          <CircleHelp class="size-3.5" />
        </button>
      {/if}
    </div>
    {#if description && !compact}
      <p class="mt-0.5 text-xs text-muted-foreground">{description}</p>
    {/if}
    {#if setting.help && !compact}
      <button
        type="button"
        class="mt-0.5 text-xs text-primary underline underline-offset-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        onclick={setting.help}>{tUi('help')}</button
      >
    {/if}
    {#if warning}
      <FieldError class="mt-1" role="status">{warning}</FieldError>
    {/if}
    {#if secretProblem}
      <FieldError id="{setting.id}-problem" class="mt-1">
        {secretProblem}
      </FieldError>
    {/if}

    <!--
      The discriminated-union narrowing inside these `{:else if}` branches
      is correct as far as the Svelte/TS compiler is concerned, but the
      WebStorm Svelte plugin doesn't follow it and flags every type-specific
      property access as "unresolved". Aliasing `setting` to its concrete
      type via `{@const}` gives the IDE a single type to look at — the cast
      is a no-op at runtime because the `setting.type === 'X'` guard above
      already proved it.
    -->
    {#if setting.type === 'radio'}
      {@const s = setting as SelectSetting}
      <!-- One segmented track: the options share a border and the chosen one
           is filled with a brand tint, so the choice reads as state in both
           themes rather than as a focus ring. -->
      <div
        class="mt-2 flex w-full gap-0.5 rounded-md border border-border bg-muted p-0.5 desk:inline-flex desk:w-auto desk:flex-wrap"
      >
        {#each visibleOptions as opt (opt)}
          <!--
            No tooltip here: a tooltip would only ever be wanted while the
            button is disabled (lockedBySession), but disabled controls
            receive no pointer/focus events so it could never show. The
            same hint is already rendered as the visible paragraph below.
          -->
          <button
            type="button"
            disabled={lockedBySession}
            aria-pressed={value === opt}
            class="min-h-11 flex-auto rounded-[calc(var(--radius)-4px)] px-2.5 py-1.5 text-[13px] leading-tight transition-colors desk:min-h-0 desk:flex-none desk:whitespace-nowrap desk:px-3 desk:py-1 desk:text-xs focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-60 {value ===
            opt
              ? 'bg-accent-brand/15 font-medium text-accent-brand shadow-sm'
              : 'text-muted-foreground hover:text-foreground'}"
            onclick={() => commit(opt)}
          >
            {tValue(s.id, opt)}
          </button>
        {/each}
      </div>
      {#if lockedBySession}
        <p class="mt-1 text-xs text-muted-foreground">
          {tUi('account.serverType.locked')}
        </p>
      {/if}
    {:else if setting.type === 'multi-select'}
      {@const s = setting as MultiSelectSetting}
      <div class="mt-2 flex flex-wrap gap-1.5">
        {#each visibleOptions as opt (opt)}
          {@const arr = (
            Array.isArray(value) ? (value as string[]) : []
          ) as string[]}
          {@const selected = arr.includes(opt)}
          <button
            type="button"
            class="rounded-md border border-border px-3 py-1 text-xs transition-colors hover:bg-accent {selected
              ? 'border-ring bg-accent text-accent-foreground'
              : 'bg-background text-foreground'}"
            onclick={() =>
              commit(selected ? arr.filter((x) => x !== opt) : [...arr, opt])}
          >
            {tValue(s.id, opt)}
          </button>
        {/each}
      </div>
    {:else if setting.type === 'custom'}
      {@const s = setting as CustomSetting}
      {@const C = customComponent}
      <div class="mt-2">
        {#if C}
          <C {searchQuery} />
        {:else if customComponentId && CUSTOM_COMPONENT_LOADERS[customComponentId]}
          <div class="flex items-center text-xs text-muted-foreground">
            <Loader2 class="size-3 animate-spin" aria-label={tUi('loading')} />
          </div>
        {:else}
          <p class="text-xs text-destructive">
            Missing custom component: {s.customId}
          </p>
        {/if}
      </div>
    {:else if setting.type === 'info'}
      {@const v = INFO_VALUES[setting.id]?.() ?? '—'}
      <p class="mt-1 font-mono text-xs text-muted-foreground">{v}</p>
    {/if}
  </div>

  <!-- Right-side compact controls. -->
  <div
    class="flex items-center gap-2 pt-0.5"
    class:hidden={setting.type === 'custom' ||
      (setting.type === 'radio' && !pendingSign.shown)}
  >
    {#if pendingSign.shown}
      <Loader2
        class="size-3.5 animate-spin text-muted-foreground"
        aria-label={tUi('saving')}
      />
    {/if}
    {#if setting.type === 'toggle'}
      <button
        type="button"
        role="switch"
        aria-checked={value === true}
        aria-busy={pending}
        aria-label={label}
        disabled={pending}
        onclick={() => commit(!value)}
        class="relative inline-flex h-7 w-12 shrink-0 cursor-pointer items-center rounded-full before:absolute before:-inset-2 before:content-[''] desk:h-5 desk:w-9 desk:before:hidden border border-transparent transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:cursor-wait disabled:opacity-60 {value
          ? 'bg-accent-brand'
          : 'bg-input'}"
      >
        <!-- On, the switch takes the accent like the sliders and segments. -->
        <span
          class="pointer-events-none block size-6 rounded-full shadow-sm ring-0 transition-transform desk:size-4 {value
            ? 'translate-x-5.5 bg-white desk:translate-x-4.5'
            : 'translate-x-0.5 bg-background'}"
        ></span>
      </button>
    {:else if setting.type === 'secret'}
      <!--
        The stored value never comes back to the page; in the app the
        backend only says whether one is set.
      -->
      {@const saved =
        value === true || (typeof value === 'string' && value !== '')}
      <div class="flex w-full items-center gap-1.5 desk:w-auto">
        <!-- Focus moving to the eye stays inside, so showing a draft does not save it. -->
        <div
          class="relative min-w-0 flex-1 desk:flex-none"
          onfocusout={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget as Node | null))
              saveSecret();
          }}
        >
          <input
            type={secretVisible ? 'text' : 'password'}
            bind:value={secretDraft}
            oninput={() => (secretError = null)}
            onkeydown={(e) => {
              if (e.key === 'Enter') saveSecret();
            }}
            placeholder={saved ? tUi('settings.secret.saved') : ''}
            autocomplete="off"
            spellcheck="false"
            aria-label={label}
            aria-invalid={secretProblem !== null}
            aria-describedby={secretProblem
              ? `${setting.id}-problem`
              : undefined}
            class="h-11 w-full rounded-md border border-input bg-background pl-2 pr-9 text-sm desk:h-8 desk:w-44 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          />
          <!-- A pointer press would take focus from the field and save the draft. -->
          <button
            type="button"
            class="absolute inset-y-0 right-0 flex w-9 items-center justify-center rounded-r-md text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            aria-label={secretVisible
              ? tUi('settings.secret.hide')
              : tUi('settings.secret.show')}
            use:tooltip={secretVisible
              ? tUi('settings.secret.hide')
              : tUi('settings.secret.show')}
            onmousedown={(e) => e.preventDefault()}
            onclick={() => (secretVisible = !secretVisible)}
          >
            {#if secretVisible}
              <EyeOff class="size-4" aria-hidden="true" />
            {:else}
              <Eye class="size-4" aria-hidden="true" />
            {/if}
          </button>
        </div>
        {#if saved}
          <!-- As with the eye: a draft in the field is dropped, not saved. -->
          <Button
            variant="ghost"
            size="sm"
            onmousedown={(e: MouseEvent) => e.preventDefault()}
            onclick={reset}
          >
            {tUi('settings.secret.clear')}
          </Button>
        {/if}
      </div>
    {:else if setting.type === 'text'}
      {@const s = setting as TextSetting}
      <input
        type="text"
        value={textDraft ?? (value as string | undefined) ?? ''}
        oninput={(e) => {
          textDraft = (e.currentTarget as HTMLInputElement).value;
          if (live) saveText();
        }}
        onchange={saveText}
        onblur={saveText}
        placeholder={s.placeholder ?? ''}
        minlength={s.minLength}
        maxlength={s.maxLength}
        pattern={s.pattern}
        class="h-11 w-full rounded-md border border-input bg-background px-2 text-sm desk:h-8 desk:w-56 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      />
    {:else if setting.type === 'number'}
      {@const s = setting as NumericSetting}
      <input
        type="number"
        value={(value as number | undefined) ?? ''}
        oninput={(e) =>
          commit(Number((e.currentTarget as HTMLInputElement).value))}
        min={s.min}
        max={s.max}
        step={s.step}
        class="h-11 w-24 rounded-md border border-input bg-background px-2 text-sm tabular-nums desk:h-8 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      />
    {:else if setting.type === 'slider'}
      {@const s = setting as NumericSetting}
      {@const storeVal = (value as number | undefined) ?? s.min ?? 0}
      {@const display = sliderPreview ?? storeVal}
      <div class="flex w-full items-center gap-2 desk:w-auto">
        <!--
          min/max/step come BEFORE value so the browser doesn't clamp the
          initial value against the default 0..100 range (which would pin
          any value > 100 to the left end of the track on first paint).
        -->
        <input
          type="range"
          aria-label={label}
          min={s.min}
          max={s.max}
          step={s.step}
          value={display}
          oninput={(e) => {
            sliderPreview = Number((e.currentTarget as HTMLInputElement).value);
            if (live) commit(sliderPreview);
          }}
          onchange={(e) => {
            const v = Number((e.currentTarget as HTMLInputElement).value);
            sliderPreview = null;
            commit(v);
          }}
          style:--fill="{(
            ((display - (s.min ?? 0)) / ((s.max ?? 100) - (s.min ?? 0))) *
            100
          ).toFixed(1)}%"
          class="setting-range -my-3 h-11 min-w-0 flex-1 cursor-pointer desk:my-0 desk:h-5 desk:w-44 desk:flex-none"
        />
        <span
          class="w-12 text-right text-xs tabular-nums text-muted-foreground"
        >
          {display}{s.unit ?? ''}
        </span>
      </div>
    {:else if setting.type === 'select'}
      {@const s = setting as SelectSetting}
      <SettingSelect
        settingId={s.id}
        value={(value as string | undefined) ?? ''}
        options={visibleOptions}
        onChange={commit}
        ariaLabel={label}
        class="h-11 w-full desk:h-8 desk:w-44"
      />
    {:else if setting.type === 'folder'}
      <PickerSelect
        value={(value as string | undefined) ?? ''}
        items={folderOptions(typeof value === 'string' ? value : '')}
        onChange={commit}
        unsetLabel={tUi('picker.none')}
        searchLabel={tUi('picker.search')}
        noItemsLabel={notesUnread() ?? tUi('picker.noFolders')}
        ariaLabel={label}
      />
    {:else if setting.type === 'tag'}
      <PickerSelect
        value={typeof value === 'string' ? value : ''}
        items={tagOptions(typeof value === 'string' ? value : '')}
        onChange={commit}
        unsetLabel={tUi('picker.none')}
        searchLabel={tUi('picker.search')}
        noItemsLabel={notesUnread() ?? tUi('picker.noTags')}
        ariaLabel={label}
      />
    {:else if setting.type === 'note'}
      <PickerSelect
        value={(value as string | undefined) ?? ''}
        items={noteOptions(typeof value === 'string' ? value : '')}
        onChange={commit}
        unsetLabel={tUi('picker.none')}
        searchLabel={tUi('picker.search')}
        noItemsLabel={notesUnread() ?? tUi('picker.noNotes')}
        ariaLabel={label}
      />
    {:else if setting.type === 'color'}
      <div class="flex items-center gap-2">
        <input
          type="color"
          aria-label={label}
          value={(value as string | undefined) ?? '#000000'}
          oninput={(e) => commit((e.currentTarget as HTMLInputElement).value)}
          class="size-7 cursor-pointer rounded border border-border bg-background"
        />
        <span class="font-mono text-xs text-muted-foreground">
          {(value as string | undefined) ?? '#000000'}
        </span>
      </div>
    {:else if setting.type === 'path'}
      {@const s = setting as PathSetting}
      <input
        type="text"
        value={(value as string | undefined) ?? ''}
        oninput={(e) => commit((e.currentTarget as HTMLInputElement).value)}
        placeholder={s.mode === 'directory'
          ? '/path/to/folder'
          : '/path/to/file'}
        class="h-11 w-full rounded-md border border-input bg-background px-2 font-mono text-xs desk:h-8 desk:w-56 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      />
    {:else if setting.type === 'keybinding'}
      <input
        type="text"
        value={(value as string | undefined) ?? ''}
        oninput={(e) => commit((e.currentTarget as HTMLInputElement).value)}
        placeholder={tUi('hotkeys.placeholder')}
        class="h-8 w-32 rounded-md border border-input bg-background px-2 text-center font-mono text-xs focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      />
    {:else if setting.type === 'button'}
      {@const s = setting as ButtonSetting}
      {@const running = runningActions.has(s.actionId ?? '')}
      <!-- Not `disabled`: the action's dialogs return the focus to it. -->
      <Button
        variant={s.variant ?? 'default'}
        size="sm"
        busy={running}
        aria-disabled={running}
        class="aria-disabled:cursor-wait aria-disabled:opacity-60"
        onclick={fireAction}
      >
        {label}
      </Button>
    {/if}

    {#if modified && setting.type !== 'button' && setting.type !== 'info' && setting.type !== 'custom'}
      <!-- A pointer press would take focus from a field and save its draft. -->
      <button
        type="button"
        class="rounded-md p-1 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground disabled:cursor-wait disabled:opacity-60"
        use:tooltip={tUi('reset')}
        aria-label={tUi('reset')}
        disabled={pending}
        onmousedown={(e) => e.preventDefault()}
        onclick={reset}
      >
        <svg
          xmlns="http://www.w3.org/2000/svg"
          width="14"
          height="14"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M3 12a9 9 0 1 0 9-9 9.74 9.74 0 0 0-6.74 2.74L3 8" />
          <path d="M3 3v5h5" />
        </svg>
      </button>
    {/if}
  </div>
</div>
