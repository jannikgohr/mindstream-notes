import { describe, expect, it } from 'vitest';
import pkg from '../../package.json';
import { problemDetails, redact } from './error-details';

describe('redact', () => {
  it.each([
    [
      'GET https://ann:hunter2@notes.example.com/api/v1/?token=abc#frag failed',
      'GET https://notes.example.com/api/v1/ failed'
    ],
    [
      'join https://n.example/join/u1#q3X9b2Lk8mZ0q3X9b2Lk8mZ0q3X9b2Lk8mZ0q3X9b2L',
      'join https://n.example/join/u1'
    ],
    [
      'Unexpected token \'h\', "hello "wor"... is not valid JSON',
      'Unexpected token \'h\', "…"... is not valid JSON'
    ],
    ['invalid type: string "my dia', 'invalid type: string "…"'],
    ['„Reise“ konnte nicht gelesen werden', '"…" konnte nicht gelesen werden'],
    [
      '“April “notes” about diagnosis "draft” closed before it was saved',
      '"…" closed before it was saved'
    ],
    [
      '„April „Notizen“ zur Diagnose "Entwurf“ wurde geschlossen',
      '"…" wurde geschlossen'
    ],
    ['Authorization: Token 9f8e7d', 'Authorization: …'],
    ['sent Bearer abcdefghijklmnopqrstuvwxyz', 'sent Bearer …'],
    ['refused token 9f8e7d', 'refused token …'],
    ['password=hunter two\nnext line', 'password= …\nnext line'],
    ['access_token=secretcode', 'access_token= …'],
    ['recovery ABCD-EF12-GH34-JK56-MN78 refused', 'recovery … refused'],
    ['recovery code ABCD-EFGH refused', 'recovery code …'],
    ['open file:///home/ann/My%20diary.md failed', 'open file://… failed'],
    ['wss://n.example/room?ticket=q3x9 closed', 'wss://n.example/room closed'],
    [
      'invalid argument: Export path escapes the archive: Family/My diary.md',
      'invalid argument: Export path escapes the archive: …'
    ],
    [
      'invalid argument: zip: invalid Zip archive: Duplicate filename: My diary.md',
      'invalid argument: zip: invalid Zip archive: Duplicate filename: …'
    ],
    [
      '“"2026" divorce notes https://n.example/case” closed before it was saved',
      '"…" closed before it was saved'
    ],
    [
      '“"2026" divorce notes for https://n.example/divorce/j…” closed',
      '"…" closed'
    ],
    [
      'Duplicate filename: Family/Divorce “plans.md\ninvalid type: string "x"',
      'Duplicate filename: …\ninvalid type: string "…"'
    ],
    [
      'Export file is not open: Family/Divorce/_assets/asset_1',
      'Export file is not open: …'
    ],
    [
      '„Siehe https://n.example/case“ wurde geschlossen',
      '"…" wurde geschlossen'
    ]
  ])('takes secrets and note text out of %s', (raw, safe) => {
    expect(redact(raw)).toBe(safe);
  });

  it.each([
    'database error: database or disk is full',
    'push notes: HTTP error 500: Internal server error',
    'server_protocol_too_old',
    'could not open folder: io error: No such file or directory (os error 2)',
    'cannot preserve /home/ann/.local/share/notes2/data.db while it is busy',
    'fetch shared folder col_12345: HTTP error 500! Internal server error',
    'session file corrupt: expected value at line 1 column 1',
    'keyring: Platform secure storage failure: No unlocked collection'
  ])('keeps %s', (raw) => {
    expect(redact(raw)).toBe(raw);
  });
});

it('gives the message, the version, the time and the cause', () => {
  const text = problemDetails({
    message: "Sync isn't working",
    cause: { code: 'refused', reason: 'server_failed', message: 'pull: 500' },
    at: Date.UTC(2026, 0, 2, 3, 4, 5)
  });
  expect(text).toContain(`Mindstream Notes ${pkg.version}`);
  expect(text).toContain('2026-01-02T03:04:05.000Z');
  expect(text).toContain("Sync isn't working");
  expect(text).toContain('refused, server_failed: pull: 500');
});
