<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import {
    FOLIO_EDITOR,
    loadNoteKindComponent
  } from './note-editor/lazy-components';
  import { tree } from '$lib/stores/tree.svelte';
  import { pluginById, pluginNoteKind } from '$lib/plugins/registry.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import LoadingCover from './LoadingCover.svelte';
  import OpenedEditor, { type Opened } from './OpenedEditor.svelte';
  import { waitSign } from '$lib/wait-sign.svelte';

  interface Props {
    noteId: string;
    noteKind: string | null | undefined;
    /** What a caller that loaded the note itself read of its version. */
    newerVersion?: boolean;
    /** The same of whether it is a Folio note. */
    folio?: boolean;
  }

  let {
    noteId,
    noteKind,
    newerVersion: loadedNewer = false,
    folio: loadedFolio = false
  }: Props = $props();

  let opened = $state.raw<Opened | null>(null);
  let loadError = $state<string | null>(null);
  const loadingSign = waitSign(() => !opened && !loadError);
  let loadToken = 0;
  let destroyed = false;

  // Both props are funnelled through $derived so the effect below re-runs on
  // *value* changes only. A caller may read `noteKind` off a live note object
  // — MobileEditor passes `note.note_kind` straight out of `tree.notesById` —
  // and every autosave replaces that object wholesale. Reading the prop from
  // inside the effect would subscribe it to the object's identity, so each
  // save would re-run it, null out `opened`, and remount the editor,
  // stealing focus mid-keystroke. $derived compares with === and stops the
  // propagation when the kind string is unchanged.
  //
  // `noteId` is a dependency too: the lazy editors resolve their note once in
  // onMount and never react to the prop changing, so switching notes has to
  // remount even when both are the same kind.
  const currentNoteId = $derived(noteId);
  const currentKind = $derived(noteKind ?? tree.notesById[noteId]?.note_kind);
  // A note of a newer version, whatever its kind, opens in the Markdown
  // editor read-only, showing its body. A sync that converts an open note
  // remounts it.
  const newerVersion = $derived(
    tree.notesById[noteId]
      ? (tree.notesById[noteId].newer_version ?? false)
      : loadedNewer
  );
  // Converting a note to Folio or back remounts it in the other editor.
  const folio = $derived(
    tree.notesById[noteId]
      ? (tree.notesById[noteId].folio ?? false)
      : loadedFolio
  );
  // The same applies to the plugin registry. Every device-settings change
  // re-registers each plugin with a fresh object, and resolving any kind —
  // markdown included — scans all of them. Reduce that to the plugin owning
  // this kind and its manifest checksum, so only a real change of owner
  // remounts the editor.
  const pluginOwner = $derived.by(() => {
    const ref = pluginNoteKind(currentKind);
    if (!ref) return null;
    return `${ref.pluginId}:${pluginById(ref.pluginId)?.checksum ?? ''}`;
  });

  $effect(() => {
    const openedId = currentNoteId;
    const openedKind = currentKind;
    void pluginOwner;
    const kind = newerVersion
      ? 'markdown'
      : folio && currentKind === 'markdown'
        ? FOLIO_EDITOR
        : openedKind;
    const token = ++loadToken;
    opened = null;
    loadError = null;

    // The loader resolves the kind against the registry synchronously; keep
    // that read out of this effect's dependencies.
    void untrack(() => loadNoteKindComponent(kind))
      .then((component) => {
        if (destroyed || token !== loadToken) return;
        opened = {
          Editor: component as Opened['Editor'],
          noteId: openedId,
          noteKind: openedKind
        };
      })
      .catch((err) => {
        if (destroyed || token !== loadToken) return;
        console.error('[NoteKindRenderer] failed to load editor', err);
        loadError = tUi('editor.kind.loadFailed');
      });
  });

  onDestroy(() => {
    destroyed = true;
    loadToken += 1;
  });
</script>

{#if loadError}
  <div
    class="flex h-full items-center justify-center p-6 text-sm text-destructive"
  >
    {loadError}
  </div>
{:else if loadingSign.shown}
  <div class="relative h-full">
    <LoadingCover label={tUi('editor.kind.loading')} />
  </div>
{:else if opened}
  {#key opened}
    <OpenedEditor {opened} />
  {/key}
{/if}
