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
const createProfile = vi.fn<(name: string) => Promise<{ id: string }>>();
vi.mock('$lib/api/profiles', () => ({
  createProfile: (name: string) => createProfile(name)
}));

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
  createProfile.mockReset();
});
afterEach(cleanup);

describe('VaultPicker after a failed open', () => {
  it('says why in the entry of the failed vault and does not offer a new one', async () => {
    getVaultPickerState.mockResolvedValue(
      state({
        vaultId: 'work',
        reason: 'database_newer',
        message: 'This data was written by a newer version of Mindstream.'
      })
    );
    render(VaultPicker);
    expect(await screen.findByText('“Work” could not be opened.')).toBeTruthy();
    expect(screen.getByRole('button', { name: /Work/ }).textContent).toContain(
      'Written by a newer version of Mindstream. Update the app to open it. The vault has not been changed.'
    );
    expect(screen.queryByText(/create a new one/)).toBeNull();
  });

  it.each([
    ['vault_busy', 'Another Mindstream process has this vault open.'],
    ['timed_out', 'Opening took too long.'],
    ['exited', 'The vault window stopped before the vault was open.']
  ])('says what %s means in the entry', async (reason, sentence) => {
    getVaultPickerState.mockResolvedValue(
      state({ vaultId: 'work', reason, message: 'English log text' })
    );
    render(VaultPicker);
    const tile = await screen.findByRole('button', { name: /Work/ });
    expect(tile.textContent).toContain(sentence);
    expect(tile.textContent).not.toContain('English log text');
  });

  it.each([undefined, 'constructor'])(
    'shows the message of a failure without a sentence (%s) as unexpected',
    async (reason) => {
      getVaultPickerState.mockResolvedValue(
        state({
          vaultId: 'work',
          ...(reason ? { reason } : {}),
          message: 'settings unreadable: /home/$&/vault'
        })
      );
      render(VaultPicker);
      const tile = await screen.findByRole('button', { name: /Work/ });
      expect(tile.textContent).toContain(
        'Unexpected error: settings unreadable: /home/$&/vault'
      );
    }
  );

  it('shows the reason under the general sentence when the vault is gone', async () => {
    getVaultPickerState.mockResolvedValue(
      state({ vaultId: 'gone', message: 'vault is already open' })
    );
    render(VaultPicker);
    expect(
      await screen.findByText('Unexpected error: vault is already open')
    ).toBeTruthy();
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
      expect(tile.textContent).toContain('Written by a newer version')
    );
    expect(screen.queryByRole('alert')).toBeNull();
  });
});

describe('VaultPicker create', () => {
  it('creates and opens a vault from the create menu', async () => {
    getVaultPickerState.mockResolvedValue(state());
    createProfile.mockResolvedValue({ id: 'home' });
    openPickerVault.mockResolvedValue();
    render(VaultPicker);
    await screen.findByRole('button', { name: /Work/ });
    await fireEvent.click(screen.getByRole('button', { name: 'Create vault' }));
    const input = await screen.findByRole('textbox', { name: 'Vault name' });
    await fireEvent.input(input, { target: { value: ' Home ' } });
    await fireEvent.submit(input.closest('form')!);
    await waitFor(() => expect(openPickerVault).toHaveBeenCalledWith('home'));
    expect(createProfile).toHaveBeenCalledWith('Home');
    await waitFor(() =>
      expect(screen.queryByRole('textbox', { name: 'Vault name' })).toBeNull()
    );
  });
});
