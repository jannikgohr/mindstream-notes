//! Turning a source vault's links into Mindstream note links.
//!
//! Every note id exists before any body is rewritten (phase 1 mints them all),
//! so resolution is a pure lookup with no ordering constraint. Notes that
//! reference each other, three-note cycles and self-links all fall out for
//! free — there is no second fixup pass because there is nothing left to fix
//! up.
//!
//! The output is always `[text](mindstream://note/<id>)`, the format
//! `src/lib/editor/plugins/wikilink-href.ts` defines. Nothing is left as a
//! literal `[[Target]]`: the editor's title-matching fallback for those is
//! deprecated, and guessing at click time is strictly worse than resolving
//! once at import, when the whole source vault is in front of us.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use super::mime;
use super::model::{AliasTier, ItemIndex, UnresolvedLinks};

/// Note ids are `note_<uuid>` — entirely within `[A-Za-z0-9_-]`, which needs
/// no percent-encoding, so the href can be built by concatenation and
/// `parseNoteHref` round-trips it unchanged.
pub fn note_href(note_id: &str) -> String {
    format!("mindstream://note/{note_id}")
}

/// A link target the source referenced but never defined.
#[derive(Debug, Clone)]
pub struct Placeholder {
    pub note_id: String,
    pub title: String,
}

/// Alias → note id, with the tier that claimed it.
pub struct LinkIndex {
    by_alias: HashMap<String, (AliasTier, String)>,
    placeholders: Vec<Placeholder>,
    policy: UnresolvedLinks,
}

impl LinkIndex {
    pub fn new(policy: UnresolvedLinks) -> Self {
        Self {
            by_alias: HashMap::new(),
            placeholders: Vec::new(),
            policy,
        }
    }

    /// Register every alias an indexed item answers to.
    pub fn register_item(&mut self, item: &ItemIndex) {
        for (tier, key) in &item.aliases {
            self.register(*tier, key, &item.note_id);
        }
    }

    /// Claim `key` for `note_id`.
    ///
    /// A stronger tier displaces a weaker one; within a tier the first
    /// registration wins. So two notes named `Index.md` both try to claim the
    /// basename `index` and only the first gets it, but a link that spells out
    /// `Archive/Index.md` still reaches the second, because its full path was
    /// claimed at a stronger tier.
    pub fn register(&mut self, tier: AliasTier, key: &str, note_id: &str) {
        let key = normalize_key(key);
        if key.is_empty() {
            return;
        }
        match self.by_alias.get(&key) {
            Some((existing, _)) if *existing <= tier => {}
            _ => {
                self.by_alias.insert(key, (tier, note_id.to_string()));
            }
        }
    }

    /// Look `key` up, exactly first and then loosely.
    ///
    /// The loose pass is what makes [`AliasTier::NormalizedTitle`] reachable:
    /// a MediaWiki link spells its target `Foo_Bar` while the note is titled
    /// `Foo Bar`, and only the flattened form brings the two together. Trying
    /// it second means an exact match always wins.
    pub fn resolve(&self, key: &str) -> Option<&str> {
        if let Some((_, id)) = self.by_alias.get(&normalize_key(key)) {
            return Some(id.as_str());
        }
        self.by_alias
            .get(&normalize_title(key))
            .map(|(_, id)| id.as_str())
    }

    /// Resolve `key`, minting a placeholder note for it if the policy says so.
    ///
    /// Placeholders are interned on first use and registered like any other
    /// alias, so every later reference to the same missing target resolves to
    /// the same note. That is why phase 1 can stay a body-free walk: a target
    /// nobody knew about until a body was parsed still ends up with one
    /// stable id.
    pub fn resolve_or_intern(&mut self, key: &str, title: &str) -> Option<String> {
        if let Some(id) = self.resolve(key) {
            return Some(id.to_string());
        }
        if self.policy != UnresolvedLinks::CreatePlaceholder {
            return None;
        }
        let note_id = format!("note_{}", uuid::Uuid::new_v4());
        self.placeholders.push(Placeholder {
            note_id: note_id.clone(),
            title: title.trim().to_string(),
        });
        self.register(AliasTier::Title, key, &note_id);
        Some(note_id)
    }

    pub fn placeholders(&self) -> &[Placeholder] {
        &self.placeholders
    }
}

/// Case- and separator-insensitive lookup key.
///
/// Windows and macOS vaults are case-insensitive, so a link written
/// `[[readme]]` must find `README.md`. Backslashes fold to forward slashes
/// because a link authored on Windows can carry either.
fn normalize_key(raw: &str) -> String {
    raw.trim()
        .trim_start_matches("./")
        .replace('\\', "/")
        .to_lowercase()
}

/// The looser form used for [`AliasTier::NormalizedTitle`]: separators become
/// spaces and punctuation is dropped, so `Foo_Bar`, `foo-bar` and `Foo Bar!`
/// all collapse together. MediaWiki page titles are underscore-separated,
/// which is why this tier exists at all.
pub fn normalize_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_was_space = true;
    for ch in raw.chars() {
        let mapped = if ch == '_' || ch == '-' || ch.is_whitespace() {
            ' '
        } else if ch.is_alphanumeric() {
            ch
        } else {
            continue;
        };
        if mapped == ' ' {
            if last_was_space {
                continue;
            }
            last_was_space = true;
        } else {
            last_was_space = false;
        }
        out.extend(mapped.to_lowercase());
    }
    out.trim_end().to_string()
}

/// Which link syntaxes a source wants rewritten. Plain GFM has no wikilinks;
/// running the wikilink pass over it anyway would turn `[[1]]` in a citation
/// into a link.
#[derive(Debug, Clone, Copy, Default)]
pub struct RewriteOptions {
    pub wikilinks: bool,
    pub markdown_links: bool,
    /// Joplin's `[text](:/<id>)`, where the target is the note's own id.
    /// Resolves exactly, with no title guessing — which is why the RAW export
    /// is the Joplin format worth parsing.
    pub id_links: bool,
    /// Evernote's `[text](evernote:///view/<user>/<shard>/<guid>/<guid>/)`.
    pub evernote_links: bool,
    /// Leave a `[[Target]]` untouched when nothing matches, instead of
    /// reducing it to its text.
    ///
    /// Off for an import, where a target that isn't in the source will never
    /// arrive and a dead `[[…]]` is just noise. On for the legacy-link
    /// maintenance pass, which runs over the user's own notes: there, a link
    /// to a note they have not written yet is intent worth keeping.
    pub keep_unresolved_wikilinks: bool,
}

/// Everything the rewrite needs about *where* the body came from.
///
/// `base_dir` is the note's own directory relative to the import root, and it
/// is what makes `[text](../Other/note.md)` resolvable: the index is keyed on
/// root-relative paths, so a link written relative to the file has to be
/// rebased before it can be looked up.
#[derive(Debug, Clone)]
pub struct RewriteContext {
    pub options: RewriteOptions,
    pub base_dir: String,
}

/// Join a file-relative link target onto the note's directory and normalise
/// `.` / `..`, without touching the filesystem. Returns `None` if the target
/// climbs above the import root.
pub fn rebase(base_dir: &str, target: &str) -> Option<String> {
    let mut parts: Vec<String> = base_dir
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .map(str::to_string)
        .collect();
    for segment in target.replace('\\', "/").split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other.to_string()),
        }
    }
    Some(parts.join("/"))
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RewriteStats {
    pub resolved: usize,
    pub unresolved: usize,
    /// Files a wikilink or an embed names that the source does not hold.
    pub missing_files: Vec<String>,
}

/// Rewrite every link in `body` that points at another note in the source.
///
/// Attachment references are handled separately, by the source, because only
/// it knows which of its relative paths are files it can produce bytes for.
pub fn rewrite_links(
    body: &str,
    index: &mut LinkIndex,
    context: &RewriteContext,
    stats: &mut RewriteStats,
) -> String {
    let linked = if context.options.wikilinks {
        rewrite_outside_code(body, |plain| {
            rewrite_wikilinks(
                plain,
                index,
                context.options.keep_unresolved_wikilinks,
                stats,
            )
        })
    } else {
        body.to_string()
    };
    rewrite_inline_links(&linked, index, context, stats)
}

/// A fenced or indented code block, or a code span.
struct Code {
    range: Range<usize>,
    is_block: bool,
}

/// The code in `body`, in order. A link in it is a literal example.
fn code_ranges(body: &str) -> Vec<Code> {
    let bytes = body.as_bytes();
    let mut found = Vec::new();
    let mut paragraph_end = 0usize;
    // Indented code can't interrupt a paragraph, and in a list its indent
    // counts from the item's text.
    let mut after_paragraph = false;
    let mut item_indent = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if i == 0 || bytes[i - 1] == b'\n' {
            let end = line_end(body, i);
            let line = Line::parse(&body[i..end]);
            let block_end = if line.text.is_empty() {
                after_paragraph = false;
                None
            } else if !after_paragraph && line.indent >= item_indent + 4 {
                Some(end)
            } else {
                match line.item_indent {
                    Some(indent) => item_indent = indent,
                    None if line.indent == 0 && !after_paragraph => item_indent = 0,
                    None => {}
                }
                let fence_end = fenced_block_end(body, end, line.text);
                after_paragraph = fence_end.is_none() && !is_heading(line.text);
                fence_end
            };
            if let Some(end) = block_end {
                found.push(Code {
                    range: i..end,
                    is_block: true,
                });
                i = end;
                continue;
            }
        }
        match bytes[i] {
            b'\\' => i += 2,
            b'`' => {
                if paragraph_end <= i {
                    paragraph_end = blank_line_after(body, i);
                }
                let run = run_length(&bytes[i..], b'`');
                match closing_backticks(&bytes[..paragraph_end], i + run, run) {
                    Some(end) => {
                        found.push(Code {
                            range: i..end,
                            is_block: false,
                        });
                        i = end;
                    }
                    None => i += run,
                }
            }
            _ => i += 1,
        }
    }
    found
}

fn run_length(bytes: &[u8], byte: u8) -> usize {
    bytes.iter().take_while(|b| **b == byte).count()
}

/// The end of the next run of exactly `run` backticks from `from` on.
fn closing_backticks(bytes: &[u8], from: usize, run: usize) -> Option<usize> {
    let mut i = from;
    while i < bytes.len() {
        let found = run_length(&bytes[i..], b'`');
        if found == run {
            return Some(i + run);
        }
        i += found.max(1);
    }
    None
}

/// Where the paragraph around `from` ends: the start of the next blank line.
fn blank_line_after(body: &str, from: usize) -> usize {
    let mut line_start = line_end(body, from);
    while line_start < body.len() {
        let end = line_end(body, line_start);
        if body[line_start..end].trim().is_empty() {
            return line_start;
        }
        line_start = end;
    }
    body.len()
}

/// The start of the line after the one `at` is on.
fn line_end(body: &str, at: usize) -> usize {
    body.as_bytes()[at..]
        .iter()
        .position(|b| *b == b'\n')
        .map_or(body.len(), |offset| at + offset + 1)
}

/// A line without its blockquote and list markers.
struct Line<'a> {
    /// The columns before the text, or before the list marker.
    indent: usize,
    /// The column a list item's text starts at, on the line that opens it.
    item_indent: Option<usize>,
    text: &'a str,
}

impl<'a> Line<'a> {
    fn parse(line: &'a str) -> Self {
        let (mut indent, mut text) = split_indent(line);
        while let Some(quoted) = text.strip_prefix('>').filter(|_| indent <= 3) {
            (indent, text) = split_indent(quoted.strip_prefix(' ').unwrap_or(quoted));
        }
        let marker = list_marker_length(text);
        let (gap, after) = split_indent(&text[marker..]);
        if marker == 0 || gap == 0 {
            return Self {
                indent,
                item_indent: None,
                text: text.trim_end(),
            };
        }
        Self {
            indent,
            item_indent: Some(indent + marker + gap),
            text: after.trim_end(),
        }
    }
}

/// The columns of the whitespace `line` starts with, and what follows it.
fn split_indent(line: &str) -> (usize, &str) {
    let text = line.trim_start_matches([' ', '\t']);
    let columns = line[..line.len() - text.len()].bytes().fold(0, |at, byte| {
        if byte == b'\t' {
            at / 4 * 4 + 4
        } else {
            at + 1
        }
    });
    (columns, text)
}

/// The length of the `-`, `+`, `*`, `1.` or `1)` that `text` starts with.
fn list_marker_length(text: &str) -> usize {
    if text.starts_with(['-', '+', '*']) {
        return 1;
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let is_marker = (1..=9).contains(&digits) && text[digits..].starts_with(['.', ')']);
    if is_marker {
        digits + 1
    } else {
        0
    }
}

fn is_heading(text: &str) -> bool {
    text.starts_with('#') && text.trim_start_matches('#').starts_with(' ')
}

/// The end of the fenced code block that `opening` opens, if it is a fence.
/// The block's next line starts at `from`.
fn fenced_block_end(body: &str, from: usize, opening: &str) -> Option<usize> {
    let marker = opening
        .bytes()
        .next()
        .filter(|b| matches!(b, b'`' | b'~'))?;
    let run = run_length(opening.as_bytes(), marker);
    if run < 3 || (marker == b'`' && opening[run..].contains('`')) {
        return None;
    }
    let mut line_start = from;
    while line_start < body.len() {
        let end = line_end(body, line_start);
        let text = Line::parse(&body[line_start..end]).text.as_bytes();
        if text.len() >= run && run_length(text, marker) == text.len() {
            return Some(end);
        }
        line_start = end;
    }
    Some(body.len())
}

/// Apply a rewrite only to Markdown prose. Code carries literal examples, and
/// a backslash makes the character after it literal, or the whole wikilink.
/// Import must preserve both byte for byte.
pub(crate) fn rewrite_outside_code(body: &str, mut rewrite: impl FnMut(&str) -> String) -> String {
    let mut out = String::with_capacity(body.len());
    let mut done = 0usize;
    for code in code_ranges(body) {
        if code.range.start < done {
            continue;
        }
        rewrite_unescaped(&body[done..code.range.start], &mut rewrite, &mut out);
        out.push_str(&body[code.range.clone()]);
        done = code.range.end;
    }
    rewrite_unescaped(&body[done..], &mut rewrite, &mut out);
    out
}

fn rewrite_unescaped(prose: &str, rewrite: &mut impl FnMut(&str) -> String, out: &mut String) {
    let mut plain_start = 0usize;
    let mut i = 0usize;
    while let Some(offset) = prose[i..].find(['\\', '[']) {
        i += offset;
        let rest = &prose[i..];
        if rest.starts_with('[') {
            // A table escapes the pipe of a wikilink: `[[Note\|alias]]`.
            i += wikilink_length(rest).unwrap_or(1);
            continue;
        }
        let escaped = &rest[1..];
        let bang = usize::from(escaped.starts_with('!'));
        let length = 1 + match wikilink_length(&escaped[bang..]) {
            Some(length) => bang + length,
            None => escaped.chars().next().map_or(0, char::len_utf8),
        };
        out.push_str(&rewrite(&prose[plain_start..i]));
        out.push_str(&rest[..length]);
        i += length;
        plain_start = i;
    }
    out.push_str(&rewrite(&prose[plain_start..]));
}

/// The length of the `[[…]]` that `text` starts with, if it does.
pub(crate) fn wikilink_length(text: &str) -> Option<usize> {
    let line = text.lines().next()?;
    Some(line.strip_prefix("[[")?.find("]]")? + 4)
}

/// One `[text](target "title")` in a body's prose.
pub(crate) struct InlineLink<'a> {
    /// Written as `![text](target)`.
    pub is_image: bool,
    pub text: &'a str,
    /// The target as the body writes it, without the `<…>` that may enclose
    /// it. [`target_spellings`] has the paths it can mean.
    pub target: &'a str,
    /// Where the text starts in the body.
    text_start: usize,
    /// From the `(` to the end of the target, neither the `(` nor a title
    /// included.
    target_range: Range<usize>,
    /// The end of the link, after its `)`.
    end: usize,
}

/// Every inline link in `body`, by where they end, so a picture comes before
/// the link it is the text of.
///
/// Links in code and escaped links are left out. Targets follow CommonMark
/// and also hold what vaults write although CommonMark forbids it: spaces, as
/// in `![](Pasted image 1.png)`.
pub(crate) fn inline_links(body: &str) -> Vec<InlineLink<'_>> {
    struct Opener {
        text_start: usize,
        is_image: bool,
        escaped: bool,
    }

    let mut links = Vec::new();
    if !body.contains("](") {
        return links;
    }
    let bytes = body.as_bytes();
    let mut code = code_ranges(body).into_iter().peekable();
    let mut openers: Vec<Opener> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(code) = code.next_if(|code| code.range.start <= i) {
            if code.is_block {
                openers.clear();
            }
            // One that starts inside the last link's target is no code.
            if code.range.start == i {
                i = code.range.end;
            }
            continue;
        }
        match bytes[i] {
            b'\\' if body[i + 1..].starts_with("![") => {
                openers.push(Opener {
                    text_start: i + 3,
                    is_image: true,
                    escaped: true,
                });
                i += 3;
                continue;
            }
            b'\\' => i += 1,
            b'[' => openers.push(Opener {
                text_start: i + 1,
                is_image: i > 0 && bytes[i - 1] == b'!',
                escaped: false,
            }),
            b']' => {
                let opener = openers.pop();
                if let (Some(opener), Some(b'(')) = (opener, bytes.get(i + 1)) {
                    if let Some((target, end)) = parse_target(body, i + 2) {
                        if !opener.escaped && !target.is_empty() {
                            links.push(InlineLink {
                                is_image: opener.is_image,
                                text: &body[opener.text_start..i],
                                target: strip_angle_brackets(&body[target.clone()]),
                                text_start: opener.text_start,
                                target_range: i + 2..target.end,
                                end,
                            });
                        }
                        i = end;
                        continue;
                    }
                }
            }
            b'\n' if body[i + 1..line_end(body, i + 1)].trim().is_empty() => openers.clear(),
            _ => {}
        }
        i += 1;
    }
    links
}

/// Point each inline link at what `replacement` returns for it, and leave the
/// links alone for which it returns nothing. Text and title stay.
pub(crate) fn replace_targets(
    body: &str,
    mut replacement: impl FnMut(&InlineLink<'_>) -> Option<String>,
) -> String {
    let edits = inline_links(body)
        .iter()
        .filter_map(|link| Some((link.target_range.clone(), replacement(link)?)))
        .collect();
    apply_edits(body, edits)
}

/// Replace each range of `body` with its text. No two ranges may overlap.
fn apply_edits(body: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(body.len());
    let mut done = 0usize;
    for (range, text) in edits {
        out.push_str(&body[done..range.start]);
        out.push_str(&text);
        done = range.end;
    }
    out.push_str(&body[done..]);
    out
}

/// Parse a link from after its `](`. Returns the target's range, `<…>`
/// included, and the end of the link.
fn parse_target(body: &str, from: usize) -> Option<(Range<usize>, usize)> {
    let start = skip_whitespace(body, from)?;
    enclosed_target(body, start)
        .or_else(|| bare_target(body, start, true))
        // No `)` closes a `(` in the target, as in `[x](a (b.png)`.
        .or_else(|| bare_target(body, start, false))
}

fn enclosed_target(body: &str, start: usize) -> Option<(Range<usize>, usize)> {
    let bytes = body.as_bytes();
    if bytes.get(start) != Some(&b'<') {
        return None;
    }
    let mut i = start + 1;
    loop {
        match bytes.get(i)? {
            b'\\' => i += 1,
            b'\n' | b'<' => return None,
            b'>' => return Some((start..i + 1, link_end(body, i + 1, true)?)),
            _ => {}
        }
        i += 1;
    }
}

fn bare_target(body: &str, start: usize, balanced: bool) -> Option<(Range<usize>, usize)> {
    let bytes = body.as_bytes();
    let mut depth = 0usize;
    let mut has_space = false;
    let mut i = start;
    loop {
        match bytes.get(i)? {
            b'\\' if bytes.get(i + 1).is_some_and(u8::is_ascii_punctuation) => i += 1,
            b'(' if balanced => depth += 1,
            b')' if depth > 0 => depth -= 1,
            b')' => return Some((start..i, i + 1)),
            // Code binds more tightly than a target that breaks CommonMark.
            b'`' if has_space => return None,
            byte if byte.is_ascii_whitespace() => {
                // After a space, `(2)` is part of a name: `Plan v1 (2)`.
                if let Some(end) = link_end(body, i, !has_space) {
                    return Some((start..i, end));
                }
                if *byte == b'\n' {
                    return None;
                }
                has_space = true;
            }
            _ => {}
        }
        i += 1;
    }
}

/// The end of the link whose target ends at `at`: past an optional title and
/// the `)`.
fn link_end(body: &str, at: usize, parenthesised_title: bool) -> Option<usize> {
    let bytes = body.as_bytes();
    let title = skip_whitespace(body, at)?;
    let close = match bytes.get(title)? {
        b')' => title,
        _ if title == at => return None,
        b'(' if !parenthesised_title => return None,
        quote @ (b'"' | b'\'' | b'(') => {
            let quote = if *quote == b'(' { b')' } else { *quote };
            let mut i = title + 1;
            while *bytes.get(i)? != quote {
                if bytes[i] == b'\n' && skip_whitespace(body, i).is_none() {
                    return None;
                }
                i += if bytes[i] == b'\\' { 2 } else { 1 };
            }
            skip_whitespace(body, i + 1)?
        }
        _ => return None,
    };
    (bytes.get(close) == Some(&b')')).then_some(close + 1)
}

/// The next byte that is not whitespace, or `None` past a blank line, which
/// ends the paragraph.
fn skip_whitespace(body: &str, from: usize) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut line_breaks = 0;
    let mut i = from;
    while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
        line_breaks += usize::from(bytes[i] == b'\n');
        i += 1;
    }
    (line_breaks < 2).then_some(i)
}

fn strip_angle_brackets(target: &str) -> &str {
    target
        .strip_prefix('<')
        .and_then(|inner| inner.strip_suffix('>'))
        .unwrap_or(target)
}

/// The paths a Markdown link's target can mean, likeliest first.
///
/// A target is percent-encoded and can end in `#heading`, but vaults also
/// hold names written as they are, such as `100%.png`, `a%20b.png` and
/// `C#.md`.
pub(crate) fn target_spellings(target: &str) -> Vec<String> {
    let literal = unescape(target);
    let path = literal.split('#').next().unwrap_or_default();
    let mut spellings: Vec<String> = Vec::new();
    for spelling in [
        percent_decode(&literal),
        literal.clone(),
        percent_decode(path),
        path.to_string(),
    ] {
        if !spelling.is_empty() && !spellings.contains(&spelling) {
            spellings.push(spelling);
        }
    }
    spellings
}

/// Drop the backslashes that make punctuation literal.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match chars.peek() {
            Some(next) if ch == '\\' && next.is_ascii_punctuation() => {}
            _ => {
                out.push(ch);
                continue;
            }
        }
        out.extend(chars.next());
    }
    out
}

/// A file's path as a link target that every Markdown parser reads back.
pub(crate) fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for ch in path.chars() {
        if ch.is_ascii() && !ch.is_ascii_alphanumeric() && !matches!(ch, '/' | '-' | '_' | '.') {
            out.push_str(&format!("%{:02X}", ch as u32));
        } else {
            out.push(ch);
        }
    }
    out
}

/// `[[Target]]`, `[[Target|Alias]]`, `[[Target#heading]]`, `[[Target^block]]`.
///
/// Embeds (`![[…]]`) that survive to this point are note transclusions — the
/// source has already swapped out the ones that pointed at files. Mindstream
/// has no transclusion, so they degrade to a plain link to the same note,
/// which is the closest thing that still works.
fn rewrite_wikilinks(
    body: &str,
    index: &mut LinkIndex,
    keep_unresolved: bool,
    stats: &mut RewriteStats,
) -> String {
    let mut out = String::with_capacity(body.len());
    let bytes = body.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let is_embed = bytes[i] == b'!' && body[i + 1..].starts_with("[[");
        let starts_link = body[i..].starts_with("[[");
        if !starts_link && !is_embed {
            // Push one whole char so multi-byte scalars are never split.
            let ch = body[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let open = if is_embed { i + 1 } else { i };
        let Some(close_rel) = body[open + 2..].find("]]") else {
            let ch = body[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        };
        let inner = &body[open + 2..open + 2 + close_rel];
        // A newline inside means this was never a wikilink — most likely two
        // unrelated bracket pairs. Leave the text alone.
        if inner.contains('\n') {
            let ch = body[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }

        let (target, alias) = split_wikilink(inner);
        if target.is_empty() {
            out.push_str(&body[i..open + 2 + close_rel + 2]);
            i = open + 2 + close_rel + 2;
            continue;
        }
        let display = alias.unwrap_or(target);
        // A file is not a note to create, and an embed's alias is its width.
        if !keep_unresolved && mime::is_attachment(target) && index.resolve(target).is_none() {
            stats.missing_files.push(target.to_string());
            out.push_str(if is_embed { target } else { display });
            i = open + 2 + close_rel + 2;
            continue;
        }
        match index.resolve_or_intern(target, target) {
            Some(note_id) => {
                stats.resolved += 1;
                out.push_str(&format!(
                    "[{}]({})",
                    escape_link_text(display),
                    note_href(&note_id)
                ));
            }
            None => {
                stats.unresolved += 1;
                if keep_unresolved {
                    out.push_str(&body[i..open + 2 + close_rel + 2]);
                } else {
                    out.push_str(display);
                }
            }
        }
        i = open + 2 + close_rel + 2;
    }
    out
}

/// Split `Target#heading|Alias` into its target and display text. The anchor
/// is dropped: Mindstream links address a note, not a position inside it.
fn split_wikilink(inner: &str) -> (&str, Option<&str>) {
    let (target_part, alias) = split_wikilink_alias(inner);
    let target = target_part
        .split(['#', '^'])
        .next()
        .unwrap_or(target_part)
        .trim();
    // `[[Note#Section]]` with no alias reads better as "Note#Section" than as
    // a bare "Note", so keep the original text when we dropped an anchor.
    let display = alias.or({
        if target_part == target {
            None
        } else {
            Some(target_part)
        }
    });
    (target, display)
}

/// Split what a wikilink holds at its pipe, which a table writes as `\|`.
pub(crate) fn split_wikilink_alias(inner: &str) -> (&str, Option<&str>) {
    match inner.split_once('|') {
        Some((target, alias)) => (
            target.strip_suffix('\\').unwrap_or(target).trim(),
            Some(alias.trim()),
        ),
        None => (inner.trim(), None),
    }
}

/// Pull the note guid out of an `evernote:///view/<user>/<shard>/<guid>/...`
/// URL. Anything shorter than that shape has no guid to give.
fn evernote_guid(url: &str) -> Option<String> {
    let rest = url.strip_prefix("evernote:///view/")?;
    let segments: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    segments.get(2).map(|guid| guid.to_string())
}

/// Rewrite the `[text](target)` links that reach a note, in whichever of the
/// source's forms:
///
/// - `[text](relative/path.md)`, the GFM way of linking between files.
/// - `[text](:/<32-hex-id>)`, Joplin's internal form. An id that names a
///   *resource* rather than a note stays: the source reports it as an
///   attachment, and the writer swaps it for an asset URL once the bytes are
///   stored.
/// - `[text](evernote:///view/<user>/<shard>/<guid>/<guid>/)`. The guid is
///   tried first, but most exports omit the `<guid>` element on the notes
///   themselves, so there is usually nothing for it to match. The fallback is
///   the anchor text, which Evernote fills in with the target note's title —
///   imprecise where two notes share a title, and still far better than
///   dropping the link.
///
/// Absolute URLs, anchors and anything that doesn't resolve to a known note
/// are left exactly as they were: a link to `https://example.com` is not ours
/// to rewrite, and neither is a relative link to a file we didn't import.
fn rewrite_inline_links(
    body: &str,
    index: &LinkIndex,
    context: &RewriteContext,
    stats: &mut RewriteStats,
) -> String {
    let options = context.options;
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for link in inline_links(body) {
        let resolved = if options.evernote_links && link.target.starts_with("evernote:") {
            let note_id = evernote_guid(link.target)
                .and_then(|guid| index.resolve(&guid))
                .or_else(|| index.resolve(link.text));
            if note_id.is_none() {
                stats.unresolved += 1;
                // Drop the dead scheme but keep the words: an
                // `evernote:///view/...` href is useless outside Evernote.
                let text_end = link.text_start + link.text.len();
                edits.push((link.text_start - 1..link.text_start, String::new()));
                edits.push((text_end..link.end, String::new()));
            }
            note_id
        } else if let Some(id) = link.target.strip_prefix(":/") {
            let id = id.split('#').next().unwrap_or_default();
            options.id_links.then(|| index.resolve(id)).flatten()
        } else if options.markdown_links && !link.is_image && is_relative_target(link.target) {
            // Try the link as written and as rebased onto the note's own
            // directory. Vaults mix both: an exporter may write root-relative
            // paths while a human writes `../Sibling/note.md`.
            target_spellings(link.target).iter().find_map(|key| {
                rebase(&context.base_dir, key)
                    .and_then(|rebased| index.resolve(&rebased))
                    .or_else(|| index.resolve(key))
            })
        } else {
            None
        };
        if let Some(note_id) = resolved {
            stats.resolved += 1;
            // A note link has no title, so one after the target goes.
            edits.push((
                link.target_range.start..link.end,
                format!("{})", note_href(note_id)),
            ));
        }
    }
    apply_edits(body, edits)
}

/// The files `body` names and that are not in the source: the targets of its
/// inline links outside `found`, each once.
pub(crate) fn missing_files(body: &str, found: &HashSet<&str>) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    for link in inline_links(body) {
        if found.contains(link.target) {
            continue;
        }
        let names_a_file = if link.target.starts_with(":/") {
            // A Joplin id does not say what it names. A link to a file has
            // the file's name as its text.
            link.is_image || mime::is_attachment(link.text)
        } else {
            let path = percent_decode(link.target.split('#').next().unwrap_or_default());
            !has_scheme(link.target)
                && !link.target.starts_with("//")
                && !path.is_empty()
                && !mime::is_markdown(&path)
                && (link.is_image || mime::is_attachment(&path))
        };
        let name = percent_decode(link.target);
        if names_a_file && !missing.contains(&name) {
            missing.push(name);
        }
    }
    missing
}

/// Is this a path inside the vault, rather than a URL or a bare anchor?
fn is_relative_target(target: &str) -> bool {
    !target.starts_with(['#', '/']) && !has_scheme(target)
}

/// Does the target open with a scheme, as `https:`, `mailto:` and
/// `mindstream:` do? `C:/…` is a Windows path, and in `Shot 12:30.png` the
/// colon is part of the name.
pub(crate) fn has_scheme(target: &str) -> bool {
    target.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.starts_with(|ch: char| ch.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    })
}

/// Minimal percent-decoding for link targets. Vault links commonly encode
/// spaces as `%20`, and the index is keyed on the decoded name.
pub use crate::note_links::percent_decode;

/// Keep display text from breaking out of the `[…]` it now lives in.
pub(crate) fn escape_link_text(text: &str) -> String {
    text.replace('[', "\\[").replace(']', "\\]")
}
