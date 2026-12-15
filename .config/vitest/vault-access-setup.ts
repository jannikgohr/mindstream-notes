import { beforeEach } from 'vitest';
import { resetAppStorageForTests } from '../../src/lib/storage/app-storage';
import { resetVaultAccessForTests } from '../../src/lib/storage/vault-access.svelte';
import deBundle from '../../src/lib/settings/i18n/de.json';

// Non-English locales load lazily in production; expose German on globalThis
// without importing i18n.svelte.ts here (which would pull in $lib/api/core
// before test files' vi.mock() hooks run).
(globalThis as Record<string, unknown>).__MINDSTREAM_TEST_I18N__ = {
  de: deBundle
};

// Unit tests exercise stores and API wrappers without opening a vault, so
// they start with the storage gate open. Tests of the gate reset it to
// `pending` themselves.
beforeEach(() => {
  resetAppStorageForTests();
  resetVaultAccessForTests('ready');
});
