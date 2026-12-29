import { authSession } from '$lib/api/auth.svelte';
import { isTauri } from '$lib/api/core';
import { saveVaultSummary, type VaultSummary } from '$lib/api/vault-summary';
import { browserVaultsEnabled } from '$lib/browser/vaults';
import { tree } from '$lib/stores/tree.svelte';

/** Typing a title or creating notes in a row settles before a write. */
const SETTLE_MS = 2000;

/** This window's vault as it is now. */
export function currentVaultSummary(): VaultSummary {
  const session = authSession.current;
  return {
    notes: Object.keys(tree.notesById).filter((id) => tree.isLive(id)).length,
    sync: session && {
      server_url: session.server_url,
      username: session.username
    }
  };
}

/** Write this vault's summary for the vault menus of other windows and tabs,
 *  whenever its note count or account changes. */
export function keepVaultSummary(): () => void {
  // QA, the demo and the UI fixtures have one vault and no menu that shows it.
  if (!isTauri() && !browserVaultsEnabled()) return () => {};
  let written = '';
  let last: Promise<unknown> = Promise.resolve();
  return $effect.root(() => {
    $effect(() => {
      if (!tree.ready || tree.error || !authSession.initialised) return;
      void tree.notesById;
      void authSession.current;
      const timer = setTimeout(() => {
        const summary = currentVaultSummary();
        const json = JSON.stringify(summary);
        if (json === written) return;
        // One that waits for a slow disk must not replace a newer one.
        last = last
          .then(() => saveVaultSummary(summary))
          .then(
            () => (written = json),
            (err) => console.warn('[vaults] summary not saved', err)
          );
      }, SETTLE_MS);
      return () => clearTimeout(timer);
    });
  });
}
