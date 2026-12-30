/**
 * Keep the items whose text contains `query`, ranked for a typeahead: the
 * whole text first, then prefix matches, earlier matches and shorter text.
 * Ties keep input order. The caller trims and lowercases `query`. An accent
 * matches however it is encoded, as in the search.
 */
export function rankSubstringMatches<T>(
  items: readonly T[],
  query: string,
  textOf: (item: T) => string,
  limit: number
): T[] {
  const wanted = query.normalize('NFC');
  const ranked: Array<{ item: T; rank: number }> = [];
  for (const item of items) {
    const text = textOf(item).normalize('NFC').toLowerCase().trim();
    const idx = text.indexOf(wanted);
    if (idx < 0) continue;
    const rank =
      text === wanted ? -1 : idx === 0 ? 0 : idx + text.length / 1000;
    ranked.push({ item, rank });
  }
  return ranked
    .sort((a, b) => a.rank - b.rank)
    .slice(0, limit)
    .map((entry) => entry.item);
}
