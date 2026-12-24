import type { Component } from 'svelte';

export interface MenuItem {
  id?: string;
  label: string;
  icon?: Component<any>;
  /** Render through the central note-kind icon resolver. */
  noteKind?: string;
  /** Plugin-owned SVG icon rendered as a safe CSS mask. */
  pluginIcon?: { pluginId: string; file: string };
  /** Optional shortcut hint shown right-aligned. */
  shortcut?: string;
  /** Mark as destructive - gets red styling. */
  destructive?: boolean;
  disabled?: boolean;
  /** Set on an option in a submenu that is switched on or off: the menu shows
   * which, and stays open when it is selected. */
  checked?: boolean;
  /** Second line of a submenu entry, such as why it is disabled. */
  hint?: string;
  onSelect?: () => void;
  children?: MenuItem[];
  /** Instead of `children`, for a list that takes too long to build with the
   * menu: called when the submenu opens. */
  buildChildren?: () => MenuItem[];
}

export function hasSubmenu(item: MenuItem): boolean {
  return !!item.children?.length || !!item.buildChildren;
}
