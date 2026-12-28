import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const syncOnReturn = vi.hoisted(() => vi.fn(async () => {}));
vi.mock('$lib/api/sync', () => ({ syncOnReturn }));
const { watchUserReturn } = await import('./user-return');

let stop = () => {};
beforeEach(() => {
  vi.useFakeTimers();
  syncOnReturn.mockClear();
  stop = watchUserReturn();
});
afterEach(() => {
  stop();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const raise = async (...events: string[]) => {
  for (const event of events)
    (event === 'visibilitychange' ? document : window).dispatchEvent(
      new Event(event)
    );
  await vi.runAllTimersAsync();
};

it('takes the events of one return as one', async () => {
  await raise('focus', 'visibilitychange', 'online');
  expect(syncOnReturn).toHaveBeenCalledTimes(1);
  await raise('online');
  expect(syncOnReturn).toHaveBeenCalledTimes(2);
  stop();
  await raise('focus', 'visibilitychange', 'online');
  expect(syncOnReturn).toHaveBeenCalledTimes(2);
});

it('says nothing while the page is hidden or offline', async () => {
  vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  await raise('visibilitychange', 'online');
  vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  vi.spyOn(navigator, 'onLine', 'get').mockReturnValue(false);
  await raise('focus');
  expect(syncOnReturn).not.toHaveBeenCalled();
});
