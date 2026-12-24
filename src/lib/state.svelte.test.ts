import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  openRightSidebar,
  previewLeftSidebarWidth,
  previewRightSidebarWidth,
  rightSidebarShown,
  setActiveNote,
  setLeftSidebarWidth,
  setRightSidebarWidth,
  setSortDirection,
  setSortStrategy,
  toggleLeftSidebar,
  toggleRightSidebar,
  toggleSortDirection,
  unfollowNote,
  ui
} from './state.svelte';

beforeEach(() => {
  ui.leftSidebarOpen = true;
  ui.rightSidebarOpen = true;
  ui.sortDirection = 'asc';
  ui.activeNoteId = null;
});

describe('the note a local graph follows', () => {
  it('stays while a view tab is in front, until it is closed', () => {
    setActiveNote('n1');
    setActiveNote(null, true);
    expect(ui.activeNoteId).toBeNull();
    expect(ui.followedNoteId).toBe('n1');
    unfollowNote('other');
    expect(ui.followedNoteId).toBe('n1');
    unfollowNote('n1');
    expect(ui.followedNoteId).toBeNull();
  });

  it('goes with the last open note', () => {
    setActiveNote('n1');
    setActiveNote(null);
    expect(ui.followedNoteId).toBeNull();
  });
});

describe('sidebars', () => {
  it('toggles each sidebar', () => {
    toggleLeftSidebar();
    expect(ui.leftSidebarOpen).toBe(false);
    toggleRightSidebar();
    expect(ui.rightSidebarOpen).toBe(false);
  });

  it('openRightSidebar opens it and is idempotent when already open', () => {
    ui.rightSidebarOpen = false;
    openRightSidebar();
    expect(ui.rightSidebarOpen).toBe(true);
    openRightSidebar();
    expect(ui.rightSidebarOpen).toBe(true);
  });

  it('shows the details panel only while it is open and a note is', () => {
    expect(rightSidebarShown()).toBe(false);
    setActiveNote('n1');
    expect(rightSidebarShown()).toBe(true);
    ui.rightSidebarOpen = false;
    expect(rightSidebarShown()).toBe(false);
  });

  it('sets sidebar widths', () => {
    setLeftSidebarWidth(321);
    setRightSidebarWidth(289);
    expect(ui.leftSidebarWidth).toBe(321);
    expect(ui.rightSidebarWidth).toBe(289);
  });

  it('previews widths during a drag without saving them', () => {
    vi.useFakeTimers();
    try {
      localStorage.clear();
      previewLeftSidebarWidth(300);
      previewRightSidebarWidth(260);
      vi.runAllTimers();
      expect(ui.leftSidebarWidth).toBe(300);
      expect(ui.rightSidebarWidth).toBe(260);
      expect(localStorage.length).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('sort', () => {
  it('sets the strategy', () => {
    setSortStrategy('modified');
    expect(ui.sortStrategy).toBe('modified');
  });

  it('sets and toggles the direction', () => {
    setSortDirection('desc');
    expect(ui.sortDirection).toBe('desc');
    toggleSortDirection();
    expect(ui.sortDirection).toBe('asc');
    toggleSortDirection();
    expect(ui.sortDirection).toBe('desc');
  });
});
