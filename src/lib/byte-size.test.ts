import { afterEach, describe, expect, it } from 'vitest';
import { formatBytes } from './byte-size';
import { setLanguage } from './settings/i18n.svelte';

afterEach(() => setLanguage('en'));

describe('formatBytes', () => {
  it('picks the unit by size', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(1536)).toBe('1.5 KB');
    expect(formatBytes(5 * 1024 ** 2)).toBe('5.0 MB');
    expect(formatBytes(3 * 1024 ** 3)).toBe('3.00 GB');
  });

  it('writes the number the way the language does', () => {
    expect(formatBytes(1023)).toBe('1,023 B');
    setLanguage('de');
    expect(formatBytes(1536)).toBe('1,5 KB');
    expect(formatBytes(1500 * 1024 ** 3)).toBe('1.500,00 GB');
  });
});
