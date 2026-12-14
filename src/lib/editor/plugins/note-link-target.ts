/**
 * The mark a note link gets when its note is not there to open: in the
 * trash, deleted for good, or unknown to this device. Shared by the editor
 * and Kanban cards.
 */

import { tooltip } from '$lib/actions/tooltip';
import { pushToast } from '$lib/components/toast.svelte';
import { tUi } from '$lib/settings/i18n.svelte';
import {
  deletedNotesAnswered,
  isDeletedNote
} from '$lib/stores/deleted-notes.svelte';
import { requestOpenNote } from '$lib/stores/open-note-intent.svelte';
import { ensureNoteLoaded, tree } from '$lib/stores/tree.svelte';
import {
  noteLinkTarget,
  type NoteLinkTarget
} from './prose/wikilink/note-resolve';

type Missing = Exclude<NoteLinkTarget, 'note'>;

// Lucide's trash-2 and circle-question-mark.
const TRASH =
  '<path d="M10 11v6"/><path d="M14 11v6"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M3 6h18"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>';
const QUESTION =
  '<circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><path d="M12 17h.01"/>';
const ICONS: Record<Missing, string> = {
  trashed: TRASH,
  deleted: TRASH,
  unknown: QUESTION
};

const LABELS = {
  trashed: 'editor.noteLink.trashed',
  deleted: 'editor.noteLink.deleted',
  unknown: 'editor.noteLink.unknown'
} as const;

export function noteLinkTargetLabel(target: Missing): string {
  return tUi(LABELS[target]);
}

/** The icon after a link whose note is `target`. `destroy` drops its tooltip. */
export function noteLinkTargetIcon(
  noteId: string,
  target: Missing
): { dom: HTMLElement; destroy: () => void } {
  const dom = noteLinkTargetIconElement(noteId, target);
  const tip = tooltip(dom, { label: noteLinkTargetLabel(target), side: 'top' });
  return { dom, destroy: () => tip.destroy() };
}

/** The icon without its tooltip, for an editor that draws a copy of it. */
export function noteLinkTargetIconElement(
  noteId: string,
  target: Missing
): HTMLElement {
  const dom = document.createElement('span');
  dom.className = 'note-link-target-icon';
  dom.dataset.target = target;
  dom.dataset.noteId = noteId;
  dom.contentEditable = 'false';
  dom.setAttribute('role', 'img');
  const label = noteLinkTargetLabel(target);
  dom.setAttribute('aria-label', label);
  dom.innerHTML = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[target]}</svg>`;
  return dom;
}

/**
 * Follow a link to `noteId`. A trashed note opens, read-only with its
 * trash banner; a deleted or unknown one says why nothing opens. Returns
 * false for a note that is there, which the caller opens its own way.
 */
export function followMissingNoteLink(noteId: string): boolean {
  return follow(noteId, false);
}

function follow(noteId: string, reloaded: boolean): boolean {
  // A click can come before the lookup has answered for a note that is not
  // here. It acts on the answer.
  if (tree.ready && !tree.notesById[noteId] && isDeletedNote(noteId) === null) {
    void deletedNotesAnswered().then(() => {
      if (!follow(noteId, reloaded)) requestOpenNote(noteId, { preview: true });
    });
    return true;
  }
  const target = noteLinkTarget(noteId);
  if (target === 'note') return false;
  if (target === 'trashed') {
    requestOpenNote(noteId, { preview: true });
    return true;
  }
  // A sync or another window may have made it since the tree last loaded.
  if (target === 'unknown' && !reloaded) {
    void ensureNoteLoaded(noteId).then(() => {
      if (!follow(noteId, true)) requestOpenNote(noteId, { preview: true });
    });
    return true;
  }
  pushToast(noteLinkTargetLabel(target));
  return true;
}
