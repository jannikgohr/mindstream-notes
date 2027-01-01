import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor
} from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ApiToken, NewApiToken } from '$lib/api/local-api';

const api = vi.hoisted(() => ({ tokens: [] as ApiToken[] }));
const create = vi.fn();
const revoke = vi.fn();
const confirm = vi.fn();

vi.mock('$lib/api/local-api', () => ({
  listApiTokens: async () => api.tokens,
  createApiToken: (input: NewApiToken) => create(input),
  revokeApiToken: (id: string) => revoke(id)
}));
vi.mock('$lib/components/confirm-dialog.svelte', () => ({
  confirm: (options: unknown) => confirm(options)
}));
vi.mock('../store.svelte', () => ({ settingsDialog: { open: true } }));
vi.mock('$lib/stores/tree.svelte', () => ({
  allTagsInUse: () => [],
  tree: {
    notesById: {},
    collectionsById: {
      work: { id: 'work', name: 'Work', parent_collection_id: null },
      agent: { id: 'agent', name: 'Agent', parent_collection_id: 'work' }
    },
    isLive: () => true
  }
}));
vi.mock('../pickers.svelte', () => ({
  folderOptions: () => [
    { value: 'work', label: 'Work' },
    { value: 'agent', label: 'Work / Agent' }
  ]
}));

import ApiTokens from './ApiTokens.svelte';

const token = (over: Partial<ApiToken>): ApiToken => ({
  id: 't1',
  name: 'Assistant',
  folders: null,
  permissions: ['read'],
  created: Date.UTC(2026, 0, 2),
  expires: null,
  last_used: null,
  ...over
});

beforeEach(() => {
  api.tokens = [];
  create.mockReset();
  revoke.mockReset();
  confirm.mockReset();
});

afterEach(cleanup);

describe('ApiTokens', () => {
  it('says what each token reaches, and when it was made, used and ends', async () => {
    api.tokens = [
      token({
        folders: [
          { id: 'agent', name: 'Old name' },
          { id: 'gone', name: 'Gone' }
        ],
        permissions: ['read', 'write'],
        last_used: Date.UTC(2026, 1, 3),
        expires: Date.UTC(2026, 2, 4)
      }),
      token({ id: 't2', name: 'Clipper' })
    ];
    render(ApiTokens);
    const [first, second] = await screen.findAllByTestId('api-token');
    const text = (el: HTMLElement) => el.textContent?.replace(/\s+/g, ' ');
    expect(text(first)).toContain('Work / Agent, Gone · read, write');
    expect(text(first)).toMatch(/Created Jan 2, 2026/);
    expect(text(first)).toMatch(/last used Feb 3, 2026/);
    expect(text(first)).toMatch(/expires Mar 4, 2026/);
    expect(text(first)).toContain('Expired');
    expect(text(second)).toContain('The whole vault · read');
    expect(text(second)).toContain('never used · does not expire');
  });

  it('makes a token for the chosen folders and shows it once', async () => {
    create.mockImplementation(async () => {
      api.tokens = [token({})];
      return {
        token: api.tokens[0],
        secret: 'msn_secret',
        mcp_url: 'http://127.0.0.1:3736/mcp'
      };
    });
    render(ApiTokens);
    await fireEvent.click(screen.getByRole('button', { name: 'New token' }));
    const submit = screen.getByRole<HTMLButtonElement>('button', {
      name: 'Create token'
    });
    await fireEvent.input(screen.getByLabelText('Name'), {
      target: { value: 'Assistant' }
    });
    // Nowhere yet: no folder, and not the whole vault either.
    expect(submit.disabled).toBe(true);
    await fireEvent.click(
      screen.getByRole('button', { name: 'Add a folder…' })
    );
    await fireEvent.click(screen.getByRole('option', { name: 'Work / Agent' }));
    expect(submit.disabled).toBe(false);
    await fireEvent.click(submit);

    await screen.findByText('msn_secret');
    const write = vi.spyOn(navigator.clipboard, 'writeText');
    await fireEvent.click(
      screen.getByRole('button', { name: 'Copy the entry' })
    );
    expect(JSON.parse(write.mock.calls[0][0])).toEqual({
      mcpServers: {
        mindstream: {
          url: 'http://127.0.0.1:3736/mcp',
          headers: { Authorization: 'Bearer msn_secret' }
        }
      }
    });
    expect(create).toHaveBeenCalledOnce();
    const input = create.mock.calls[0][0] as NewApiToken;
    expect(input).toMatchObject({
      name: 'Assistant',
      folders: ['agent'],
      permissions: ['read', 'write']
    });
    const days = (input.expires! - Date.now()) / 86_400_000;
    expect(Math.round(days)).toBe(365);

    await fireEvent.click(screen.getByTestId('secret-reveal-stored'));
    await fireEvent.click(screen.getByTestId('secret-reveal-done'));
    expect(screen.queryByText('msn_secret')).toBeNull();
    expect(await screen.findByTestId('api-token')).toBeTruthy();
  });

  it('revokes a token after asking', async () => {
    api.tokens = [token({})];
    render(ApiTokens);
    const button = await screen.findByRole('button', {
      name: 'Revoke Assistant'
    });
    confirm.mockResolvedValueOnce(false);
    await fireEvent.click(button);
    expect(revoke).not.toHaveBeenCalled();
    confirm.mockResolvedValueOnce(true);
    revoke.mockImplementation(async () => {
      api.tokens = [];
    });
    await fireEvent.click(button);
    await waitFor(() => expect(screen.queryByTestId('api-token')).toBeNull());
    expect(revoke).toHaveBeenCalledWith('t1');
  });
});
