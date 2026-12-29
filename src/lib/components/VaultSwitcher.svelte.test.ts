import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor
} from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';

const createProfile = vi.hoisted(() => vi.fn());
const confirm = vi.hoisted(() => vi.fn());
vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  isTauri: () => true
}));
vi.mock('$lib/api/profiles', async (original) => ({
  ...(await original<typeof import('$lib/api/profiles')>()),
  createProfile
}));
vi.mock('./confirm-dialog.svelte', () => ({ confirm, alert: vi.fn() }));

// happy-dom's parsed comments fail `instanceof Comment`, see
// `FileExplorer.svelte.test.ts`.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

import VaultSwitcher from './VaultSwitcher.svelte';

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
});

it('makes one vault when the switch to it is declined', async () => {
  vi.stubEnv('DEV', false);
  createProfile.mockResolvedValue({ id: 'v2', name: 'Work', created_at: '' });
  confirm.mockResolvedValue(false);
  render(VaultSwitcher);
  await fireEvent.click(screen.getAllByRole('button')[0]);
  await fireEvent.click(
    await screen.findByRole('button', { name: 'Create vault' })
  );
  const name = screen.getByPlaceholderText('Vault name');
  await fireEvent.input(name, { target: { value: 'Work' } });
  await waitFor(() =>
    expect(
      (screen.getByRole('button', { name: 'Create' }) as HTMLButtonElement)
        .disabled
    ).toBe(false)
  );
  await fireEvent.keyDown(name, { key: 'Enter' });

  await waitFor(() => expect(confirm).toHaveBeenCalledOnce());
  expect(screen.queryByPlaceholderText('Vault name')).toBeNull();
  expect(createProfile).toHaveBeenCalledOnce();
});
