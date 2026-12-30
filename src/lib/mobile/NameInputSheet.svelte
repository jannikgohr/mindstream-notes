<script lang="ts">
  import { useNavOverlay } from './state.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  /**
   * Bottom-sheet name input used by the mobile shell for note + folder
   * creation and renaming. Replaces window.prompt — that one renders as
   * a desktop alert with no theming, no keyboard awareness, and no
   * affordance for the surrounding sheet.
   *
   * Behaviour:
   *   - Auto-focuses the input on mount; if it has an initial value it's
   *     pre-selected so the user can replace it in one keystroke.
   *   - Enter submits; Escape closes. Save is disabled until the trimmed
   *     value is non-empty.
   *   - The sheet closes once the name is saved. When that fails it stays,
   *     with the name and the reason in it.
   *   - Backdrop tap or the X button closes the sheet without saving.
   *   - safe-bottom + safe-x padding so the sheet doesn't paint under
   *     the Android gesture bar with edge-to-edge enabled.
   *   - Rides on top of the soft keyboard. The sheet is `position: fixed`,
   *     and edge-to-edge Android keeps the layout viewport at full height
   *     when the keyboard opens, so `bottom: 0` alone leaves it underneath
   *     and the WebView pans the whole page to reveal the field.
   *   - Holds the app shell at full height while open. The shell normally
   *     shrinks to the visible area (see $lib/layout/app-height), which
   *     would rearrange the screen behind the scrim as the keyboard opens.
   */
  import { onMount, untrack } from 'svelte';
  import { X } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import { Input } from '$lib/components/ui/input';
  import { pushToast } from '$lib/components/toast.svelte';
  import { holdAppHeight, keyboardInset } from '$lib/layout/app-height';

  interface Props {
    /** Header label shown above the input. */
    title: string;
    /** Input placeholder. Defaults to the title. */
    placeholder?: string;
    /** Pre-filled value. Empty = create flow; non-empty = rename flow. */
    initialValue?: string;
    /** Confirm-button label. Defaults to the translated "Save". */
    submitLabel?: string;
    /** A line above the buttons, for what changed while the sheet is open. */
    notice?: string;
    /** Resolves to what to tell the user when the name could not be saved. */
    onSubmit: (name: string) => void | Promise<string | void>;
    onClose: () => void;
  }
  let {
    title,
    placeholder,
    initialValue = '',
    submitLabel,
    notice,
    onSubmit,
    onClose
  }: Props = $props();

  // Snapshot the initial value once at construction time so the onMount
  // focus/select call doesn't fight a later prop update. untrack() is
  // needed because $props() reads are otherwise reactive — without it
  // Svelte flags this as a stale capture.
  const startingValue = untrack(() => initialValue);
  let value = $state(startingValue);
  let inputEl: HTMLInputElement | null = $state(null);
  let keyboardOffset = $state(0);

  useNavOverlay(
    () => true,
    () => onClose()
  );
  const trimmed = $derived(value.trim());
  let saving = $state(false);
  let failure = $state<string | null>(null);
  let closed = false;
  // What went wrong was about the place it was created in before.
  $effect(() => {
    void notice;
    failure = null;
  });
  const canSubmit = $derived(trimmed.length > 0 && !saving);

  onMount(() => {
    // Hold before focusing: the hold has to be in place when the keyboard
    // starts to open.
    const releaseAppHeight = holdAppHeight();
    const syncKeyboardOffset = () => {
      keyboardOffset = keyboardInset();
    };
    syncKeyboardOffset();
    const vv = window.visualViewport;
    vv?.addEventListener('resize', syncKeyboardOffset);
    vv?.addEventListener('scroll', syncKeyboardOffset);
    window.addEventListener('resize', syncKeyboardOffset);

    // Focus inside a microtask so the sheet's mount animation doesn't
    // race the focus call and re-scroll the page on Android.
    queueMicrotask(() => {
      if (!inputEl) return;
      inputEl.focus();
      if (startingValue) inputEl.select();
    });

    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => {
      closed = true;
      window.removeEventListener('keydown', onKey);
      vv?.removeEventListener('resize', syncKeyboardOffset);
      vv?.removeEventListener('scroll', syncKeyboardOffset);
      window.removeEventListener('resize', syncKeyboardOffset);
      releaseAppHeight();
    };
  });

  async function submit() {
    if (!canSubmit) return;
    saving = true;
    failure = null;
    let failed: string | null;
    try {
      failed = (await onSubmit(trimmed)) ?? null;
    } finally {
      saving = false;
    }
    if (failed === null) {
      if (!closed) onClose();
    } else if (closed) pushToast(failed, { variant: 'error' });
    else failure = failed;
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault();
      void submit();
    }
  }
</script>

<button
  type="button"
  aria-label={tUi('mobile.cancel')}
  class="fixed inset-0 z-40 bg-scrim"
  onclick={onClose}
></button>

<div
  class="mobile-sheet safe-bottom safe-x fixed inset-x-0 z-50 flex flex-col rounded-t-xl border border-border bg-card shadow-2xl"
  style="bottom: {keyboardOffset}px;"
  role="dialog"
  aria-modal="true"
  aria-label={title}
>
  <header
    class="flex h-12 shrink-0 items-center justify-between border-b border-border px-3"
  >
    <span class="text-sm font-semibold">{title}</span>
    <Button
      variant="ghost"
      size="icon"
      onclick={onClose}
      title={tUi('mobile.cancel')}
      aria-label={tUi('mobile.cancel')}
    >
      <X class="size-5" />
    </Button>
  </header>

  <div class="flex flex-col gap-3 px-4 py-4">
    <Input
      bind:ref={inputEl}
      bind:value
      placeholder={placeholder ?? title}
      oninput={() => (failure = null)}
      onkeydown={onKeydown}
      readonly={saving}
      autocomplete="off"
      spellcheck="false"
      class="h-11 text-base"
    />
    <p
      class="text-sm text-muted-foreground wrap-anywhere empty:hidden"
      role="status"
    >
      {notice}
    </p>
    {#if failure !== null}
      <p class="text-sm text-destructive wrap-anywhere" role="alert">
        {failure}
      </p>
    {/if}

    <div class="flex justify-end gap-2">
      <Button variant="ghost" onclick={onClose}>{tUi('mobile.cancel')}</Button>
      <Button onclick={submit} disabled={!canSubmit}>
        {submitLabel ?? tUi('mobile.save')}
      </Button>
    </div>
  </div>
</div>
