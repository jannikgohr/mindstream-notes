import { isKnownNoteKind, parsePluginNoteKind } from '$lib/api/notes';
import { pluginById } from '$lib/plugins/registry.svelte';
import { resolvePluginString } from '$lib/plugins/plugin-i18n';
import { tUi } from '$lib/settings/i18n.svelte';

/**
 * The name of a note kind in the filters. The notes of a plugin that is
 * switched off or gone are still searched, so their kind keeps its label, or
 * shows its ID when no manifest on this device names it.
 */
export function kindLabel(kind: string): string {
  if (isKnownNoteKind(kind)) return tUi(`search.kind.${kind}`);
  const owner = parsePluginNoteKind(kind);
  const contribution =
    owner &&
    pluginById(owner.pluginId)?.manifest.contributes.noteKinds?.find(
      (entry) => entry.id === owner.localKindId
    );
  return contribution
    ? resolvePluginString(owner.pluginId, contribution.labelKey)
    : kind.replace(/^plugin\./, '');
}
