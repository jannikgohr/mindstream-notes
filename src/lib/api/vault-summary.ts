import {
  assertNumber,
  assertRecord,
  assertString,
  assertVoid,
  invokeOrFallback,
  TauriCommandName
} from './core';
import {
  browserTabVaultId,
  browserVaultsEnabled,
  readVaultIndex
} from '$lib/browser/vaults';
import { writeAppStorage } from '$lib/storage/app-storage';

/** Mirrors `vault_summary::VaultSummary`. Each vault writes its own while
 *  it is open, so another vault's is as of its last use. */
export interface VaultSummary {
  /** Notes out of the trash. */
  notes: number;
  /** The account the vault syncs with; null for a local-only vault. */
  sync: { server_url: string; username: string } | null;
}

/** Ends in `:vault:<id>`, so deleting a browser vault forgets it. */
const browserKey = (id: string) => `notes-app:vault-summary:v1:vault:${id}`;

function parseSummary(value: unknown): VaultSummary {
  const record = assertRecord(value, 'vault summary');
  const sync =
    record.sync == null ? null : assertRecord(record.sync, 'vault sync');
  return {
    notes: assertNumber(record.notes, 'vault note count'),
    sync: sync && {
      server_url: assertString(sync.server_url, 'vault server'),
      username: assertString(sync.username, 'vault username')
    }
  };
}

function parseSummaries(value: unknown): Record<string, VaultSummary> {
  const record = assertRecord(value, 'vault summaries');
  return Object.fromEntries(
    Object.entries(record).map(([id, summary]) => [id, parseSummary(summary)])
  );
}

function readBrowserSummary(id: string): VaultSummary | null {
  try {
    const raw = localStorage.getItem(browserKey(id));
    return raw ? parseSummary(JSON.parse(raw)) : null;
  } catch {
    return null;
  }
}

export function saveVaultSummary(summary: VaultSummary): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.SaveVaultSummary,
    { summary },
    () => {
      if (browserVaultsEnabled())
        writeAppStorage(
          browserKey(browserTabVaultId()),
          JSON.stringify(summary)
        );
    },
    (value) => assertVoid(value, 'save_vault_summary response')
  );
}

/** The summaries there are, by vault id. */
export function vaultSummaries(): Promise<Record<string, VaultSummary>> {
  return invokeOrFallback(
    TauriCommandName.VaultSummaries,
    undefined,
    () => {
      if (!browserVaultsEnabled()) return {};
      const summaries: Record<string, VaultSummary> = {};
      for (const { id } of readVaultIndex().vaults) {
        const summary = readBrowserSummary(id);
        if (summary) summaries[id] = summary;
      }
      return summaries;
    },
    parseSummaries
  );
}
