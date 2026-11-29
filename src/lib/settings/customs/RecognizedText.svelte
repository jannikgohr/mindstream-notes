<script lang="ts">
  /**
   * Settings → Search: this device's active handwriting recognizer, shown
   * whenever one is enabled, and the way to remove recognized text from
   * every note. The choice is per vault and device and does not sync.
   */
  import { onDestroy } from 'svelte';
  import { Button } from '$lib/components/ui/button';
  import { alert, confirm } from '$lib/components/confirm-dialog.svelte';
  import { listen, TauriEventName } from '$lib/api/events';
  import { toErrorMessage } from '$lib/api/errors';
  import {
    inkActiveRecognizer,
    inkRemoveRecognizedText,
    inkSetActiveRecognizer
  } from '$lib/api/plugin-jobs';
  import { allPlugins } from '$lib/plugins/registry.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import SettingSelect from '../SettingSelect.svelte';

  const NONE = '';

  let active = $state<string | null>(null);
  let busy = $state(false);

  const recognizers = $derived(
    allPlugins().filter(
      (p) => p.enabled && p.granted.includes('ink.writeRecognizedText')
    )
  );

  async function refresh() {
    active = await inkActiveRecognizer().catch(() => null);
  }
  void refresh();
  const unlisten = listen(TauriEventName.PluginsChanged, () => void refresh());
  onDestroy(() => void unlisten.then((stop) => stop()));

  async function choose(next: string) {
    await inkSetActiveRecognizer(next === NONE ? null : next);
    await refresh();
  }

  async function remove() {
    busy = true;
    try {
      const counted = await inkRemoveRecognizedText(false);
      if (counted.notes === 0 && counted.readOnly === 0) {
        await alert({
          title: tUi('data.recognizedText.remove.none.title'),
          message: tUi('data.recognizedText.remove.none.message')
        });
        return;
      }
      const ok = await confirm({
        title: tUi('data.recognizedText.remove.confirm.title'),
        message: tUi('data.recognizedText.remove.confirm.message').replace(
          '{notes}',
          String(counted.notes)
        ),
        confirmLabel: tUi('data.recognizedText.remove.confirm.button'),
        destructive: true
      });
      if (!ok) return;
      const removed = await inkRemoveRecognizedText(true);
      await refresh();
      if (removed.readOnly > 0)
        await alert({
          title: tUi('data.recognizedText.remove.readOnly.title'),
          message: tUi('data.recognizedText.remove.readOnly.message').replace(
            '{notes}',
            String(removed.readOnly)
          )
        });
    } catch (err) {
      await alert({
        title: tUi('data.recognizedText.remove.failed'),
        message: toErrorMessage(err)
      });
    } finally {
      busy = false;
    }
  }
</script>

<div class="mt-2 space-y-3">
  {#if recognizers.length > 0}
    <div class="flex items-center justify-between gap-3">
      <span class="text-sm">{tUi('data.recognizedText.active')}</span>
      <SettingSelect
        settingId="data.recognizedText"
        value={active ?? NONE}
        options={[NONE, ...recognizers.map((p) => p.manifest.id)]}
        labelFor={(id) =>
          id === NONE
            ? tUi('data.recognizedText.none')
            : (recognizers.find((p) => p.manifest.id === id)?.manifest.name ??
              id)}
        onChange={(next) => void choose(next)}
        ariaLabel={tUi('data.recognizedText.active')}
      />
    </div>
  {/if}
  <div class="flex items-center justify-between gap-3">
    <span class="text-xs text-muted-foreground">
      {tUi('data.recognizedText.remove.description')}
    </span>
    <Button
      variant="destructive"
      size="sm"
      disabled={busy}
      onclick={() => void remove()}
    >
      {tUi('data.recognizedText.remove.button')}
    </Button>
  </div>
</div>
