/** Whether a folder is in the trash, itself or through a folder above it.
 *  Walks the current tree without hanging on a corrupt parent cycle. */
export function ancestorIsTrash(
  parentId: string | null,
  collections: Record<
    string,
    { parent_collection_id: string | null; trashed?: boolean }
  >
): boolean {
  const seen = new Set<string>();
  let current = parentId;
  while (current) {
    if (seen.has(current)) return false;
    seen.add(current);
    const collection = collections[current];
    if (collection?.trashed) return true;
    current = collection?.parent_collection_id ?? null;
  }
  return false;
}
