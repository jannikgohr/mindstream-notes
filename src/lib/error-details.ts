/**
 * What "Copy details" puts on the clipboard: the message on screen, the app
 * version, the time and the raw cause, for a bug report. A raw cause can quote
 * a note, an address or a key, so it goes through `redact` first.
 */
import { isCommandError, toErrorMessage } from '$lib/api/errors';
import pkg from '../../package.json';

export interface Problem {
  message: string;
  cause: unknown;
  /** When it happened, in milliseconds. */
  at: number;
}

const URLS = /\b[a-z][a-z\d+.-]*:\/\/[^\s"'<>“”„«»]+/gi;
/** From the first quote mark of any kind to the last, since a quoted text can
 *  hold more of them, and to the end where the last one was cut off. */
const QUOTED = /["“”„«»](?:[\s\S]*["“”„«»]|[\s\S]*$)/;
/** What names a secret, with the rest of its line. */
const NAMED = [
  /((?:password|passphrase|secret|token|key(?!ring)|authorization|cookie)[\w-]*\s*[=:]).*/gi,
  /\b(bearer|basic)\s.*/gi,
  /\b(token)\s+(?=\S*\d)\S+/gi,
  /\b(recovery (?:code|key)s?)\b.*/gi
];
/** An exported file is named after its note, its folders after the note's.
 *  A quote mark can be part of the name, so this goes before `QUOTED`. */
const FILES =
  /((?:path|file|filename)\b[^:\n]*:)\s(?:[^\n/]*\/.*|.*\.\w+[^\w\n]*)$/gim;
/** Long runs of letters and digits: keys, tokens and ids look like this. */
const TOKENS = [
  /(?=[\w+=-]*\d)(?=[\w+=-]*[a-z])[\w+=-]{20,}/gi,
  /[a-z\d+=]{32,}/gi
];

/** `text` without what could be a secret or part of a note. */
export function redact(text: string): string {
  let out = text.slice(0, 2000).replace(URLS, (raw) => {
    try {
      const { protocol, host, pathname } = new URL(raw);
      return /^(?:http|ws)s?:$/.test(protocol)
        ? `${protocol}//${host}${pathname}`
        : `${protocol}//…`;
    } catch {
      return '…';
    }
  });
  out = out.replace(FILES, '$1 …').replace(QUOTED, '"…"');
  for (const name of NAMED) out = out.replace(name, '$1 …');
  for (const token of TOKENS) out = out.replace(token, '…');
  return out;
}

export function problemDetails({ message, cause, at }: Problem): string {
  const kind = isCommandError(cause)
    ? [cause.code, (cause as { reason?: unknown }).reason]
        .filter((word) => typeof word === 'string')
        .join(', ')
    : cause instanceof Error
      ? cause.name
      : '';
  const raw = redact(toErrorMessage(cause));
  return [
    `Mindstream Notes ${pkg.version}`,
    navigator.userAgent,
    new Date(at).toISOString(),
    redact(message),
    kind ? `${redact(kind)}: ${raw}` : raw
  ].join('\n');
}
