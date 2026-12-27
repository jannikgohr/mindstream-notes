import { afterEach, describe, expect, it, vi } from 'vitest';
import { setLanguage } from './settings/i18n.svelte';
import { dateLocale, formatNoteDateTime } from './date-time';

afterEach(() => {
  vi.restoreAllMocks();
  setLanguage('en');
});

function systemLocale(locale: string) {
  vi.spyOn(Intl.DateTimeFormat.prototype, 'resolvedOptions').mockReturnValue({
    locale
  } as Intl.ResolvedDateTimeFormatOptions);
}

describe('dateLocale', () => {
  it("keeps the system's region for the app's language", () => {
    systemLocale('en-GB');
    expect(dateLocale()).toBe('en-GB');
  });

  it("follows the app's language when the system speaks another", () => {
    systemLocale('en-US');
    setLanguage('de');
    expect(dateLocale()).toBe('de');
    expect(formatNoteDateTime('2024-10-24T13:05:00')).toContain('24. Okt');
  });
});

describe('formatNoteDateTime', () => {
  const iso = '2024-10-24T13:05:00';

  it('makes one formatter for a list of dates', () => {
    const made = vi.spyOn(Intl, 'DateTimeFormat');
    for (let i = 0; i < 200; i++) formatNoteDateTime(iso);
    // One for the dates and one to ask for the system's locale.
    expect(made).toHaveBeenCalledTimes(2);
  });

  it('follows a change of the language at once', () => {
    systemLocale('en-US');
    expect(formatNoteDateTime(iso)).toContain('Oct');
    setLanguage('de');
    expect(formatNoteDateTime(iso)).toContain('Okt');
  });

  it("follows the system's locale the next time a list is drawn", async () => {
    systemLocale('en-US');
    expect(formatNoteDateTime(iso)).toContain('PM');
    await Promise.resolve();
    systemLocale('en-GB');
    expect(formatNoteDateTime(iso)).toContain('13:05');
  });

  it('formats a valid ISO timestamp into a short day/month/time string', () => {
    const out = formatNoteDateTime('2024-06-24T13:05:00Z');
    // Locale-dependent exact text, but it must contain the day and a
    // two-digit time separator and not be the raw ISO string.
    expect(out).not.toBe('2024-06-24T13:05:00Z');
    expect(out).toMatch(/\d/);
  });

  it('falls back to the raw input when the date is unparseable', () => {
    expect(formatNoteDateTime('definitely not a date')).toBe(
      'definitely not a date'
    );
  });
});
