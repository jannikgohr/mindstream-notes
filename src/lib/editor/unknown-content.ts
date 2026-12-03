import type { Schema } from '@milkdown/kit/prose/model';
import * as Y from 'yjs';

/**
 * What a note's `prosemirror` fragment holds that the editor's schema does not
 * know: node names, mark names, and attributes as `owner.attribute`.
 *
 * y-prosemirror deletes an element or a text run it cannot build a node for,
 * and drops attributes the schema lacks on the next edit of their node. Both
 * sync. So a note that holds any of these is never bound to the editor.
 */
export interface UnknownContent {
  nodes: string[];
  marks: string[];
  attributes: string[];
}

/** The fragment y-prosemirror and Crepe bind to. */
export const EDITOR_FRAGMENT = 'prosemirror';

/** y-prosemirror's own attribute on snapshot renders, never in the schema. */
const YCHANGE = 'ychange';
/** How y-prosemirror stores an overlapping mark: its name and a hash. */
const HASHED_MARK = /(.*)(--[a-zA-Z0-9+/=]{8})$/;

class Collector {
  nodes = new Set<string>();
  marks = new Set<string>();
  attributes = new Set<string>();
  constructor(private schema: Schema) {}

  result(): UnknownContent | null {
    if (!this.nodes.size && !this.marks.size && !this.attributes.size)
      return null;
    return {
      nodes: [...this.nodes].sort(),
      marks: [...this.marks].sort(),
      attributes: [...this.attributes].sort()
    };
  }

  type(type: unknown) {
    if (type instanceof Y.XmlElement) this.element(type);
    else if (type instanceof Y.XmlText) this.text(type);
    else if (type instanceof Y.XmlFragment) this.children(type);
  }

  private children(parent: Y.XmlFragment | Y.XmlElement) {
    for (const child of parent.toArray()) this.type(child);
  }

  private element(element: Y.XmlElement) {
    const node = this.schema.nodes[element.nodeName];
    if (!node) this.nodes.add(element.nodeName);
    const known = node?.spec.attrs ?? {};
    for (const key of Object.keys(element.getAttributes())) {
      if (node && key !== YCHANGE && !(key in known))
        this.attributes.add(`${element.nodeName}.${key}`);
    }
    this.children(element);
  }

  private text(text: Y.XmlText) {
    for (const op of text.toDelta() as {
      insert: unknown;
      attributes?: Record<string, unknown>;
    }[]) {
      // y-prosemirror only builds text nodes from strings.
      if (typeof op.insert !== 'string') this.nodes.add('(embed)');
      for (const [key, value] of Object.entries(op.attributes ?? {})) {
        const name = HASHED_MARK.exec(key)?.[1] ?? key;
        const mark = this.schema.marks[name];
        if (!mark) {
          if (name !== YCHANGE) this.marks.add(name);
          continue;
        }
        const known = mark.spec.attrs ?? {};
        if (value && typeof value === 'object') {
          for (const attr of Object.keys(value)) {
            if (!(attr in known)) this.attributes.add(`${name}.${attr}`);
          }
        }
      }
    }
  }
}

/** Everything under `type` the schema does not know, or null. */
export function findUnknownContent(
  type: Y.XmlFragment,
  schema: Schema
): UnknownContent | null {
  const collector = new Collector(schema);
  collector.type(type);
  return collector.result();
}

function inFragment(type: unknown, fragment: Y.XmlFragment) {
  for (let t = type; t instanceof Y.AbstractType; t = t._item?.parent) {
    if (t === fragment) return true;
  }
  return false;
}

/**
 * Calls `onFound` from inside the transaction that brings unknown content
 * into `doc`'s editor fragment, before any observer of that transaction runs.
 * The binding's observer is what deletes, so `onFound` has to unbind the
 * editor synchronously. Only the types the transaction changed are walked.
 */
export function watchUnknownContent(
  doc: Y.Doc,
  schema: Schema,
  onFound: (found: UnknownContent, origin: unknown) => void
): () => void {
  const fragment = doc.getXmlFragment(EDITOR_FRAGMENT);
  const check = (transaction: Y.Transaction) => {
    const collector = new Collector(schema);
    for (const type of transaction.changed.keys()) {
      if (type._item?.deleted) continue;
      if (inFragment(type, fragment)) collector.type(type);
    }
    const found = collector.result();
    if (found) onFound(found, transaction.origin);
  };
  doc.on('beforeObserverCalls', check);
  return () => doc.off('beforeObserverCalls', check);
}
