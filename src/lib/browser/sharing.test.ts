import { expect, it, vi } from 'vitest';

vi.mock('./server', () => ({ hostingServer: async () => null }));
vi.mock('./vault', () => ({ invokeRemote: vi.fn() }));

import { refusalReason } from '$lib/account/refusal';
import { invokeSharing } from './sharing';

it('does not take a server that never answered for a folder that was left', async () => {
  const left = invokeSharing('leave_shared_collection', {}, () => []);
  expect(refusalReason(await left.catch((error) => error))).toBe('unreachable');
});
