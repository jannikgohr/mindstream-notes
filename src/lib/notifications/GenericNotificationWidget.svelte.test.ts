import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor
} from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import GenericNotificationWidget from './GenericNotificationWidget.svelte';
import {
  notificationState,
  shownNotifications,
  upsertNotification
} from './store.svelte';

// See FileExplorer.svelte.test.ts.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

beforeEach(() => {
  notificationState.items = [];
});
afterEach(cleanup);

describe('GenericNotificationWidget', () => {
  it('dismisses a notice that has nothing to open', async () => {
    const notification = {
      id: 'account:signin',
      kind: 'account',
      widgetType: 'generic',
      createdAt: 0,
      data: { title: 'Signed in' }
    } as const;
    upsertNotification(notification);
    render(GenericNotificationWidget, { notification });

    await fireEvent.click(
      screen.getByRole('button', { name: 'Dismiss notification' })
    );

    expect(shownNotifications()).toEqual([]);
  });

  it('keeps the list open to say that trying again did not help', async () => {
    let settle = () => {};
    const onClose = vi.fn();
    const notification = {
      id: 'sync:failed',
      kind: 'sync-failed',
      widgetType: 'generic',
      createdAt: 0,
      data: { title: "Sync isn't working" },
      action: 'Try again',
      retry: true,
      onOpen: () => new Promise<void>((resolve) => (settle = resolve))
    } as const;
    upsertNotification(notification);
    render(GenericNotificationWidget, { notification, onClose });

    const retry = screen.getByRole<HTMLButtonElement>('button', {
      name: 'Try again'
    });
    await fireEvent.click(retry);
    expect(retry.disabled).toBe(true);
    expect(screen.queryByRole('status')).toBeNull();

    settle();
    await waitFor(() => screen.getByRole('status'));
    expect(retry.disabled).toBe(false);
    expect(onClose).not.toHaveBeenCalled();
  });
});
