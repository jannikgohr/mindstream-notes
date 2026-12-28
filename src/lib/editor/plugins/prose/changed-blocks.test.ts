import { describe, expect, it, vi } from 'vitest';
import { Schema, type Node as ProseNode } from '@milkdown/kit/prose/model';
import { Decoration, DecorationSet } from '@milkdown/kit/prose/view';
import { rebuildChangedBlocks } from './changed-blocks';

const schema = new Schema({
  nodes: {
    doc: { content: 'block+' },
    paragraph: { group: 'block', content: 'text*' },
    quote: { group: 'block', content: 'block+' },
    text: {}
  }
});

const p = (text: string) =>
  schema.node('paragraph', null, text ? [schema.text(text)] : []);
const quote = (...texts: string[]) => schema.node('quote', null, texts.map(p));
const doc = (...blocks: ProseNode[]) => schema.node('doc', null, blocks);

/** Marks every "x", with a widget before it. */
function build(doc: ProseNode, from: number, to: number): Decoration[] {
  const out: Decoration[] = [];
  doc.nodesBetween(from, to, (node, pos) => {
    [...(node.text ?? '')].forEach((char, i) => {
      if (char !== 'x') return;
      out.push(Decoration.widget(pos + i, () => document.createElement('i')));
      out.push(Decoration.inline(pos + i, pos + i + 1, { class: 'x' }));
    });
  });
  return out;
}
const all = (doc: ProseNode) =>
  DecorationSet.create(doc, build(doc, 0, doc.content.size));
const places = (set: DecorationSet) =>
  set
    .find()
    .map(({ from, to }) => [from, to])
    .sort((a, b) => a[0] - b[0] || a[1] - b[1]);

describe('rebuildChangedBlocks', () => {
  const a = p('axb');
  const b = quote('x', 'cxx');
  const c = p('no mark');
  const d = p('x');

  it.each<[string, ProseNode, ProseNode]>([
    ['a letter typed', doc(a, b, c, d), doc(a, b, p('no xmark'), d)],
    ['a block split', doc(a, b, c, d), doc(p('ax'), p('b'), b, c, d)],
    ['a block added first', doc(a, b), doc(d, a, b)],
    ['a block added last', doc(a, b), doc(a, b, d)],
    ['a block removed', doc(a, b, c, d), doc(a, c, d)],
    ['blocks swapped', doc(a, b, c, d), doc(b, a, c, d)],
    ['one of equal blocks removed', doc(d, d, d), doc(d, d)],
    ['a change inside a nested block', doc(a, b, d), doc(a, quote('x'), d)],
    ['two far apart changes', doc(a, b, d), doc(p('xx'), b, p('y'))],
    ['the last mark removed', doc(d), doc(c)],
    ['the first mark added', doc(c), doc(d)],
    ['everything replaced', doc(a, b), doc(c, d)]
  ])('matches a full build after %s', (_, before, after) => {
    const set = rebuildChangedBlocks(all(before), before, after, build);
    expect(places(set)).toEqual(places(all(after)));
  });

  it('builds only the changed blocks', () => {
    const before = doc(a, b, c, d);
    const after = doc(a, b, p('no marks'), d);
    const built = vi.fn(build);
    rebuildChangedBlocks(all(before), before, after, built);
    const from = a.nodeSize + b.nodeSize;
    expect(built.mock.calls).toEqual([[after, from, from + c.nodeSize + 1]]);
  });

  it('builds nothing for a whole-document replacement with the same blocks', () => {
    const before = doc(a, b, c, d);
    const built = vi.fn(build);
    const set = all(before);
    expect(rebuildChangedBlocks(set, before, doc(a, b, c, d), built)).toBe(set);
    expect(built).not.toHaveBeenCalled();
  });
});
