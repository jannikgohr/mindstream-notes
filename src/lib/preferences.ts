import { isRecord } from '$lib/validation';
import { isTauri } from '$lib/api/core';
/**
 * Persistent UI preferences.
 *
 * Browser previews use localStorage. Native state initializes from the scoped
 * settings documents and patches individual fields through state.svelte.ts.
 * The unscoped browser bucket remains intact as migration evidence.
 */

import type { SortDirection, SortStrategy } from './sort';
import { readAppStorage, writeAppStorage } from '$lib/storage/app-storage';
import { browserTabVaultId, FIRST_VAULT_ID } from '$lib/browser/vaults';

export const PREFERENCES_KEY = 'notes-app:preferences:v1';

/** The first vault keeps everything in `PREFERENCES_KEY`. Other vaults keep their
 * own sort and sidebar state, like the app's vault settings, and share the
 * widths there, which the app keeps per device. */
function vaultPreferencesKey(vaultId: string): string {
  return `${PREFERENCES_KEY}:vault:${vaultId}`;
}

const DEVICE_FIELDS = ['leftSidebarWidth', 'rightSidebarWidth'] as const;

export interface Preferences {
  leftSidebarWidth: number;
  rightSidebarWidth: number;
  leftSidebarOpen: boolean;
  rightSidebarOpen: boolean;
  sortStrategy: SortStrategy;
  sortDirection: SortDirection;
}

export const UI_PREFERENCE_IDS: Record<keyof Preferences, string> = {
  leftSidebarWidth: 'appearance.leftSidebarWidth',
  rightSidebarWidth: 'appearance.rightSidebarWidth',
  leftSidebarOpen: 'ui.leftSidebarOpen',
  rightSidebarOpen: 'ui.rightSidebarOpen',
  sortStrategy: 'appearance.sortStrategy',
  sortDirection: 'ui.sortDirection'
};

export const DEFAULT_PREFERENCES: Preferences = {
  leftSidebarWidth: 240,
  rightSidebarWidth: 260,
  leftSidebarOpen: true,
  rightSidebarOpen: false,
  sortStrategy: 'alphabetical',
  // 'asc' matches the natural reading order for alphabetical (the
  // default strategy). Users who switch to recently-modified can flip
  // the direction with one tap on the split sort button.
  sortDirection: 'asc'
};

function isBrowser(): boolean {
  return typeof window !== 'undefined' && typeof localStorage !== 'undefined';
}

const VALID_SORTS = new Set<SortStrategy>([
  'alphabetical',
  'modified',
  'created'
]);

const VALID_DIRECTIONS = new Set<SortDirection>(['asc', 'desc']);

function optionalBoolean(value: unknown, fallback: boolean): boolean {
  return typeof value === 'boolean' ? value : fallback;
}

function optionalWidth(
  value: unknown,
  fallback: number,
  min: number,
  max: number
): number {
  return typeof value === 'number' && Number.isFinite(value)
    ? clamp(value, min, max)
    : fallback;
}

function optionalSortStrategy(value: unknown): SortStrategy {
  return typeof value === 'string' && VALID_SORTS.has(value as SortStrategy)
    ? (value as SortStrategy)
    : DEFAULT_PREFERENCES.sortStrategy;
}

function optionalSortDirection(value: unknown): SortDirection {
  return typeof value === 'string' &&
    VALID_DIRECTIONS.has(value as SortDirection)
    ? (value as SortDirection)
    : DEFAULT_PREFERENCES.sortDirection;
}

function readStored(key: string): Record<string, unknown> {
  const raw = readAppStorage(key);
  if (!raw) return {};
  const parsed: unknown = JSON.parse(raw);
  return isRecord(parsed) ? parsed : {};
}

export function loadPreferences(): Preferences {
  if (isTauri() || !isBrowser()) return { ...DEFAULT_PREFERENCES };
  try {
    const shared = readStored(PREFERENCES_KEY);
    const vaultId = browserTabVaultId();
    if (vaultId === FIRST_VAULT_ID) return normalizePreferences(shared);
    const own = readStored(vaultPreferencesKey(vaultId));
    for (const field of DEVICE_FIELDS) own[field] = shared[field];
    return normalizePreferences(own);
  } catch (err) {
    console.warn('[preferences] load failed, using defaults', err);
    return { ...DEFAULT_PREFERENCES };
  }
}

export function normalizePreferences(
  parsed: Record<string, unknown>
): Preferences {
  return {
    leftSidebarWidth: optionalWidth(
      parsed.leftSidebarWidth,
      DEFAULT_PREFERENCES.leftSidebarWidth,
      160,
      600
    ),
    rightSidebarWidth: optionalWidth(
      parsed.rightSidebarWidth,
      DEFAULT_PREFERENCES.rightSidebarWidth,
      180,
      600
    ),
    leftSidebarOpen: optionalBoolean(
      parsed.leftSidebarOpen,
      DEFAULT_PREFERENCES.leftSidebarOpen
    ),
    rightSidebarOpen: optionalBoolean(
      parsed.rightSidebarOpen,
      DEFAULT_PREFERENCES.rightSidebarOpen
    ),
    sortStrategy: optionalSortStrategy(parsed.sortStrategy),
    sortDirection: optionalSortDirection(parsed.sortDirection)
  };
}

export function savePreferences(prefs: Preferences): void {
  if (isTauri() || !isBrowser()) return;
  try {
    const vaultId = browserTabVaultId();
    if (vaultId === FIRST_VAULT_ID) {
      writeAppStorage(PREFERENCES_KEY, JSON.stringify(prefs));
      return;
    }
    const shared = readStored(PREFERENCES_KEY);
    for (const field of DEVICE_FIELDS) shared[field] = prefs[field];
    writeAppStorage(PREFERENCES_KEY, JSON.stringify(shared));
    writeAppStorage(vaultPreferencesKey(vaultId), JSON.stringify(prefs));
  } catch (err) {
    console.warn('[preferences] save failed', err);
  }
}

function clamp(n: number, min: number, max: number): number {
  return Math.min(Math.max(n, min), max);
}
