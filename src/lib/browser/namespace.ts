export function isTestVaultId(value: unknown): value is string {
  return typeof value === 'string' && /^[a-z0-9][a-z0-9-]{0,47}$/.test(value);
}

/**
 * Which storage a tab opens. `vaultId` names a vault the user created; the
 * first vault has none, so its storage stays where it was before there could
 * be several. A test vault ignores `vaultId`.
 */
export interface VaultTarget {
  testId?: string;
  vaultId?: string;
}

/** One identifier scopes the database, ownership lock, and recovery data. */
export function vaultNamespace(target: string | VaultTarget = {}) {
  const { testId, vaultId }: VaultTarget =
    typeof target === 'object' ? target : { testId: target };
  if (testId !== undefined && !isTestVaultId(testId))
    throw new Error('Invalid browser test vault identifier');
  if (testId === undefined && vaultId !== undefined) {
    if (!isTestVaultId(vaultId))
      throw new Error('Invalid browser vault identifier');
    return {
      directory: `.mindstream-browser-vault-${vaultId}`,
      lock: `mindstream:sqlite-vault:${vaultId}:pool`,
      draft: `mindstream:browser-vault:${vaultId}:draft:v1:`,
      log: `mindstream:browser-vault:${vaultId}:log:v1:`,
      source: `mindstream:browser-vault:${vaultId}:source:v1:`,
      archive: `mindstream:browser-vault:${vaultId}:recovery:v1:`,
      reset: undefined
    };
  }
  return testId === undefined
    ? {
        directory: '.mindstream-browser-vault',
        lock: 'mindstream:sqlite-vault:pool',
        draft: 'mindstream:browser-vault:draft:v1:',
        log: 'mindstream:browser-vault:log:v1:',
        source: 'mindstream:browser-vault:source:v1:',
        archive: 'mindstream:browser-vault:recovery:v1:',
        reset: undefined
      }
    : {
        directory: `.mindstream-browser-test-${testId}`,
        lock: `mindstream:sqlite-test-${testId}:pool`,
        draft: `mindstream:browser-test:${testId}:draft:v1:`,
        log: `mindstream:browser-test:${testId}:log:v1:`,
        source: `mindstream:browser-test:${testId}:source:v1:`,
        archive: `mindstream:browser-test:${testId}:recovery:v1:`,
        reset: `mindstream:browser-test:${testId}:reset`
      };
}
