<script lang="ts">
  /**
   * Themed replacement for `window.confirm`. One instance lives in the
   * root layout; everything else calls `confirm()` from
   * `./confirm-dialog.svelte.ts` to pop the dialog and await a boolean.
   *
   * Queue + imperative API are in the sibling .svelte.ts file (see the
   * comment there for why); this file is just the visual shell.
   */

  import { useNavOverlay } from '$lib/mobile/state.svelte';
  import { Loader2 } from '@lucide/svelte';
  import { AlertDialog } from 'bits-ui';
  import { Button } from '$lib/components/ui/button';
  import { openExternalUrl } from '$lib/api/external-url';
  import CopyDetailsButton from './CopyDetailsButton.svelte';
  import { confirmQueue } from './confirm-dialog.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';

  // The head of the queue is the dialog we render right now. When the
  // user dismisses it (resolves the promise), we slice it off and the
  // next one — if any — slides into place.
  const current = $derived(confirmQueue.items[0] ?? null);

  // Seconds left before the confirm button unlocks. 0 = enabled. Reset
  // and re-armed whenever the dialog at the head of the queue changes.
  let countdown = $state(0);

  $effect(() => {
    const item = current;
    countdown = 0;
    if (!item || item.infoOnly) return;
    const secs = item.confirmDelaySeconds ?? 0;
    if (secs <= 0) return;
    countdown = secs;
    const handle = setInterval(() => {
      countdown -= 1;
      if (countdown <= 0) {
        countdown = 0;
        clearInterval(handle);
      }
    }, 1000);
    return () => clearInterval(handle);
  });

  function resolveWith(answer: boolean) {
    const item = confirmQueue.items[0];
    if (!item || item.busy) return;
    confirmQueue.items = confirmQueue.items.slice(1);
    item.resolve(answer);
  }

  // The app's shortcuts listen on the document, also behind a dialog.
  function holdKeys(event: KeyboardEvent) {
    if (!current?.busy) return;
    event.stopPropagation();
    if (event.key === 'Tab') event.preventDefault();
  }

  // Keyed on the item, so each queued dialog gets its own Back level.
  useNavOverlay(
    () => current,
    () => resolveWith(false)
  );
</script>

<svelte:window onkeydowncapture={holdKeys} />

<AlertDialog.Root
  open={current !== null}
  onOpenChange={(open: boolean) => {
    // Treat Escape / outside-tap as cancel.
    if (!open) resolveWith(false);
  }}
>
  <AlertDialog.Portal>
    <!--
      z-[400] (vs the rest of the app's z-50 modals) so the confirm/alert
      dialog is always painted above any open Dialog — including the
      Settings dialog, which would otherwise win the tie because
      bits-ui re-asserts the open Dialog's stack when a sibling portal
      mounts. This is intentional: confirm/alert is the *blocking*
      modal — by definition the user can't act on anything else until
      they dismiss it, so it owns the topmost paint slot.
    -->
    <AlertDialog.Overlay
      class="fixed inset-0 z-[400] bg-scrim backdrop-blur-sm data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0"
    />
    <AlertDialog.Content
      class="fixed left-1/2 top-1/2 z-[400] w-[min(420px,92vw)] -translate-x-1/2 -translate-y-1/2 rounded-lg border border-border bg-card p-5 text-card-foreground shadow-xl [overflow-wrap:anywhere] focus:outline-none"
    >
      {#if current}
        <AlertDialog.Title
          class="flex items-center gap-2 text-base font-semibold"
        >
          {#if current.busy}
            <Loader2 class="size-4 animate-spin" aria-hidden="true" />
          {/if}
          {current.title}
        </AlertDialog.Title>
        {#if current.message || current.warning}
          <AlertDialog.Description class="mt-2 text-sm text-muted-foreground">
            {current.message}
            {#if current.warning}
              <p
                class="mt-3 rounded-md border border-warning-border bg-warning-subtle px-3 py-2 text-warning"
              >
                {current.warning}
              </p>
            {/if}
          </AlertDialog.Description>
        {/if}
        {#if current.link}
          {@const link = current.link}
          <a
            href={link.href}
            class="mt-3 inline-block text-sm text-primary underline underline-offset-2"
            onclick={(event) => {
              event.preventDefault();
              void openExternalUrl(link.href);
            }}
          >
            {link.label}
          </a>
        {/if}

        {#if !current.busy}
          <div class="mt-5 flex flex-wrap justify-end gap-2">
            {#if current.infoOnly}
              <!-- Info-only mode (`alert()` callers): single button. We
                   still resolve the queue's `resolve(true)` so the
                   alert() wrapper's promise settles; the value is
                   discarded by that wrapper. -->
              <AlertDialog.Action onclick={() => resolveWith(true)}>
                {#snippet child({ props })}
                  <Button variant="default" {...props}>
                    {current.confirmLabel ?? tUi('dialog.ok')}
                  </Button>
                {/snippet}
              </AlertDialog.Action>
            {:else}
              <AlertDialog.Cancel onclick={() => resolveWith(false)}>
                {#snippet child({ props })}
                  <Button variant="ghost" {...props}>
                    {current.cancelLabel ?? tUi('dialog.cancel')}
                  </Button>
                {/snippet}
              </AlertDialog.Cancel>
              <AlertDialog.Action
                disabled={countdown > 0}
                onclick={() => resolveWith(true)}
              >
                {#snippet child({ props })}
                  <Button
                    variant={current.destructive ? 'destructive' : 'default'}
                    {...props}
                    disabled={countdown > 0}
                  >
                    {countdown > 0
                      ? `${current.confirmLabel ?? tUi('dialog.confirm')} (${countdown})`
                      : (current.confirmLabel ?? tUi('dialog.confirm'))}
                  </Button>
                {/snippet}
              </AlertDialog.Action>
            {/if}
            {#if current.problem}
              <!-- Last, so that the dialog does not open with it focused. -->
              <CopyDetailsButton
                class="order-first mr-auto"
                problem={{
                  ...current.problem,
                  message: `${current.title}\n${current.message ?? ''}`
                }}
              />
            {/if}
          </div>
        {/if}
      {/if}
    </AlertDialog.Content>
  </AlertDialog.Portal>
</AlertDialog.Root>
