import {
  assertBoolean,
  assertRecord,
  assertString,
  assertVoid,
  invokeOrFallback,
  TauriCommandName
} from './core';
import { DesktopThemeMode, isDesktopThemeMode } from './desktop-settings';
import { browserVaultsEnabled } from '$lib/browser/vaults';

const manage = () => import('$lib/browser/vault-manage');

export interface PickerVault {
  id: string;
  name: string;
  available: boolean;
  /** The tile's named colour from profiles.json (NAMED_COLORS). */
  color?: string;
  /** A browser tab only: another tab owns the vault. */
  inOtherTab?: boolean;
}

/** Why the vault opened last failed, as its worker reported it. */
export interface PickerFailure {
  vaultId: string;
  /** The fixed word of a refusal, which the picker translates. */
  reason?: string;
  /** English, for failures the picker has no sentence for. */
  message: string;
}

export const REASON_DATABASE_NEWER = 'database_newer';

export interface VaultPickerState {
  vaults: PickerVault[];
  languageCode: string;
  themeMode: DesktopThemeMode;
  /** Native only. */
  failure?: PickerFailure;
}

function pickerFailure(value: unknown): PickerFailure {
  const raw = assertRecord(value, 'picker failure');
  return {
    vaultId: assertString(raw.vaultId, 'failed vault id'),
    ...(raw.reason == null
      ? {}
      : { reason: assertString(raw.reason, 'failure reason') }),
    message: assertString(raw.message, 'failure message')
  };
}

export function getVaultPickerState(): Promise<VaultPickerState> {
  return invokeOrFallback(
    TauriCommandName.GetPickerVaults,
    undefined,
    async () =>
      browserVaultsEnabled()
        ? (await manage()).browserPickerState()
        : {
            vaults: [],
            languageCode: 'en',
            themeMode: DesktopThemeMode.System
          },
    (value) => {
      const state = assertRecord(value, 'vault picker state');
      if (!Array.isArray(state.vaults))
        throw new Error('Picker vaults must be an array');
      if (!isDesktopThemeMode(state.themeMode))
        throw new Error('Picker theme mode must be light, dark, or system');
      const vaults = state.vaults.map((entry) => {
        const raw = assertRecord(entry, 'picker vault');
        return {
          id: assertString(raw.id, 'vault id'),
          name: assertString(raw.name, 'vault name'),
          available: assertBoolean(raw.available, 'vault availability'),
          ...(raw.color == null
            ? {}
            : { color: assertString(raw.color, 'vault color') })
        };
      });
      return {
        vaults,
        languageCode: assertString(state.languageCode, 'picker language'),
        themeMode: state.themeMode,
        ...(state.failure == null
          ? {}
          : { failure: pickerFailure(state.failure) })
      };
    }
  );
}

export function openPickerVault(id: string): Promise<void> {
  return invokeOrFallback(
    TauriCommandName.OpenPickerVault,
    { id },
    async () => {
      if (!browserVaultsEnabled())
        throw new Error('Vault selection requires the desktop runtime');
      await (await manage()).openBrowserPickerVault(id);
    },
    (value) => assertVoid(value, 'picker opening')
  );
}
