const openDrawings = new Map<string, () => readonly string[]>();

/** Lets the note's Export menu read what is selected in an open drawing. */
export function trackDrawingSelection(
  noteId: string,
  selectedIds: () => readonly string[]
): () => void {
  openDrawings.set(noteId, selectedIds);
  return () => {
    if (openDrawings.get(noteId) === selectedIds) openDrawings.delete(noteId);
  };
}

export function drawingSelection(noteId: string): string[] {
  return [...(openDrawings.get(noteId)?.() ?? [])];
}
