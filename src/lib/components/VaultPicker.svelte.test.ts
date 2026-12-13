import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor
} from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { VaultPickerState } from '$lib/api/vault-picker';

const getVaultPickerState = vi.fn<() => Promise<VaultPickerState>>();
const openPickerVault = vi.fn<(id: string) => Promise<void>>();

vi.mock('$lib/api/vault-picker', async (original) => ({
  ...(await original<typeof import('$lib/api/vault-picker')>()),
  getVaultPickerState: () => getVaultPickerState(),
  openPickerVault: (id: string) => openPickerVault(id)
}));
vi.mock('$lib/api/core', () => ({ isTauri: () => true }));
vi.mock('$lib/api/theme-presets', () => ({
  getThemeAppearance: () => new Promise(() => {})
}));
vi.mock('$lib/api/events', () => ({
  listen: () => Promise.resolve(() => {}),
  TauriEventName: { UiSettingsChanged: 'ui-settings-changed' }
}));
vi.mock('$lib/api/profiles', () => ({ createProfile: vi.fn() }));

import VaultPicker from './VaultPicker.svelte';

// happy-dom's parsed comments fail `instanceof Comment`, so Svelte does not
// skip the anchor that opens a fragment and renders the wrong nodes.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

const state = (failure?: VaultPickerState['failure']): VaultPickerState => ({
  vaults: [{ id: 'work', name: 'Work', available: true }],
  languageCode: 'en',
  themeMode: 'system' as VaultPickerState['themeMode'],
  ...(failure ? { failure } : {})
});

beforeEach(() => {
  getVaultPickerState.mockReset();
  openPickerVault.mockReset();
});
afterEach(cleanup);

describe('VaultPicker after a failed open', () => {
  it('says a newer version wrote the vault and does not offer a new one', async () => {
    getVaultPickerState.mockResolvedValue(
      state({
        vaultId: 'work',
        reason: 'database_newer',
        message: 'This data was written by a newer version of Mindstream.'
      })
    );
    render(VaultPicker);
    expect(
      await screen.findByText(
        '“Work” was written by a newer version of Mindstream. Update the app to open it. The vault has not been changed.'
      )
    ).toBeTruthy();
    expect(screen.queryByText(/create a new one/)).toBeNull();
  });

  it('shows the reason it has no sentence for under the general one', async () => {
    getVaultPickerState.mockResolvedValue(
      state({ vaultId: 'work', message: 'vault is already open' })
    );
    render(VaultPicker);
    expect(await screen.findByText('vault is already open')).toBeTruthy();
    expect(
      screen.getByText(/The last-used vault could not be opened/)
    ).toBeTruthy();
  });

  it('names the failure of a vault chosen again instead of a bare error', async () => {
    const failure = {
      vaultId: 'work',
      reason: 'database_newer',
      message: 'This data was written by a newer version of Mindstream.'
    };
    getVaultPickerState.mockResolvedValue(state());
    render(VaultPicker);
    const tile = await screen.findByRole('button', { name: /Work/ });
    getVaultPickerState.mockResolvedValue(state(failure));
    openPickerVault.mockRejectedValue(new Error(failure.message));
    await fireEvent.click(tile);
    await waitFor(() =>
      expect(screen.getByText(/“Work” was written by a newer/)).toBeTruthy()
    );
    expect(screen.queryByRole('alert')).toBeNull();
  });
});
