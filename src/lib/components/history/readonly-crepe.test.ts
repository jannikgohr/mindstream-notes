import { expect, it, onTestFinished, vi } from 'vitest';
import { editorViewCtx } from '@milkdown/kit/core';
import { historyCrepe } from './readonly-crepe';

it('updates the editor once for all list items drawn in a frame', async () => {
  const frame: FrameRequestCallback[] = [];
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) =>
    frame.push(callback)
  );
  onTestFinished(() => void vi.unstubAllGlobals());
  const crepe = historyCrepe(
    document.createElement('div'),
    '- item\n'.repeat(30)
  );
  await crepe.create();
  onTestFinished(async () => void (await crepe.destroy()));
  const view = crepe.editor.action((ctx) => ctx.get(editorViewCtx));
  const update = vi.spyOn(view, 'updateState');
  const drawn = frame.splice(0);
  expect(drawn.length).toBeGreaterThanOrEqual(30);
  for (const callback of drawn) callback(0);
  expect(update).toHaveBeenCalledTimes(1);
});
