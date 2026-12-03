/**
 * Notes a sync replaced with a copy in this window's lifetime, old id to
 * new. A save that an editor captured under the old id goes to the copy,
 * so nothing typed is lost. Kept in memory only: links do not follow.
 */
const replaced = new Map<string, string>();

export function rememberReplacedNote(oldId: string, newId: string): void {
  replaced.set(oldId, newId);
}

/** The id a save of `id` goes to. */
export function currentNoteId(id: string): string {
  let current = id;
  const seen = new Set<string>();
  while (replaced.has(current) && !seen.has(current)) {
    seen.add(current);
    current = replaced.get(current)!;
  }
  return current;
}
