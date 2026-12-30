import { Schema, type Node } from '@milkdown/kit/prose/model';
import { computeDocDiff } from '@milkdown/plugin-diff';
import { describe, expect, it } from 'vitest';
import { isTaskChange, wholeBlockChanges } from './diff-blocks';

const schema = new Schema({
  nodes: {
    doc: { content: 'block+' },
    paragraph: { group: 'block', content: 'text*' },
    code_block: {
      group: 'block',
      content: 'text*',
      code: true,
      attrs: { language: { default: '' } }
    },
    bullet_list: {
      group: 'block',
      content: 'list_item+',
      attrs: { spread: { default: false } }
    },
    list_item: {
      content: 'paragraph block*',
      attrs: { checked: { default: null }, label: { default: '•' } }
    },
    text: {}
  }
});
const { doc, paragraph, code_block, bullet_list, list_item } = schema.nodes;
const p = (text: string) => paragraph.create(null, schema.text(text));
const code = (text: string, language = 'js') =>
  code_block.create({ language }, text ? schema.text(text) : null);
const item = (checked: boolean | null, ...content: Node[]) =>
  list_item.create({ checked }, content);
const list = (...items: Node[]) => bullet_list.create(null, items);

/** What each change removes from the first document and adds from the second. */
function changed(a: Node[], b: Node[]) {
  const from = doc.create(null, a);
  const to = doc.create(null, b);
  return wholeBlockChanges(from, to, computeDocDiff(from, to) as never).map(
    (change) => ({
      out: from.slice(change.fromA, change.toA).content.toString(),
      in: to.slice(change.fromB, change.toB).content.toString(),
      task: isTaskChange(from, to, change)
    })
  );
}

describe('wholeBlockChanges', () => {
  it('takes a code block as a whole, however many places changed', () => {
    expect(
      changed(
        [p('before'), code('let a = 1;\nlet b = 1;'), p('one')],
        [p('before'), code('let a = 2;\nlet b = 2;'), p('two')]
      )
    ).toEqual([
      {
        out: '<code_block("let a = 1;\\nlet b = 1;")>',
        in: '<code_block("let a = 2;\\nlet b = 2;")>',
        task: false
      },
      { out: '<"one">', in: '<"two">', task: false }
    ]);
  });

  it('takes a code block whose language or last line changed', () => {
    for (const next of [code('a', 'ts'), code('a\nb'), code('')])
      expect(changed([code('a')], [next])).toEqual([
        { out: '<code_block("a")>', in: `<${next}>`, task: false }
      ]);
  });

  it('takes a ticked task with its line, but not the tasks below it', () => {
    const nested = list(item(false, p('nested')));
    expect(
      changed(
        [list(item(false, p('milk'), nested), item(true, p('same')))],
        [list(item(true, p('oat milk'), nested), item(true, p('same')))]
      )
    ).toEqual([
      {
        out: '<list_item(paragraph("milk"))>',
        in: '<list_item(paragraph("oat milk"))>',
        task: true
      }
    ]);
  });

  it('finds the ticked task in a list whose spacing changed too', () => {
    const loose = (checked: boolean) =>
      bullet_list.create({ spread: checked }, item(checked, p('milk')));
    expect(changed([loose(false)], [loose(true)])).toEqual([
      {
        out: '<list_item(paragraph("milk"))>',
        in: '<list_item(paragraph("milk"))>',
        task: true
      }
    ]);
  });

  it('leaves changed text, added and removed blocks as they are', () => {
    expect(
      changed(
        [list(item(false, p('one'))), code('gone')],
        [list(item(false, p('two')), item(true, p('new')))]
      )
    ).toEqual([
      { out: '<"one">', in: '<"two">', task: false },
      { out: '<>', in: '<list_item(paragraph("new"))>', task: false },
      { out: '<code_block("gone")>', in: '<>', task: false }
    ]);
  });
});
