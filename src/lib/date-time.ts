import { i18n } from '$lib/settings/i18n.svelte';

const NOTE_DATE_TIME_FORMAT: Intl.DateTimeFormatOptions = {
  day: '2-digit',
  month: 'short',
  hour: '2-digit',
  minute: '2-digit'
};

/** The locale for dates in the UI: the system's, for its region (en-GB), or
 *  the app's language when that is not the language the system speaks. */
export function dateLocale(): string {
  const system = new Intl.DateTimeFormat().resolvedOptions().locale;
  return system.split('-')[0] === i18n.language ? system : i18n.language;
}

let shared: {
  language: string;
  locale: string;
  thisYear: number;
  withoutYear?: Intl.DateTimeFormat;
  withYear?: Intl.DateTimeFormat;
} | null = null;

/** Making a formatter takes about 0.3 ms, so a list shares one while it draws.
 *  The next one is new and sees a changed system locale or time zone. */
function noteDateTimeFormat(date: Date): Intl.DateTimeFormat {
  const { language } = i18n;
  if (shared?.language !== language) {
    shared = {
      language,
      locale: dateLocale(),
      thisYear: new Date().getFullYear()
    };
    queueMicrotask(() => (shared = null));
  }
  if (date.getFullYear() === shared.thisYear)
    return (shared.withoutYear ??= new Intl.DateTimeFormat(
      shared.locale,
      NOTE_DATE_TIME_FORMAT
    ));
  return (shared.withYear ??= new Intl.DateTimeFormat(shared.locale, {
    ...NOTE_DATE_TIME_FORMAT,
    year: 'numeric'
  }));
}

/** Day, month and time, with the year when it is not the current one. */
export function formatNoteDateTime(iso: string): string {
  try {
    const date = new Date(iso);
    return noteDateTimeFormat(date).format(date);
  } catch {
    return iso;
  }
}
