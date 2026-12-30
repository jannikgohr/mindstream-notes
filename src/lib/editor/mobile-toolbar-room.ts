/**
 * How much of a note's lower edge the phone's floating toolbar covers, its
 * gap included. Zero while there is no toolbar.
 *
 * Styles read it as `--mobile-toolbar-height`. The editors ask here when they
 * scroll to the caret: neither ProseMirror nor CodeMirror knows the CSS
 * `scroll-padding` that the browser's own scrolling follows.
 */
let room = 0;

export const mobileToolbarRoom = () => room;

export function setMobileToolbarRoom(px: number): void {
  room = px;
  const { style } = document.documentElement;
  if (px > 0) style.setProperty('--mobile-toolbar-height', `${px}px`);
  else style.removeProperty('--mobile-toolbar-height');
}
