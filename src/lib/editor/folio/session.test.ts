import { readFileSync } from 'node:fs';
import { EditorView } from '@codemirror/view';
import initFolio from 'folio-codemirror/wasm';
import { afterEach, beforeAll, describe, expect, it } from 'vitest';
import { setMobileToolbarRoom } from '../mobile-toolbar-room';
import { dropParked, parkCore, takeParkedCore } from './parked-cores';
import {
  attachFolioSession,
  createFolioSession,
  type FolioCore,
  type FolioSession
} from './session';

const open: FolioSession[] = [];

async function device(state: Uint8Array) {
  const parent = document.createElement('div');
  document.body.append(parent);
  const session = await createFolioSession({
    parent,
    state,
    markdown: 'Hello there.\n'
  });
  open.push(session);
  return session;
}

/** A local edit, as typing it would make, in a group of its own. */
function edit(session: FolioSession, from: number, to: number, insert = '') {
  const { view } = session;
  view.dispatch({ selection: { anchor: from } });
  view.dispatch({ changes: { from, to, insert }, userEvent: 'input' });
  view.dispatch({ selection: { anchor: 0 } });
}

function hibernate(noteId: string, session: FolioSession) {
  const core = session.detach();
  if (!core) throw new Error('nothing to park');
  parkCore(noteId, core);
}

function wake(noteId: string, stored: Uint8Array) {
  const core = takeParkedCore<FolioCore>(noteId, stored);
  if (!core) return null;
  const parent = document.createElement('div');
  document.body.append(parent);
  const session = attachFolioSession(core, stored, { parent });
  open.push(session);
  return session;
}

beforeAll(async () => {
  await initFolio({
    module_or_path: readFileSync(
      'node_modules/folio-codemirror/wasm/folio_web_bg.wasm'
    )
  });
});

afterEach(() => {
  for (const session of open.splice(0)) session.destroy();
  dropParked('note');
});

it('scrolls the caret clear of the floating toolbar while there is one', async () => {
  const { view } = await device(new Uint8Array());
  const below = () =>
    view.state
      .facet(EditorView.scrollMargins)
      .map((margins) => margins(view)?.bottom ?? 0)
      .reduce((a, b) => Math.max(a, b), 0);
  setMobileToolbarRoom(66);
  expect(below()).toBe(66);
  setMobileToolbarRoom(0);
  expect(below()).toBe(0);
});

describe('a Folio note whose tab hibernates', () => {
  it('keeps undo and redo, including text an undo brought back', async () => {
    const session = await device(new Uint8Array());
    const end = 'Hello there.'.length;
    edit(session, end, end, ' abc');
    edit(session, end + 2, end + 3);
    expect(session.markdown()).toBe('Hello there. ac\n');
    session.run('undo');
    expect(session.markdown()).toBe('Hello there. abc\n');
    const saved = session.encodeUpdate();

    hibernate('note', session);
    const woken = wake('note', saved);
    expect(woken).not.toBeNull();
    expect(woken!.markdown()).toBe('Hello there. abc\n');
    expect(woken!.canUndo() && woken!.canRedo()).toBe(true);

    woken!.run('undo');
    expect(woken!.markdown()).toBe('Hello there.\n');
    woken!.run('redo');
    woken!.run('redo');
    expect(woken!.markdown()).toBe('Hello there. ac\n');
  });

  it('takes in what sync brought meanwhile, and undo leaves it alone', async () => {
    const session = await device(new Uint8Array());
    const end = 'Hello there.'.length;
    edit(session, end, end, ' mine');
    const saved = session.encodeUpdate();
    hibernate('note', session);

    const other = await device(saved);
    edit(other, 0, 0, 'Theirs. ');
    const pulled = other.encodeUpdate();

    const woken = wake('note', pulled);
    expect(woken!.markdown()).toBe('Theirs. Hello there. mine\n');
    woken!.run('undo');
    expect(woken!.markdown()).toBe('Theirs. Hello there.\n');
  });

  it('opens fresh when the note was replaced while hidden', async () => {
    const session = await device(new Uint8Array());
    edit(session, 0, 0, 'Discarded. ');
    hibernate('note', session);

    const server = await device(new Uint8Array());
    const replaced = server.encodeUpdate();

    expect(wake('note', replaced)).toBeNull();
  });
});
