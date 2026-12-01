import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { SignatureRecord } from '$lib/api/signatures';

const listSignatures = vi.fn();
const saveSignature = vi.fn();
const deleteSignature = vi.fn();

vi.mock('$lib/api/signatures', () => ({
  listSignatures,
  saveSignature,
  deleteSignature
}));

type Mod = typeof import('./signature-storage');
let mod: Mod;

const geom = (id?: string) => ({
  ...(id ? { id } : {}),
  width: 100,
  height: 40,
  strokes: [{ id: 's', color: '#000', width: 2, points: [{ x: 0, y: 0 }] }]
});

const record = (id: string): SignatureRecord => ({
  id,
  data: JSON.stringify(geom()),
  created: 't',
  modified: 't',
  pushed: false
});

beforeEach(async () => {
  vi.resetModules();
  listSignatures.mockReset().mockResolvedValue([]);
  saveSignature.mockReset().mockResolvedValue(undefined);
  deleteSignature.mockReset().mockResolvedValue(undefined);
  // A fresh module graph has its own storage gate; open it.
  (await import('$lib/storage/vault-access.svelte')).resetVaultAccessForTests(
    'ready'
  );
  mod = await import('./signature-storage');
});

describe('loadReusableSignatures', () => {
  it('maps synced records into snapshots', async () => {
    listSignatures.mockResolvedValue([record('r1'), record('r2')]);
    const out = await mod.loadReusableSignatures();
    expect(out.map((s) => s.id)).toEqual(['r1', 'r2']);
    expect(saveSignature).not.toHaveBeenCalled();
  });

  it('drops records whose data is unusable', async () => {
    listSignatures.mockResolvedValue([
      record('good'),
      { id: 'bad', data: 'broken', created: 't', modified: 't', pushed: false }
    ]);
    const out = await mod.loadReusableSignatures();
    expect(out.map((s) => s.id)).toEqual(['good']);
  });
});

describe('save / delete', () => {
  it('saveReusableSignature serialises geometry without the id', async () => {
    await mod.saveReusableSignature({
      id: 'sig',
      width: 1,
      height: 1,
      strokes: [{ id: 's', color: '#000', width: 1, points: [] }]
    });
    expect(saveSignature).toHaveBeenCalledOnce();
    const arg = saveSignature.mock.calls[0][0];
    expect(arg.id).toBe('sig');
    expect(JSON.parse(arg.data)).not.toHaveProperty('id');
  });

  it('deleteReusableSignature forwards the id', async () => {
    await mod.deleteReusableSignature('sig');
    expect(deleteSignature).toHaveBeenCalledWith('sig');
  });
});
