/**
 * The root of a note tab. It tells when it goes into the page and out of it,
 * and both reset the scroll of everything inside. Dockview has no event for
 * all of that: it moves the whole group for a tab that is alone in it, and
 * puts a group elsewhere in the page when one beside it opens or closes.
 */
class NotePanelElement extends HTMLElement {
  attached?: () => void;
  detached?: () => void;

  connectedCallback() {
    // Dockview gives the panel its size later in the same task.
    queueMicrotask(() => {
      if (this.isConnected) this.attached?.();
    });
  }

  disconnectedCallback() {
    this.detached?.();
  }
}

const NAME = 'note-panel';

export function notePanelElement(): NotePanelElement {
  if (!customElements.get(NAME)) customElements.define(NAME, NotePanelElement);
  const el = document.createElement(NAME) as NotePanelElement;
  el.style.display = 'block';
  return el;
}
