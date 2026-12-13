import type { NoteKind, NoteSummary } from '$lib/api';
import { inkExporters } from './ink';
import { kanbanExporters } from './kanban';
import { markdownExporters } from './markdown';
import { freeformExporters, freeformSelectionExporters } from './freeform';
import { pdfExporters } from './pdf';
import { pluginExportersForNote } from './plugins';
import type { NoteExporter } from './types';

const EXPORTERS_BY_KIND: Partial<Record<NoteKind, NoteExporter[]>> = {
  markdown: markdownExporters,
  kanban: kanbanExporters,
  freeform: freeformExporters,
  ink: inkExporters,
  pdf: pdfExporters
};

export function exportersForNote(
  note: Pick<NoteSummary, 'id' | 'note_kind'> | null | undefined
): NoteExporter[] {
  if (!note) return [];
  return [
    ...(EXPORTERS_BY_KIND[note.note_kind] ?? []),
    ...(note.note_kind === 'freeform'
      ? freeformSelectionExporters(note.id)
      : []),
    ...pluginExportersForNote(note)
  ];
}

export type { NoteExporter };
