import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import GenericNotificationWidget from './GenericNotificationWidget.svelte';
import {
  notificationState,
  shownNotifications,
  upsertNotification
} from './store.svelte';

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
});
