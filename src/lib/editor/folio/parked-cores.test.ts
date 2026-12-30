import { afterEach, describe, expect, it } from 'vitest';
import * as Y from 'yjs';
import {
  PARKED_CORE_LIMIT,
  dropParked,
  parkCore,
  parkScroll,
  takeParkedCore,
  takeParkedScroll
} from './parked-cores';

function core(doc = new Y.Doc()) {
  const c = {
    doc,
    freed: 0,
    encodeUpdate: () => Y.encodeStateAsUpdate(doc),
    free: () => void c.freed++
  };
  return c;
}

function typed(text: string, doc = new Y.Doc()) {
  doc.getText('t').insert(doc.getText('t').length, text);
  return doc;
}

const parkedIds: string[] = [];
function park(id: string, c: ReturnType<typeof core>) {
  parkedIds.push(id);
  parkCore(id, c);
}

afterEach(() => {
  for (const id of parkedIds.splice(0)) dropParked(id);
});

describe('parked Folio cores', () => {
  it('reuses a core whose state the stored note holds, with later edits from sync', () => {
    const c = core(typed('mine'));
    park('n1', c);
    const stored = new Y.Doc();
    Y.applyUpdate(stored, c.encodeUpdate());
    typed(' and theirs', stored);

    expect(takeParkedCore('n1', Y.encodeStateAsUpdate(stored))).toBe(c);
    expect(c.freed).toBe(0);
    expect(takeParkedCore('n1', Y.encodeStateAsUpdate(stored))).toBeNull();
  });

  it('frees a core whose note was replaced, so its text cannot come back', () => {
    const c = core(typed('discarded'));
    park('n2', c);

    const replaced = Y.encodeStateAsUpdate(typed('server copy'));
    expect(takeParkedCore('n2', replaced)).toBeNull();
    expect(c.freed).toBe(1);
  });

  it('frees a core when the stored note lacks a deletion the core made', () => {
    const doc = typed('abc');
    const before = Y.encodeStateAsUpdate(doc);
    doc.getText('t').delete(1, 1);
    const c = core(doc);
    park('n3', c);

    expect(takeParkedCore('n3', before)).toBeNull();
    expect(c.freed).toBe(1);
  });

  it('frees the oldest core over the limit and a replaced core for the same note', () => {
    const cores = Array.from({ length: PARKED_CORE_LIMIT + 1 }, () => core());
    cores.forEach((c, i) => park(`limit-${i}`, c));
    expect(cores.map((c) => c.freed)).toEqual([
      1,
      ...Array(PARKED_CORE_LIMIT).fill(0)
    ]);

    const again = core();
    park('limit-1', again);
    expect(cores[1].freed).toBe(1);
    expect(again.freed).toBe(0);
  });

  it('frees on request, once', () => {
    const c = core();
    park('n4', c);
    dropParked('n4');
    dropParked('n4');
    expect(c.freed).toBe(1);
  });

  it('gives a scroll position back once, and forgets it with a closed tab', () => {
    parkScroll('s1', { pos: 40, below: 3, text: 'x' });
    expect(takeParkedScroll('s1')).toEqual({ pos: 40, below: 3, text: 'x' });
    expect(takeParkedScroll('s1')).toBeNull();

    parkScroll('s2', { pos: 40, below: 3, text: 'x' });
    dropParked('s2');
    expect(takeParkedScroll('s2')).toBeNull();
  });
});
