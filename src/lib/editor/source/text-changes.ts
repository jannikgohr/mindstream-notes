import { hunks } from '$lib/notes/remote-change';
import { unitChanges } from '../undo-overlap';

/** A replacement, by positions in the text before it. */
export interface TextChange {
  from: number;
  to: number;
  insert: string;
}

/** `text` with the line breaks an editor over it has. */
export const editorText = (text: string) => text.replace(/\r\n?/g, '\n');

/** What turns `before` into `after`, as the runs of lines that differ. */
export function lineChanges(before: string, after: string) {
  const base = before.split('\n');
  const starts = [0];
  for (const line of base) starts.push(starts.at(-1)! + line.length + 1);
  const found = hunks(base, after.split('\n'));
  const changes = found.map(({ start, end, lines }): TextChange => {
    const insert = lines.join('\n');
    const from = starts[start];
    if (lines.length > 0 && end > start)
      return { from, to: starts[end] - 1, insert };
    // Whole lines take the break after them along, the last ones the one
    // before them.
    if (end < base.length)
      return {
        from,
        to: starts[end],
        insert: lines.length ? `${insert}\n` : ''
      };
    return {
      from: from - 1,
      to: before.length,
      insert: lines.length ? `\n${insert}` : ''
    };
  });
  const units = unitChanges(
    base.map(unit),
    found.map((hunk) => ({ ...hunk, lines: hunk.lines.map(unit) }))
  );
  return { changes, units };
}

/** A line as a string, empty when it is blank. */
export const unit = (line: string) => (line.trim() ? line : '');

/** The change without the text it leaves alone at either end. */
export function trimmed(before: string, change: TextChange): TextChange {
  const { to } = change;
  let { from, insert } = change;
  let head = 0;
  while (
    from + head < to &&
    head < insert.length &&
    before.charCodeAt(from + head) === insert.charCodeAt(head)
  ) {
    head++;
  }
  from += head;
  insert = insert.slice(head);
  let tail = 0;
  while (
    to - tail > from &&
    tail < insert.length &&
    before.charCodeAt(to - 1 - tail) ===
      insert.charCodeAt(insert.length - 1 - tail)
  ) {
    tail++;
  }
  return {
    from,
    to: to - tail,
    insert: insert.slice(0, insert.length - tail)
  };
}
