export const MENU_INSET = 8;
const SUBMENU_GAP = 4;
// Border plus top padding of a menu, so a submenu's first row lines up with
// the row that opened it.
const SUBMENU_ROW_OFFSET = 5;

export interface Size {
  width: number;
  height: number;
}

export interface RowRect {
  top: number;
  left: number;
  right: number;
}

export interface Placement {
  left: number;
  top: number;
}

function clamp(start: number, size: number, room: number): number {
  return Math.max(MENU_INSET, Math.min(start, room - size - MENU_INSET));
}

/** Position a menu of the measured `size` at `anchor`, inside the viewport. */
export function placeMenu(
  anchor: { x: number; y: number },
  size: Size,
  viewport: Size,
  placement: 'below' | 'above'
): Placement {
  const top = placement === 'above' ? anchor.y - size.height : anchor.y;
  return {
    left: clamp(anchor.x, size.width, viewport.width),
    top: clamp(top, size.height, viewport.height)
  };
}

/**
 * Position a submenu of the measured `size` beside the row that opened it:
 * right if it fits, else left, else `inline` (expand in place inside the menu).
 */
export function placeSubmenu(
  row: RowRect,
  size: Size,
  viewport: Size
): (Placement & { opensLeft: boolean }) | 'inline' {
  const top = clamp(row.top - SUBMENU_ROW_OFFSET, size.height, viewport.height);
  const right = row.right + SUBMENU_GAP;
  if (right + size.width <= viewport.width - MENU_INSET) {
    return { left: right, top, opensLeft: false };
  }
  const left = row.left - SUBMENU_GAP - size.width;
  if (left >= MENU_INSET) return { left, top, opensLeft: true };
  return 'inline';
}
