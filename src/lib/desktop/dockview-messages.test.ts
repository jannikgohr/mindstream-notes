import { afterEach, describe, expect, it } from 'vitest';
import { setLanguage } from '$lib/settings/i18n.svelte';
import { dockviewMessages } from './dockview-messages';

afterEach(() => setLanguage('en'));

describe('dockviewMessages', () => {
  it('follows a language change made after Dockview got them', () => {
    const messages = dockviewMessages();
    expect(messages.closeTab?.('Inbox')).toBe('Close Inbox');
    setLanguage('de');
    expect(messages.closeTab?.('Inbox')).toBe('Inbox schließen');
  });
});
