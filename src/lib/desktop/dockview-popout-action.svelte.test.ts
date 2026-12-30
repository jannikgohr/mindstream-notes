import { afterEach, expect, it, vi } from 'vitest';
import { tick } from 'svelte';
import { setLanguage } from '$lib/settings/i18n.svelte';

vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  isTauri: () => true
}));

import { PopoutHeaderAction } from './dockview-popout-action.svelte';

afterEach(() => {
  setLanguage('en');
  document.body.replaceChildren();
});

it('names its button in the language set after it was made', async () => {
  const action = new PopoutHeaderAction(null);
  document.body.append(action.element);
  await tick();
  const button = action.element.querySelector('button')!;
  expect(button.getAttribute('aria-label')).toBe('Open in new window');

  setLanguage('de');
  await tick();
  expect(button.getAttribute('aria-label')).toBe('In neuem Fenster öffnen');

  vi.useFakeTimers();
  button.dispatchEvent(new PointerEvent('pointerenter'));
  vi.runAllTimers();
  vi.useRealTimers();
  expect(document.querySelector('[role=tooltip]')?.textContent).toBe(
    'In neuem Fenster öffnen'
  );
  action.dispose();
});
