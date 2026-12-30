import { describe, expect, it } from 'vitest';
import * as Y from 'yjs';
import { watchRemovedText } from './removed-text';

const PEER = Symbol('peer');

/** This device's editor and a peer's, joined by a room. */
function room(start = '') {
  const mine = new Y.Doc();
  const theirs = new Y.Doc();
  theirs.getText().insert(0, start);
  Y.applyUpdate(mine, Y.encodeStateAsUpdate(theirs));
  mine.on('update', (update: Uint8Array, origin: unknown) => {
    if (origin !== PEER) Y.applyUpdate(theirs, update, 'room');
  });
  theirs.on('update', (update: Uint8Array, origin: unknown) => {
    if (origin !== 'room') Y.applyUpdate(mine, update, PEER);
  });
  // As an editor does, which changes what it shows once the document tells it.
  let shown = start;
  const text = mine.getText();
  text.observe(() => (shown = text.toJSON()));
  const removed: string[] = [];
  const watch = watchRemovedText(mine, {
    isPeer: (origin) => origin === PEER,
    document: () => shown,
    onRemoved: (before) => removed.push(before)
  });
  return { mine, text, theirs, peer: theirs.getText(), removed, watch };
}

describe('watchRemovedText', () => {
  it('gives the note as it was before a peer removed what was written here', () => {
    const { text, peer, removed } = room('Draft.');
    text.insert(6, ' Call Ada on Monday.');
    peer.delete(6, 20);
    expect(removed).toEqual(['Draft. Call Ada on Monday.']);
    expect(text.toJSON()).toBe('Draft.');
  });

  it('sees text swapped for as much other text', () => {
    const { text, theirs, peer, removed } = room();
    text.insert(0, 'Call Ada on Monday.');
    theirs.transact(() => {
      peer.delete(0, 19);
      peer.insert(0, 'Something different');
    });
    expect(removed).toEqual(['Call Ada on Monday.']);
  });

  it('leaves out text of peers, text in a version and removals made here', () => {
    const { mine, text, peer, removed, watch } = room('Written by somebody.');
    peer.delete(0, 20);
    text.insert(0, 'In a version by now.');
    watch.kept();
    text.insert(20, ' New');
    // One stretch of text, most of which the version has.
    peer.delete(0, 24);
    text.insert(0, 'Taken back again here.');
    mine.transact(() => text.delete(0, 22));
    expect(removed).toEqual([]);
  });

  it('reports a removal in several updates once, with all of the text', () => {
    const { text, peer, removed } = room();
    text.insert(0, 'Call Ada on Monday.');
    for (let left = 19; left > 0; left--) peer.delete(left - 1, 1);
    expect(removed).toEqual(['Call Ada on Monday.']);
  });

  it('takes along what was written here between two removals', () => {
    const { text, peer, removed } = room();
    text.insert(0, 'Call Ada Monday.');
    peer.delete(0, 5);
    text.insert(0, 'Write to ');
    peer.delete(0, 20);
    expect(removed).toEqual(['Write to Ada Monday.']);
  });

  it('goes back to the whole text when a version could not be stored', () => {
    const { text, peer, removed, watch } = room();
    text.insert(0, 'Call Ada on Monday.');
    watch.kept();
    watch.notKept();
    peer.delete(0, 19);
    expect(removed).toEqual(['Call Ada on Monday.']);
  });
});
