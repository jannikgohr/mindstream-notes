import { describe, expect, it } from 'vitest';
import {
  completeFilterKey,
  parseFilterToken,
  replaceWord,
  stripFilterTokens,
  wordAt
} from './query-tokens';

describe('wordAt', () => {
  it('finds the word the caret is in or at the end of', () => {
    expect(wordAt('garden tag:wo plan', 13)).toEqual({
      start: 7,
      end: 13,
      text: 'tag:wo'
    });
    expect(wordAt('garden ', 7)).toEqual({ start: 7, end: 7, text: '' });
  });
});

describe('parseFilterToken', () => {
  it('reads a key in any case and keeps the value as typed', () => {
    expect(parseFilterToken('TAG:Work/x')).toEqual({
      key: 'tag',
      value: 'Work/x'
    });
    expect(parseFilterToken('type:')).toEqual({ key: 'type', value: '' });
    expect(parseFilterToken('status:done')).toBeNull();
  });
});

describe('completeFilterKey', () => {
  it('completes only an unambiguous key', () => {
    expect(completeFilterKey('ta')).toBe('tag:');
    expect(completeFilterKey('Ty')).toBe('type:');
    expect(completeFilterKey('t')).toBeNull();
    expect(completeFilterKey('tag:')).toBeNull();
    expect(completeFilterKey('tax')).toBeNull();
  });
});

describe('stripFilterTokens', () => {
  it('leaves only the words to search for', () => {
    expect(stripFilterTokens('garden tag:wo  plan type:')).toBe('garden plan');
  });
});

describe('replaceWord', () => {
  it('swaps in a completion', () => {
    expect(replaceWord('a ta b', wordAt('a ta b', 4), 'tag:')).toEqual({
      text: 'a tag: b',
      caret: 6
    });
  });

  it('closes the gap a removed word leaves', () => {
    expect(replaceWord('a tag:x b', wordAt('a tag:x b', 7), '')).toEqual({
      text: 'a b',
      caret: 2
    });
    expect(replaceWord('tag:x', wordAt('tag:x', 5), '')).toEqual({
      text: '',
      caret: 0
    });
  });
});
