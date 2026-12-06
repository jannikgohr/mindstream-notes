import { describe, expect, it, vi } from 'vitest';

// Stub the actual widget components so invoking a loader resolves instantly
// (importing the real Svelte components pulls in a heavy chain).
vi.mock('./GenericNotificationWidget.svelte', () => ({
  default: 'GenericWidget'
}));
vi.mock('./UpdateNotificationWidget.svelte', () => ({
  default: 'UpdateWidget'
}));
vi.mock('./ShareInviteNotificationWidget.svelte', () => ({
  default: 'ShareInviteWidget'
}));

import {
  FALLBACK_NOTIFICATION_WIDGET_LOADER,
  NOTIFICATION_WIDGET_LOADERS
} from './widgets';

describe('NOTIFICATION_WIDGET_LOADERS', () => {
  it('uses the shared fallback loader for the generic type', () => {
    expect(NOTIFICATION_WIDGET_LOADERS.generic).toBe(
      FALLBACK_NOTIFICATION_WIDGET_LOADER
    );
  });

  it('resolves each loader to its widget component default export', async () => {
    expect(await NOTIFICATION_WIDGET_LOADERS.generic()).toBe('GenericWidget');
    expect(await NOTIFICATION_WIDGET_LOADERS['share-invite']()).toBe(
      'ShareInviteWidget'
    );
    expect(await NOTIFICATION_WIDGET_LOADERS.update()).toBe('UpdateWidget');
  });
});
