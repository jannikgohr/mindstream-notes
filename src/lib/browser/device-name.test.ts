import { describe, expect, it } from 'vitest';
import { browserDeviceName } from './device-name';

describe('browserDeviceName', () => {
  it('names the browser and the system', () => {
    expect(
      browserDeviceName(
        'Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0'
      )
    ).toBe('Mindstream Notes (Firefox, Linux)');
    expect(
      browserDeviceName(
        'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36 Edg/140.0.0.0'
      )
    ).toBe('Mindstream Notes (Edge, Windows)');
    expect(
      browserDeviceName(
        'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1'
      )
    ).toBe('Mindstream Notes (Safari, iOS)');
  });

  it('falls back when it recognises neither', () => {
    expect(browserDeviceName('curl/8.0')).toBe('Mindstream Notes (Browser)');
  });
});
