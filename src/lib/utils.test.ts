import { describe, expect, it } from 'vitest';
import { cn, shortName } from './utils';

describe('cn', () => {
  it('merges and dedupes tailwind classes', () => {
    expect(cn('px-2', 'px-4')).toBe('px-4');
    expect(cn('text-sm', false && 'hidden', 'font-bold')).toBe(
      'text-sm font-bold'
    );
  });
});

describe('shortName', () => {
  it('keeps a name that fits', () => {
    expect(shortName('a'.repeat(50))).toBe('a'.repeat(50));
  });

  it('cuts a long one without splitting a character', () => {
    expect(shortName('😀'.repeat(51))).toBe(`${'😀'.repeat(50)}…`);
    expect(shortName(`${'a'.repeat(49)} rest`)).toBe(`${'a'.repeat(49)}…`);
  });
});
