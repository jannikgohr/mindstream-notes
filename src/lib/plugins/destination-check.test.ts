import { expect, it } from 'vitest';
import { destinationProblem } from './destination-check';

it('says nothing until a URL is entered', () => {
  expect(destinationProblem('', 'https:')).toBeNull();
  expect(destinationProblem(undefined, 'https:')).toBeNull();
});

it('asks for a full http or https URL', () => {
  for (const value of ['localhost:11434', 'ftp://h/v1', 'not a url'])
    expect(destinationProblem(value, 'http:')).toBe('notUrl');
  expect(destinationProblem('http://h:11434/v1', 'http:')).toBeNull();
});

it('flags a plain-HTTP server an HTTPS page cannot reach', () => {
  expect(destinationProblem('http://gpu.lan:11434/v1', 'https:')).toBe(
    'mixedContent'
  );
  expect(destinationProblem('https://gpu.lan/v1', 'https:')).toBeNull();
  for (const local of [
    'http://localhost:11434/v1',
    'http://ollama.localhost/v1',
    'http://127.0.0.1:11434/v1',
    'http://[::1]:11434/v1'
  ])
    expect(destinationProblem(local, 'https:')).toBeNull();
});
