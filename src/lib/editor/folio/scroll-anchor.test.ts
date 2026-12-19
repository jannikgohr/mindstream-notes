import { Text } from '@codemirror/state';
import { describe, expect, it } from 'vitest';
import { anchorPos } from './scroll-anchor';

const doc = (...lines: string[]) => Text.of(lines);

describe('anchorPos', () => {
  const note = doc('# Title', '', 'one', '', 'two', '', 'three');
  const two = note.line(5).from;

  it('keeps the line the anchor names', () => {
    expect(anchorPos(note, { pos: two, below: 0, text: 'two' })).toBe(two);
  });

  it('follows its line when lines above it went', () => {
    const cut = doc('two', '', 'three');
    expect(anchorPos(cut, { pos: two, below: 0, text: 'two' })).toBe(0);
  });

  it('follows its line when lines were added above it', () => {
    const grown = doc('new', '', ...note.toJSON());
    expect(anchorPos(grown, { pos: two, below: 0, text: 'two' })).toBe(
      grown.line(7).from
    );
  });

  it('starts its line when the position fell inside it', () => {
    const long = doc('a', 'a long paragraph that wraps');
    expect(anchorPos(long, { pos: 6, below: 0, text: long.line(2).text })).toBe(
      2
    );
  });

  it('tells apart blocks that start with the same line', () => {
    const code = doc('```js', 'a', '```', '', '```js', 'b', '```');
    const second = '```js\nb\n```';
    const blocks = [
      { from: 0, to: code.line(3).to },
      { from: code.line(5).from, to: code.length }
    ];
    const blockAt = (pos: number) =>
      blocks.find((b) => b.from <= pos && pos <= b.to) ?? code.lineAt(pos);
    expect(anchorPos(code, { pos: 0, below: 0, text: second }, blockAt)).toBe(
      code.line(5).from
    );
  });

  it('passes over its text inside a block that starts elsewhere', () => {
    const note = doc('```mermaid', 'graph TD', '```', '', 'x', '', 'graph TD');
    const diagram = { from: 0, to: note.line(3).to };
    const blockAt = (pos: number) =>
      pos <= diagram.to ? diagram : note.lineAt(pos);
    const anchor = { pos: 0, below: 0, text: 'graph TD' };
    expect(anchorPos(note, anchor, blockAt)).toBe(note.line(7).from);
  });

  it('takes the copy nearest to where it was', () => {
    const twice = doc('two', '', 'x', '', 'two', '', 'y');
    expect(anchorPos(twice, { pos: 7, below: 0, text: 'two' })).toBe(
      twice.line(5).from
    );
  });

  it('stays at its position when no line holds its text', () => {
    expect(anchorPos(note, { pos: two, below: 0, text: 'gone' })).toBe(two);
    expect(anchorPos(doc('a'), { pos: two, below: 0, text: 'gone' })).toBe(1);
  });
});
