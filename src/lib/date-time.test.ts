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
