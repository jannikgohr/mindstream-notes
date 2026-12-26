import { expect, it, vi } from 'vitest';
import { Fragment, Schema, Slice, type Node } from '@milkdown/kit/prose/model';
import { visibleCharCount } from './char-count';

const schema = new Schema({
  nodes: {
    doc: { content: 'paragraph+' },
    paragraph: { content: 'text*' },
    text: {}
  }
});
const paragraph = (text: string) =>
  schema.node('paragraph', null, text ? [schema.text(text)] : []);

it('counts characters without whitespace, and reads only changed blocks again', () => {
  const before = schema.node('doc', null, [
    paragraph('one two'),
    paragraph(''),
    paragraph('three\u00a0four')
  ]);
  expect(visibleCharCount(before)).toBe(15);

  const read = vi.spyOn(
    Object.getPrototypeOf(before) as Node,
    'textContent',
    'get'
  );
  const after = before.replace(
    1,
    4,
    new Slice(Fragment.from(schema.text('seven')), 0, 0)
  );
  expect(visibleCharCount(after)).toBe(17);
  expect(read).toHaveBeenCalledTimes(1);
  read.mockRestore();
});
