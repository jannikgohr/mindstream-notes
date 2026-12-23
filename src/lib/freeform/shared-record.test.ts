import { expect, it } from 'vitest';
import * as Y from 'yjs';
import { wasInSharedFolder } from './shared-record';

it('reads the record the storage wrote when the drawing moved', () => {
  // What `yrs_doc::mark_drawing_shared` gives for an empty drawing.
  const written =
    '01019d8ba2e5acfc880f00080111657863616c69647261773a736861726564017800';
  const doc = new Y.Doc();
  expect(wasInSharedFolder(doc)).toBe(false);
  Y.applyUpdate(
    doc,
    Uint8Array.from(written.match(/../g)!, (h) => +`0x${h}`)
  );
  expect(wasInSharedFolder(doc)).toBe(true);
});
