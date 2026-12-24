/** The line a fenced code block starts on, behind the markers of the quotes,
 *  list items and footnotes it is in. */
const FENCE_OPEN =
  /^(?:[ \t>]|[*+-] |[0-9]+[.)] |\[[ xX]\] |\[\^(?:\\\]|[^\]])+\]: )*(`{3,})[^`]*$/;

/**
 * What a save does to the serializer's Markdown with `editor.trimTrailing` on:
 * spaces and tabs at the end of a line go, except inside a code block, where
 * they are part of the text. `trim_trailing` in storage-core's
 * `yrs_doc/markdown.rs` has to give the same bytes.
 */
export function trimTrailing(markdown: string): string {
  let fence = '';
  return markdown
    .split('\n')
    .map((line) => {
      if (fence) {
        // The fence is longer than any run of backticks in the code.
        if (line.replace(/^[ \t>]+/, '') !== fence) return line;
        fence = '';
      } else {
        fence = FENCE_OPEN.exec(line)?.[1] ?? '';
      }
      return line.replace(/[ \t]+$/gm, '');
    })
    .join('\n');
}
