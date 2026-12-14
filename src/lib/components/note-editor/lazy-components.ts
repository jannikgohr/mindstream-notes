export type LazyNoteKind = string | null | undefined;

/** Not a note kind: a Markdown note kept as a Folio block tree. */
export const FOLIO_EDITOR = 'markdown:folio';
export type LazyNoteComponent = unknown;

type ComponentModule = {
  default: LazyNoteComponent;
};

type ComponentLoader = () => Promise<ComponentModule>;

const loaders = {
  markdown: () => import('$lib/components/NoteEditor.svelte'),
  folio: () => import('$lib/components/FolioNoteEditor.svelte'),
  freeform: () => import('$lib/components/FreeformNoteEditor.svelte'),
  ink: () => import('$lib/components/DrawingNoteEditor.svelte'),
  pdf: () => import('$lib/components/PdfDocumentEditor.svelte'),
  kanban: () => import('$lib/components/KanbanNoteEditor.svelte'),
  plugin: () => import('$lib/components/PluginDocumentNoteEditor.svelte'),
  unknown: () => import('$lib/components/UnknownNoteKindError.svelte')
} satisfies Record<string, ComponentLoader>;

export function noteKindLoader(kind: LazyNoteKind): ComponentLoader {
  if (pluginNoteKind(kind)) return loaders.plugin;
  switch (kind) {
    case 'markdown':
      return loaders.markdown;
    case FOLIO_EDITOR:
      return loaders.folio;
    case 'freeform':
      return loaders.freeform;
    case 'ink':
      return loaders.ink;
    case 'pdf':
      return loaders.pdf;
    case 'kanban':
      return loaders.kanban;
    default:
      return loaders.unknown;
  }
}

export async function loadNoteKindComponent(
  kind: LazyNoteKind
): Promise<LazyNoteComponent> {
  const mod = await noteKindLoader(kind)();
  return mod.default;
}
import { pluginNoteKind } from '$lib/plugins/registry.svelte';
