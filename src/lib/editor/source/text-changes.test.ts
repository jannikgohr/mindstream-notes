import { expect, it } from 'vitest';
import { ChangeSet, Text } from '@codemirror/state';
import { lineChanges, trimmed } from './text-changes';

const texts = [
  '',
  '\n',
  'a',
  'a\n',
  'a\nb',
  'b\na',
  '\na\nb\n',
  'c\na\nb\nd',
  'ab'
];

it('turns one text into the other', () => {
  for (const before of texts) {
    for (const after of texts) {
      const { changes } = lineChanges(before, after);
      for (const run of [changes, changes.map((c) => trimmed(before, c))]) {
        const doc = Text.of(before.split('\n'));
        const now = ChangeSet.of(run, before.length).apply(doc).toString();
        expect(now, JSON.stringify([before, after])).toBe(after);
      }
    }
  }
});
