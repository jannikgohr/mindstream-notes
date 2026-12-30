import { expect, it } from 'vitest';
import { describeStorageFailure } from './storage-failure';

const NO_ROOM = /no room/;
const NOT_ALLOWED = /doesn't let the app write/;
const OTHER = /refused to store/;

it.each([
  ['database', 'database error: database or disk is full', NO_ROOM],
  ['io', 'io error: No space left on device (os error 28)', NO_ROOM],
  ['io', 'io error: Zu wenig Speicherplatz (os error 112)', NO_ROOM],
  [
    'database',
    'database error: attempt to write a readonly database',
    NOT_ALLOWED
  ],
  ['io', 'io error: Zugriff verweigert (os error 5)', NOT_ALLOWED],
  // Its code was lost on the way.
  ['unknown', 'database error: disk I/O error', OTHER],
  ['timeout', 'Storage request timed out', OTHER]
])('explains %s: %s', (code, message, sentence) => {
  expect(describeStorageFailure({ code, message })).toMatch(sentence);
});

it('leaves a failure that is not of the storage to others', () => {
  expect(
    describeStorageFailure({ code: 'refused', message: 'HTTP error 500' })
  ).toBeNull();
});
