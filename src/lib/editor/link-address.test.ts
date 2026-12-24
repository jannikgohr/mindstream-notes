import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { isTauri, openExternalUrl } = vi.hoisted(() => ({
  isTauri: vi.fn<() => boolean>(),
  openExternalUrl: vi.fn()
}));
vi.mock('$lib/api/core', () => ({ isTauri }));
vi.mock('$lib/api/external-url', () => ({ openExternalUrl }));

import { followLinks, isLinkAddress } from './link-address';

describe('isLinkAddress', () => {
  it.each([
    'javascript:alert(1)',
    'JavaScript:alert(1)',
    '  javascript:alert(1)',
    '\u0001javascript:alert(1)',
    'java\tscript:alert(1)',
    'java\r\nscript:alert(1)',
    'javascript\n:alert(1)',
    'data:text/html,x',
    'vbscript:x'
  ])('denies %j', (address) => {
    expect(isLinkAddress(address)).toBe(false);
  });

  it.each([
    'https://example.com/?q=javascript:alert(1)',
    'mailto:a@example.com',
    'mindstream://note/abc',
    'zotero://select/items/1',
    'obsidian://open?vault=a',
    'data.md',
    '#javascript:x'
  ])('allows %j', (address) => {
    expect(isLinkAddress(address)).toBe(true);
  });
});

describe('followLinks', () => {
  let host: HTMLDivElement;
  const atBody = vi.fn();

  beforeEach(() => {
    openExternalUrl.mockReset();
    atBody.mockReset();
    host = document.createElement('div');
    document.body.append(host);
    document.body.addEventListener('click', atBody);
    followLinks(host);
  });
  afterEach(() => {
    document.body.removeEventListener('click', atBody);
    host.remove();
    vi.restoreAllMocks();
  });

  function press(href: string, type = 'click', button = 0) {
    host.innerHTML = '<a><em>Link</em></a>';
    const link = host.querySelector('a')!;
    link.setAttribute('href', href);
    const event = new MouseEvent(type, {
      button,
      bubbles: true,
      cancelable: true
    });
    host.querySelector('em')!.dispatchEvent(event);
    return { link, event };
  }

  it.each([
    ['click', 0],
    ['auxclick', 1]
  ])('never lets the web view leave the app on a %s', (type, button) => {
    isTauri.mockReturnValue(true);
    const web = press('https://example.com/', type, button);
    expect(web.event.defaultPrevented).toBe(true);
    expect(openExternalUrl.mock.calls).toEqual([['https://example.com/']]);
    // The shell plugin opens what reaches the body.
    expect(atBody).not.toHaveBeenCalled();
    expect(
      press('zotero://select/items/1', type, button).event.defaultPrevented
    ).toBe(true);
  });

  it.each([true, false])(
    'follows no code and no page of the app (native: %s)',
    (native) => {
      isTauri.mockReturnValue(native);
      const assign = vi.spyOn(location, 'assign').mockReturnValue();
      for (const href of [
        'javascript:alert(1)',
        '',
        'other/page.md',
        'about:blank',
        'file:///etc/passwd',
        'Chapter 1: Intro.md',
        'zotero://[::1',
        'mindstream://note/abc'
      ])
        expect(press(href).event.defaultPrevented).toBe(true);
      expect(openExternalUrl).not.toHaveBeenCalled();
      expect(assign).not.toHaveBeenCalled();
      expect(atBody).not.toHaveBeenCalled();
    }
  );

  it('lets a browser open web links in a new tab and other apps from here', () => {
    isTauri.mockReturnValue(false);
    const assign = vi.spyOn(location, 'assign').mockReturnValue();
    const web = press('https://example.com/');
    expect(web.event.defaultPrevented).toBe(false);
    expect(web.link.target).toBe('_blank');
    const app = press('zotero://select/items/1');
    expect(app.event.defaultPrevented).toBe(true);
    expect(assign.mock.calls).toEqual([['zotero://select/items/1']]);
    // A click that got further would open the Kanban card around the link.
    expect(atBody).not.toHaveBeenCalled();
  });

  it('leaves a press with the right button alone', () => {
    isTauri.mockReturnValue(true);
    expect(
      press('https://example.com/', 'auxclick', 2).event.defaultPrevented
    ).toBe(false);
  });
});
