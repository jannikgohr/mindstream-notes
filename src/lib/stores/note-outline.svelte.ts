export interface NoteOutlineHeading {
  title: string;
  level: number;
}

export const noteOutline = $state<{
  byNote: Record<string, NoteOutlineHeading[]>;
}>({ byNote: {} });

interface OutlineSource {
  reveal(index: number): void;
}

// Internal registrations are deliberately non-reactive; only the heading list is UI state.
// eslint-disable-next-line svelte/prefer-svelte-reactivity -- registrations must not subscribe editor effects.
const editors = new Map<string, OutlineSource>();

function register(noteId: string, source: OutlineSource) {
  editors.set(noteId, source);
  return () => {
    if (editors.get(noteId) !== source) return;
    editors.delete(noteId);
    delete noteOutline.byNote[noteId];
  };
}

/** Observe rendered headings so the outline follows edits and collaboration. */
export function registerNoteOutline(noteId: string, root: HTMLElement) {
  let headings: HTMLElement[] = [];
  const source: OutlineSource = {
    reveal: (index) => headings[index]?.scrollIntoView({ block: 'start' })
  };
  const unregister = register(noteId, source);

  function update() {
    if (editors.get(noteId) !== source) return;
    headings = Array.from(
      root.querySelectorAll<HTMLElement>(
        '.ProseMirror :is(h1, h2, h3, h4, h5, h6)'
      )
    ).filter((heading) => heading.textContent?.trim());
    noteOutline.byNote[noteId] = headings.map((heading) => ({
      title: heading.textContent!.trim(),
      level: Number(heading.tagName.slice(1))
    }));
  }

  update();
  const observer = new MutationObserver(update);
  observer.observe(root, {
    childList: true,
    characterData: true,
    subtree: true
  });

  return () => {
    observer.disconnect();
    unregister();
  };
}

/**
 * A Folio note's headings. CodeMirror draws only the lines in view, so they
 * come from the editor, not the DOM. Returns the function to call after each
 * change, and the one that ends the registration.
 */
export function registerFolioOutline(
  noteId: string,
  editor: {
    headings(): { level: number; text: string; from: number }[];
    reveal(pos: number): void;
  }
) {
  let headings: { from: number }[] = [];
  const source: OutlineSource = {
    reveal: (index) => {
      const heading = headings[index];
      if (heading) editor.reveal(heading.from);
    }
  };
  const unregister = register(noteId, source);
  function update() {
    if (editors.get(noteId) !== source) return;
    const all = editor.headings().filter((heading) => heading.text.trim());
    headings = all;
    noteOutline.byNote[noteId] = all.map((heading) => ({
      title: heading.text.trim(),
      level: heading.level
    }));
  }
  update();
  return { update, unregister };
}

export function scrollToNoteHeading(noteId: string, index: number) {
  editors.get(noteId)?.reveal(index);
}
