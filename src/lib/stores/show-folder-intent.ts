/** "Show this folder in the list", from a notice to the active shell. See
 *  `open-note-intent.svelte.ts` for why it is a bus. */
const handlers = new Set<(id: string) => void>();

export function subscribeShowFolder(handler: (id: string) => void) {
  handlers.add(handler);
  return () => {
    handlers.delete(handler);
  };
}

export function requestShowFolder(id: string): void {
  for (const handler of handlers) handler(id);
}
