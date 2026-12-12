import { describe, expect, it } from 'vitest';
import {
  isNewerVersionRefusal,
  isStaleNote,
  rebaseText
} from './remote-change';

describe('rebaseText', () => {
  const base = 'one\ntwo\nthree\n';

  it('takes the other side when nothing changed here, and this side when nothing changed there', () => {
    expect(rebaseText(base, base, 'one\n2\nthree\n')).toBe('one\n2\nthree\n');
    expect(rebaseText(base, 'one\n2\nthree\n', base)).toBe('one\n2\nthree\n');
  });

  it('applies both edits when they are in different places, in either order', () => {
    const mine = 'ONE\ntwo\nthree\n';
    const theirs = 'one\ntwo\nthree\nfour\n';
    expect(rebaseText(base, mine, theirs)).toBe('ONE\ntwo\nthree\nfour\n');
    expect(rebaseText(base, theirs, mine)).toBe('ONE\ntwo\nthree\nfour\n');
  });

  it('keeps both versions of a part both sides changed', () => {
    const merged = rebaseText(
      base,
      'one\nmine\nthree\n',
      'one\ntheirs\nthree\n'
    );
    expect(merged).toBe('one\ntheirs\nmine\nthree\n');
  });

  it('merges several edits here around one elsewhere without repeating lines', () => {
    const mine = 'ONE\ntwo\nTHREE\n';
    const theirs = 'one\n2\nthree\n';
    expect(rebaseText(base, mine, theirs)).toBe('ONE\n2\nTHREE\n');
  });

  it('takes a deletion on one side and an edit elsewhere on the other', () => {
    expect(rebaseText(base, 'one\nthree\n', 'one\ntwo\nthree!\n')).toBe(
      'one\nthree!\n'
    );
  });

  it('applies an insertion next to a line the other side changed', () => {
    expect(rebaseText('a\nb\nc\n', 'A\nAA\nb\nc\n', 'a\nB\nc\n')).toBe(
      'A\nAA\nB\nc\n'
    );
  });

  it('applies an insertion in front of a line the other side changed', () => {
    const base = 'a\nb\nc\n';
    expect(rebaseText(base, 'a\nnew\nb\nc\n', 'a\nB\nc\n')).toBe(
      'a\nnew\nB\nc\n'
    );
    expect(rebaseText(base, 'a\nB\nc\n', 'a\nnew\nb\nc\n')).toBe(
      'a\nnew\nB\nc\n'
    );
  });

  it('keeps text added at the same place on both sides', () => {
    const merged = rebaseText(base, `${base}mine\n`, `${base}theirs\n`);
    expect(merged).toContain('mine\n');
    expect(merged).toContain('theirs\n');
    expect(merged.startsWith(base)).toBe(true);
  });
});

describe('save refusals', () => {
  it('tells a note a newer app converted from a stale save and other errors', () => {
    const newer = { code: 'refused', reason: 'note_schema_unknown' };
    const stale = { code: 'refused', reason: 'stale_note' };
    expect(isNewerVersionRefusal(newer)).toBe(true);
    expect(isNewerVersionRefusal(stale)).toBe(false);
    expect(isStaleNote(newer)).toBe(false);
    for (const other of [null, 'note_schema_unknown', new Error('x')])
      expect(isNewerVersionRefusal(other)).toBe(false);
  });
});
