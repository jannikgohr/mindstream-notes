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

export function formatNoteDateTime(iso: string): string {
  try {
    return new Intl.DateTimeFormat(dateLocale(), NOTE_DATE_TIME_FORMAT).format(
      new Date(iso)
    );
  } catch {
    return iso;
  }
}
