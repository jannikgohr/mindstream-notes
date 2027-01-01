//! Free-text search across notes (title, body, tags).
//!
//! The query is space-tokenised; every token must appear (case-insensitively)
//! somewhere in title + body + tags for a note to be a hit (AND semantics —
//! matches Joplin's basic search).
//!
//! The same accented letter can be one character or a letter and a combining
//! mark: macOS file names use the second form, most keyboards the first. The
//! index holds its text in the first form (NFC), put there by [`install`]'s
//! SQL function in the view it is filled from, and terms are brought to it.
//!
//! The last note changed waits in `note_search_stale` until the vault is quiet
//! ([`settle_when_quiet`]), a search needs it or another note changes.
//! Whatever reads `note_search` settles first, or adds the notes marked there
//! to what it finds.
//!
//! FTS5 ranks the hits from its trigram index with bm25, title weighted ten
//! times the body, so no note body is read to rank them. Before that order
//! come the note with the query as its title and the titles that start with
//! it: bm25 marks a long note down, and the index leaves short terms out.
//! Bodies are read one hit at a time, in rank order, to check the terms and
//! cut the snippet, and hits go to the caller in batches as they are built.
//! A trigram index can't look up a term shorter than three characters, so a
//! query made only of those reads the notes' titles instead: those with the
//! most terms in the title first, then the most recently modified.
//!
//! The hit returned to the frontend carries a short body snippet around the
//! first body match (or the leading body chars for title-only hits), cut
//! from the body's reading text rather than its Markdown source, plus
//! ranges for the title + snippet matches so the UI can highlight them
//! without reimplementing the matcher in JS. The ranges count UTF-16 code
//! units, as JavaScript `String#slice` does, so the UI can slice directly
//! even past an emoji.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::sync::OnceLock;

use regex::{Captures, Regex};
use rusqlite::functions::FunctionFlags;
use rusqlite::types::ToSqlOutput;
use rusqlite::{named_params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use unicode_normalization::char::canonical_combining_class;
use unicode_normalization::{is_nfc, is_nfc_quick, IsNormalized, UnicodeNormalization};

use crate::content_stats::{cached_regex, replace_all_owned};
use crate::error::AppResult;
use crate::notes::{row_to_summary, NoteSummary};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchRange {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub note: NoteSummary,
    /// Short body excerpt around the first match (or the leading body
    /// chars for title-only hits). Empty for body-less notes.
    pub snippet: String,
    /// Ranges within `note.title` that matched any query term.
    pub title_matches: Vec<MatchRange>,
    /// Ranges within `snippet` that matched any query term.
    pub snippet_matches: Vec<MatchRange>,
}

/// Which notes to look at. They apply before [`MAX_HITS`], so a filter also
/// finds notes that rank below the best 200 without it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SearchFilters {
    /// Any of these kinds.
    pub kinds: Vec<String>,
    /// All of these tags, `work` covering `work/urgent`.
    pub tags: Vec<String>,
    /// Milliseconds since the Unix epoch.
    pub edited_after: Option<i64>,
    pub favourites_only: bool,
    /// Directly in one of these folders. Everywhere without them.
    pub folders: Option<Vec<String>>,
}

const SNIPPET_PRE_CHARS: usize = 40;
const SNIPPET_LEN_CHARS: usize = 200;
pub const MAX_HITS: usize = 200;
/// Enough hits to fill the search dialog, so its first batch paints at once.
const FIRST_BATCH: usize = 20;
const BATCH: usize = 60;

/// Give `conn` the function `nfc`, which `note_search_text` calls: a
/// connection without it can't write a note's text or tags, or search them.
/// `migrations::run` installs it.
pub fn install(conn: &Connection) -> AppResult<()> {
    conn.create_scalar_function(
        c"nfc",
        1,
        FunctionFlags::SQLITE_UTF8
            | FunctionFlags::SQLITE_DETERMINISTIC
            | FunctionFlags::SQLITE_INNOCUOUS,
        |ctx| {
            Ok(match ctx.get_raw(0).as_str().map(nfc) {
                Ok(Cow::Owned(composed)) => ToSqlOutput::from(composed),
                _ => ToSqlOutput::Arg(0),
            })
        },
    )?;
    Ok(())
}

/// Whether a note is marked stale.
fn stale(conn: &Connection) -> AppResult<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM note_search_stale")?
        .exists([])?)
}

/// Index the notes marked stale. Cheap when none is.
pub fn settle(conn: &Connection) -> AppResult<()> {
    if !stale(conn)? {
        return Ok(());
    }
    let tx = conn
        .is_autocommit()
        .then(|| Transaction::new_unchecked(conn, TransactionBehavior::Immediate))
        .transpose()?;
    // One statement for all of them: FTS5 writes a segment for each.
    conn.execute_batch(
        "DELETE FROM note_search WHERE rowid IN (SELECT note FROM note_search_stale);
         INSERT INTO note_search(rowid, title, body, tags)
         SELECT t.note, t.title, t.body, t.tags
           FROM note_search_stale s CROSS JOIN note_search_text t ON t.note = s.note;
         DELETE FROM note_search_stale;",
    )?;
    if let Some(tx) = tx {
        tx.commit()?;
    }
    Ok(())
}

/// [`settle`] ahead of the next search, once nothing has written between two
/// calls. `seen` is what the last call returned: `None` when no note waits to
/// be indexed, else how many changes `conn` had made.
pub fn settle_when_quiet(conn: &Connection, seen: Option<u64>) -> AppResult<Option<u64>> {
    if !stale(conn)? {
        return Ok(None);
    }
    let changes = conn.total_changes();
    if seen != Some(changes) {
        return Ok(Some(changes));
    }
    settle(conn)?;
    Ok(None)
}

/// [`settle`] for a search. A full disk leaves the index as it is, and that
/// still answers. Returns whether it is up to date.
fn settle_or_log(conn: &Connection) -> bool {
    settle(conn)
        .inspect_err(|err| log::warn!("[search] the last change is not indexed: {err}"))
        .is_ok()
}

/// Take `notes`, which the caller is about to delete, out of the index in one
/// statement. Left to the delete trigger, each of them would have FTS5 write
/// a segment of its own, as each insert does ([`index_after`]).
pub fn forget(conn: &Connection, notes: &[String]) -> AppResult<()> {
    conn.execute(
        "DELETE FROM note_search WHERE rowid IN (
            SELECT rowid FROM notes WHERE id IN (SELECT value FROM json_each(?1)))",
        [json_list(notes)],
    )?;
    Ok(())
}

/// Run `insert`, which adds or changes many notes, without the trigger that
/// indexes each when the next is marked, then index them in one statement.
/// FTS5 flushes its pending index at every statement savepoint. The trigger
/// returns in the same transaction.
pub(crate) fn index_after<T>(
    conn: &Connection,
    insert: impl FnOnce() -> AppResult<T>,
) -> AppResult<T> {
    let trigger: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE type = 'trigger' AND name = 'note_search_settle'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let Some(trigger) = trigger else {
        return insert();
    };
    conn.execute_batch("DROP TRIGGER note_search_settle")?;
    let inserted = insert().and_then(|value| {
        settle(conn)?;
        Ok(value)
    });
    // A failure such as a full disk can roll the whole transaction back, and
    // the trigger with it. The insert's error is then the one to report.
    let restored = conn.execute_batch(&trigger);
    let value = inserted?;
    restored?;
    Ok(value)
}

/// Search the (non-trashed) notes for `query`. An empty or whitespace-only
/// query returns an empty result set — the UI shows a hint instead of
/// dumping every note.
pub fn search(
    conn: &Connection,
    query: &str,
    filters: &SearchFilters,
) -> AppResult<Vec<SearchHit>> {
    let mut hits = Vec::new();
    search_in_batches(conn, query, filters, &|| false, &mut |batch| {
        hits.extend(batch)
    })?;
    Ok(hits)
}

/// [`search`], handing the hits to `on_batch` best first, a few at a time.
/// `stop` is checked before each note is read; once it returns true the
/// search ends without another batch.
pub fn search_in_batches(
    conn: &Connection,
    query: &str,
    filters: &SearchFilters,
    stop: &dyn Fn() -> bool,
    on_batch: &mut dyn FnMut(Vec<SearchHit>),
) -> AppResult<()> {
    if !stop() {
        RunningSearch::start(conn, query, filters)?.run(conn, stop, on_batch)?;
    }
    Ok(())
}

/// A search that can be left and taken up again. Its notes are ranked at the
/// start and read as it runs, so one deleted in between is passed over.
pub struct RunningSearch {
    terms: Vec<String>,
    term_chars: Vec<Vec<char>>,
    rowids: std::vec::IntoIter<i64>,
    batch: Vec<SearchHit>,
    found: usize,
    can_settle: bool,
}

impl RunningSearch {
    pub fn start(conn: &Connection, query: &str, filters: &SearchFilters) -> AppResult<Self> {
        let can_settle = settle_or_log(conn);
        let query = nfc(query);
        let terms: Vec<String> = query.split_whitespace().map(fold_case).collect();
        let rowids = if terms.is_empty() {
            Vec::new()
        } else {
            ranked_rowids(conn, &query, &terms, filters)?
        };
        Ok(Self {
            term_chars: terms.iter().map(|t| t.chars().collect()).collect(),
            terms,
            rowids: rowids.into_iter(),
            batch: Vec::new(),
            found: 0,
            can_settle,
        })
    }

    /// Reads on until `pause`, checked before each note, returns true.
    /// Returns whether the search is over.
    pub fn run(
        &mut self,
        conn: &Connection,
        pause: &dyn Fn() -> bool,
        on_batch: &mut dyn FnMut(Vec<SearchHit>),
    ) -> AppResult<bool> {
        // In the browser, a sync writes notes between two runs.
        self.can_settle = self.can_settle && settle_or_log(conn);
        let mut text = conn.prepare_cached(NOTE_TEXT)?;
        let mut load = conn.prepare_cached(LOAD_NOTE)?;
        let mut load_tags =
            conn.prepare_cached("SELECT tag FROM note_tags WHERE note_id = ?1 ORDER BY tag")?;
        while self.found < MAX_HITS && !self.rowids.as_slice().is_empty() {
            if pause() {
                return Ok(false);
            }
            let Some(rowid) = self.rowids.next() else {
                break;
            };
            let Some((title, body, tags)) = text
                .query_row([rowid], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .optional()?
            else {
                continue;
            };
            if !all_present(&self.terms, &[&title, &body, &tags]) {
                continue;
            }
            let Some(mut note) = load.query_row([rowid], row_to_summary).optional()? else {
                continue;
            };
            note.tags = load_tags
                .query_map([&note.id], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let (snippet, snippet_matches) = build_snippet(&snippet_text(&body), &self.term_chars);
            self.batch.push(SearchHit {
                title_matches: find_matches(&note.title, &self.term_chars),
                note,
                snippet,
                snippet_matches,
            });
            self.found += 1;
            let size = if self.found <= FIRST_BATCH {
                FIRST_BATCH
            } else {
                BATCH
            };
            if self.batch.len() == size {
                on_batch(std::mem::take(&mut self.batch));
            }
        }
        if !self.batch.is_empty() {
            on_batch(std::mem::take(&mut self.batch));
        }
        Ok(true)
    }

    /// Leaves out the notes not read yet. The next run hands over the hits it
    /// still holds and is the last.
    pub fn cut_short(&mut self) {
        self.rowids = Vec::new().into_iter();
    }
}

/// [`SearchFilters`] on the note row `n`. A filter that is not set is NULL.
macro_rules! filtered {
    () => {
        " AND (:kinds IS NULL OR n.note_kind IN (SELECT value FROM json_each(:kinds)))
          AND (:edited_after IS NULL OR n.modified >= :edited_after)
          AND (:folders IS NULL
               OR n.parent_collection_id IN (SELECT value FROM json_each(:folders)))
          AND (NOT :favourites_only OR EXISTS (SELECT 1 FROM favourites f WHERE f.id = n.id))
          AND (:tags IS NULL OR NOT EXISTS (
              SELECT 1 FROM json_each(:tags) wanted WHERE NOT EXISTS (
                  SELECT 1 FROM note_tags t WHERE t.note_id = n.id
                     AND (t.tag = wanted.value
                          OR substr(t.tag, 1, length(wanted.value) + 1) = wanted.value || '/'))))"
    };
}

/// Notes that may match, best first. Every term still has to be checked
/// against the note: FTS5 folds case its own way, and a short term isn't in
/// its query at all. Notes in a trashed folder are left to [`LOAD_NOTE`],
/// which only runs for the notes read: the `active_notes` view runs its
/// recursive query once for each row it checks.
fn ranked_rowids(
    conn: &Connection,
    query: &str,
    terms: &[String],
    filters: &SearchFilters,
) -> AppResult<Vec<i64>> {
    let kinds = (!filters.kinds.is_empty()).then(|| json_list(&filters.kinds));
    let tags = (!filters.tags.is_empty()).then(|| json_list(&filters.tags));
    let folders = filters.folders.as_deref().map(json_list);
    let wanted = terms.join(" ");
    let indexed_terms: Vec<String> = query
        .split_whitespace()
        .filter(|term| term.chars().count() >= 3)
        .map(|term| format!("\"{}\"", term.replace('"', "\"\"")))
        .collect();
    if !indexed_terms.is_empty() {
        let mut stmt = conn.prepare_cached(RANKED_BY_INDEX)?;
        let rows = stmt.query_map(
            named_params! {
                ":kinds": kinds,
                ":tags": tags,
                ":edited_after": filters.edited_after,
                ":favourites_only": filters.favourites_only,
                ":folders": folders,
                ":terms": indexed_terms.join(" AND "),
            },
            |row| Ok((title_rank(row.get_ref(1)?.as_str()?, &wanted), row.get(0)?)),
        )?;
        let mut rows = rows.collect::<rusqlite::Result<Vec<(TitleRank, i64)>>>()?;
        rows.sort_by_key(|&(rank, _)| rank);
        return Ok(rows.into_iter().map(|(_, rowid)| rowid).collect());
    }

    let mut stmt = conn.prepare_cached(concat!(
        "SELECT n.rowid, n.title FROM notes n WHERE n.trashed_at IS NULL",
        filtered!(),
        " ORDER BY n.modified DESC"
    ))?;
    let mut rows = stmt
        .query_map(
            named_params! {
                ":kinds": kinds,
                ":tags": tags,
                ":edited_after": filters.edited_after,
                ":favourites_only": filters.favourites_only,
                ":folders": folders,
            },
            |row| {
                let title = row.get_ref(1)?.as_str()?;
                let rank = title_rank(title, &wanted);
                let title = fold_case(&nfc(title));
                let on_title = terms.iter().filter(|t| title.contains(t.as_str())).count();
                Ok(((rank, Reverse(on_title)), row.get::<_, i64>(0)?))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.sort_by_key(|&(order, _)| order);
    Ok(rows.into_iter().map(|(_, rowid)| rowid).collect())
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TitleRank {
    Exact,
    StartsWithQuery,
    Other,
}

/// `query` is folded, with one space between its terms.
fn title_rank(title: &str, query: &str) -> TitleRank {
    // Most titles start with another letter. A letter before a non-ASCII
    // character can still change with a combining mark.
    if let [first, second, ..] = title.trim_start().as_bytes() {
        if first.is_ascii()
            && second.is_ascii()
            && query.as_bytes().first() != Some(&first.to_ascii_lowercase())
        {
            return TitleRank::Other;
        }
    }
    let title = nfc(title);
    let mut folded = title
        .split_whitespace()
        .enumerate()
        .flat_map(|(i, word)| (i > 0).then_some(' ').into_iter().chain(word.chars()))
        .flat_map(char::to_lowercase);
    if !query.chars().all(|c| folded.next() == Some(c)) {
        TitleRank::Other
    } else if folded.next().is_some() {
        TitleRank::StartsWithQuery
    } else {
        TitleRank::Exact
    }
}

fn json_list(values: &[String]) -> String {
    serde_json::to_string(values).unwrap_or_default()
}

// CROSS JOIN keeps the index scan outside: given the choice, SQLite 3.51
// walks the notes and runs the MATCH once for each.
const RANKED_BY_INDEX: &str = concat!(
    "SELECT n.rowid, n.title FROM note_search s CROSS JOIN notes n ON n.rowid = s.rowid
     WHERE note_search MATCH :terms AND n.trashed_at IS NULL",
    filtered!(),
    " ORDER BY bm25(note_search, 10.0, 1.0, 1.0), n.modified DESC"
);

/// What a note is matched on, in NFC.
const NOTE_TEXT: &str = "SELECT title, body, tags FROM note_search WHERE rowid = ?1";

/// Nothing for a note in the trash or in a trashed folder.
const LOAD_NOTE: &str = "SELECT id, parent_collection_id, title, position, created, modified,
        trashed_at, space_id, EXISTS(SELECT 1 FROM favourites f WHERE f.id = active_notes.id) AS favourite,
        note_kind, payload_schema,
        EXISTS(SELECT 1 FROM sync_items s
                WHERE s.kind = 'note' AND s.row_id = active_notes.id AND s.state = 'live')
            AS pushed
     FROM active_notes WHERE id = (SELECT id FROM notes WHERE rowid = ?1)";

/// Whether every term is in one of `fields`.
fn all_present(terms: &[String], fields: &[&str]) -> bool {
    let fields: Vec<String> = fields.iter().map(|f| fold_case(f)).collect();
    terms
        .iter()
        .all(|t| fields.iter().any(|f| f.contains(t.as_str())))
}

pub(crate) fn nfc(s: &str) -> Cow<'_, str> {
    if is_nfc(s) {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(s.nfc().collect())
    }
}

/// Per-char case folding (incl. Greek Σ → σ), which may give more chars
/// than it was given (İ → i̇). Terms and text fold the same way, so a match
/// in the folded text is a match in the original.
fn fold_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while !rest.is_empty() {
        let ascii = rest
            .bytes()
            .position(|b| !b.is_ascii())
            .unwrap_or(rest.len());
        let start = out.len();
        out.push_str(&rest[..ascii]);
        out[start..].make_ascii_lowercase();
        let mut chars = rest[ascii..].chars();
        if let Some(c) = chars.next() {
            out.extend(c.to_lowercase());
        }
        rest = chars.as_str();
    }
    out
}

/// The chars of `fold_case` of `s` in NFC, with the UTF-16 span in `s` of the
/// chars each one came from.
fn folded_chars_with_spans(s: &str) -> (Vec<char>, Vec<(usize, usize)>) {
    let mut lower = Vec::with_capacity(s.len());
    let mut spans = Vec::with_capacity(s.len());
    let mut push = |c: char, span| {
        for folded in c.to_lowercase() {
            lower.push(folded);
            spans.push(span);
        }
    };
    let mut at = 0;
    let mut chars = s.chars().peekable();
    while let Some(first) = chars.next() {
        let mut cluster = vec![first];
        while let Some(c) = chars.next_if(|&c| may_compose_with_previous(c)) {
            cluster.push(c);
        }
        let start = at;
        at += cluster.iter().map(|c| c.len_utf16()).sum::<usize>();
        let composed: Vec<char> = cluster.iter().copied().nfc().collect();
        if composed == cluster {
            let mut from = start;
            for c in cluster {
                push(c, (from, from + c.len_utf16()));
                from += c.len_utf16();
            }
        } else {
            for c in composed {
                push(c, (start, at));
            }
        }
    }
    (lower, spans)
}

/// Whether NFC may merge `c` into what comes before it, or reorder the two.
fn may_compose_with_previous(c: char) -> bool {
    canonical_combining_class(c) != 0 || is_nfc_quick(std::iter::once(c)) == IsNormalized::Maybe
}

/// Return the ranges of every term match in `haystack`, case-insensitively,
/// in UTF-16 code units: valid as JavaScript `String#slice` arguments.
fn find_matches(haystack: &str, terms: &[Vec<char>]) -> Vec<MatchRange> {
    if terms.is_empty() || haystack.is_empty() {
        return Vec::new();
    }
    let (lower_chars, spans) = folded_chars_with_spans(haystack);
    let mut raw: Vec<(usize, usize)> = Vec::new();
    for term in terms {
        if term.is_empty() || term.len() > lower_chars.len() {
            continue;
        }
        let mut i = 0usize;
        while i + term.len() <= lower_chars.len() {
            if lower_chars[i..i + term.len()] == term[..] {
                raw.push((spans[i].0, spans[i + term.len() - 1].1));
                i += term.len();
            } else {
                i += 1;
            }
        }
    }
    merge_ranges(raw)
}

fn merge_ranges(mut raw: Vec<(usize, usize)>) -> Vec<MatchRange> {
    if raw.is_empty() {
        return Vec::new();
    }
    raw.sort_by_key(|(s, _)| *s);
    let mut out: Vec<MatchRange> = Vec::new();
    let (mut cs, mut ce) = raw[0];
    for &(s, e) in &raw[1..] {
        if s <= ce {
            if e > ce {
                ce = e;
            }
        } else {
            out.push(MatchRange { start: cs, end: ce });
            cs = s;
            ce = e;
        }
    }
    out.push(MatchRange { start: cs, end: ce });
    out
}

/// The text a reader sees in `body`, for snippets: block markers (headings,
/// quotes, bullets, task boxes, code fences, table rules and pipes) and
/// inline emphasis go, link, image and wikilink labels stay. Ranking still
/// runs on the raw body, so a term found only in a URL keeps its hit and the
/// snippet falls back to the opening text. Former lines are joined with
/// " · ". Mirrors the TS `snippetText`.
fn snippet_text(body: &str) -> String {
    static FENCE: OnceLock<Option<Regex>> = OnceLock::new();
    static TABLE_RULE: OnceLock<Option<Regex>> = OnceLock::new();
    static BLOCK_PREFIX: OnceLock<Option<Regex>> = OnceLock::new();
    static IMAGE: OnceLock<Option<Regex>> = OnceLock::new();
    static LINK: OnceLock<Option<Regex>> = OnceLock::new();
    static WIKILINK: OnceLock<Option<Regex>> = OnceLock::new();
    static STRONG: OnceLock<Option<Regex>> = OnceLock::new();
    static EMPHASIS: OnceLock<Option<Regex>> = OnceLock::new();
    static PIPE: OnceLock<Option<Regex>> = OnceLock::new();

    let s = replace_all_owned(
        strip_html_outside_code(body),
        cached_regex("snippet fence", r"(?m)^[ \t]*(?:```|~~~).*$", &FENCE),
        " ",
    );
    let s = replace_all_owned(
        s,
        cached_regex(
            "snippet table rule",
            r"(?m)^[ \t]*\|?(?:[ \t]*:?-{3,}:?[ \t]*\|)+[ \t]*(?::?-{3,}:?[ \t]*)?$",
            &TABLE_RULE,
        ),
        " ",
    );
    let s = replace_all_owned(
        s,
        cached_regex(
            "snippet block prefix",
            r"(?m)^[ \t]*(?:>[ \t]?)*(?:#{1,6}[ \t]+|(?:[-*+]|\d+[.)])[ \t]+(?:\[[ xX]\][ \t]+)?)?",
            &BLOCK_PREFIX,
        ),
        "",
    );
    let s = replace_all_owned(
        s,
        cached_regex("snippet image", r"!\[([^\]]*)\]\([^)]*\)", &IMAGE),
        "${1}",
    );
    let s = replace_all_owned(
        s,
        cached_regex("snippet link", r"\[([^\]]*)\]\([^)]*\)", &LINK),
        "${1}",
    );
    let s = match cached_regex(
        "snippet wikilink",
        r"\[\[([^\]|]*)(?:\|([^\]]*))?\]\]",
        &WIKILINK,
    ) {
        Some(re) => re
            .replace_all(&s, |c: &Captures| {
                c.get(2)
                    .or_else(|| c.get(1))
                    .map_or("", |m| m.as_str())
                    .to_string()
            })
            .into_owned(),
        None => s,
    };
    let s = replace_all_owned(
        s,
        cached_regex("snippet strong", r"\*\*|__|~~|`", &STRONG),
        "",
    );
    let s = replace_all_owned(
        s,
        cached_regex(
            "snippet emphasis",
            r"(^|[^\w*])[*_]([^*_\s](?:[^*_]*[^*_\s])?)[*_]",
            &EMPHASIS,
        ),
        "${1}${2}",
    );
    let s = replace_all_owned(
        s,
        cached_regex("snippet pipe", r"[ \t]*\|[ \t]*", &PIPE),
        " ",
    );
    // Separate what were lines so a heading or list item doesn't run into
    // the next one ("open. Itinerary Thursday:").
    s.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Drop HTML comments, and HTML tags outside code. In a fenced block or an
/// inline code span, `<T>` is part of the text. Mirrors the TS
/// `stripHtmlOutsideCode`.
fn strip_html_outside_code(body: &str) -> String {
    static COMMENT: OnceLock<Option<Regex>> = OnceLock::new();
    static TAG: OnceLock<Option<Regex>> = OnceLock::new();
    static FENCE_OPEN: OnceLock<Option<Regex>> = OnceLock::new();
    let body = replace_all_owned(
        body.to_string(),
        cached_regex("snippet html comment", r"(?s)<!--.*?-->", &COMMENT),
        " ",
    );
    let tag = cached_regex("snippet html tag", r"</?[a-zA-Z][^>]*>", &TAG);
    let fence = cached_regex("snippet fence open", r"^[ \t]*(?:```|~~~)", &FENCE_OPEN);
    let mut fenced = false;
    body.split('\n')
        .map(|line| {
            if fence.is_some_and(|re| re.is_match(line)) {
                fenced = !fenced;
                return line.to_string();
            }
            if fenced {
                return line.to_string();
            }
            // Every second piece between backticks is an inline code span.
            line.split('`')
                .enumerate()
                .map(|(i, piece)| match tag {
                    Some(re) if i % 2 == 0 => re.replace_all(piece, " ").into_owned(),
                    _ => piece.to_string(),
                })
                .collect::<Vec<_>>()
                .join("`")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Take a short excerpt of `body` centred on the first match of any
/// term, with the matched ranges relative to the returned snippet.
/// Falls back to the leading chars of the body when no body match exists
/// (title-only hits still get a preview).
fn build_snippet(body: &str, terms: &[Vec<char>]) -> (String, Vec<MatchRange>) {
    if body.is_empty() {
        return (String::new(), Vec::new());
    }

    let body_chars: Vec<char> = body.chars().collect();
    // Lowercasing can lengthen a char (İ → i̇), so keep where each came from.
    let (body_lower, origin): (Vec<char>, Vec<usize>) = body_chars
        .iter()
        .enumerate()
        .flat_map(|(i, c)| c.to_lowercase().map(move |lower| (lower, i)))
        .unzip();

    let mut first_match: Option<usize> = None;
    for term in terms {
        if term.is_empty() || term.len() > body_lower.len() {
            continue;
        }
        let mut i = 0usize;
        while i + term.len() <= body_lower.len() {
            if body_lower[i..i + term.len()] == term[..] {
                first_match = Some(match first_match {
                    Some(prev) => prev.min(i),
                    None => i,
                });
                break;
            }
            i += 1;
        }
    }

    let body_char_count = body_chars.len();
    let start_char = match first_match {
        Some(c) => origin[c].saturating_sub(SNIPPET_PRE_CHARS),
        None => 0,
    };
    let end_char = (start_char + SNIPPET_LEN_CHARS).min(body_char_count);

    let snippet_raw: String = body_chars[start_char..end_char].iter().collect();
    let snippet = collapse_whitespace(&snippet_raw);

    let prefix = if start_char > 0 { "…" } else { "" };
    let suffix = if end_char < body_char_count {
        "…"
    } else {
        ""
    };
    let prefix_units = prefix.encode_utf16().count();

    let inner_matches = find_matches(&snippet, terms);
    let shifted: Vec<MatchRange> = inner_matches
        .into_iter()
        .map(|m| MatchRange {
            start: m.start + prefix_units,
            end: m.end + prefix_units,
        })
        .collect();

    (format!("{prefix}{snippet}{suffix}"), shifted)
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if !prev_ws {
                out.push(' ');
            }
            prev_ws = true;
        } else {
            out.push(c);
            prev_ws = false;
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn vault() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        conn
    }

    fn note(conn: &Connection, id: &str, title: &str, body: &str, modified: &str) {
        conn.execute(
            "INSERT INTO notes(id, title, body, created, modified) VALUES (?1, ?2, ?3, ?4, ?4)",
            rusqlite::params![id, title, body, crate::time::from_rfc3339(modified)],
        )
        .unwrap();
    }

    /// Walking the notes instead runs the MATCH once per note, which took a
    /// search of 20,000 notes from 20 ms to 4 s.
    #[test]
    fn ranking_starts_from_the_full_text_index() {
        let conn = vault();
        let mut stmt = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {RANKED_BY_INDEX}"))
            .unwrap();
        let mut plan = stmt.raw_query();
        let first: String = plan.next().unwrap().unwrap().get(3).unwrap();
        assert!(first.starts_with("SCAN s VIRTUAL TABLE"), "{first}");
    }

    #[test]
    fn hits_come_in_batches_until_the_cap_or_a_stop() {
        let conn = vault();
        for i in 0..MAX_HITS + 10 {
            note(
                &conn,
                &format!("n{i}"),
                &format!("Note {i}"),
                "needle",
                "2026-01-01T00:00:00Z",
            );
        }
        let sizes = RefCell::new(Vec::new());
        search_in_batches(
            &conn,
            "needle",
            &SearchFilters::default(),
            &|| false,
            &mut |batch| sizes.borrow_mut().push(batch.len()),
        )
        .unwrap();
        assert_eq!(*sizes.borrow(), [20, 60, 60, 60]);

        let sent = Cell::new(0);
        search_in_batches(
            &conn,
            "needle",
            &SearchFilters::default(),
            &|| sent.get() > 0,
            &mut |batch| sent.set(sent.get() + batch.len()),
        )
        .unwrap();
        assert_eq!(sent.get(), FIRST_BATCH);
    }

    #[test]
    fn a_search_left_after_each_note_finds_what_one_run_does_until_cut_short() {
        let conn = vault();
        for i in 0..FIRST_BATCH + 5 {
            note(
                &conn,
                &format!("n{i}"),
                &format!("Note {i}"),
                "needle",
                "2026-01-01T00:00:00Z",
            );
        }
        let filters = SearchFilters::default();
        let ids = |hits: &[SearchHit]| -> Vec<String> {
            hits.iter().map(|hit| hit.note.id.clone()).collect()
        };
        let whole = ids(&search(&conn, "needle", &filters).unwrap());

        let mut running = RunningSearch::start(&conn, "needle", &filters).unwrap();
        let mut hits = Vec::new();
        let mut runs = 1;
        loop {
            let checks = Cell::new(0);
            let one_note = || checks.replace(checks.get() + 1) == 1;
            if running
                .run(&conn, &one_note, &mut |batch| hits.extend(batch))
                .unwrap()
            {
                break;
            }
            runs += 1;
        }
        assert_eq!(runs, FIRST_BATCH + 5);
        assert_eq!(ids(&hits), whole);

        let mut running = RunningSearch::start(&conn, "needle", &filters).unwrap();
        let mut hits = Vec::new();
        let checks = Cell::new(0);
        let three_notes = || checks.replace(checks.get() + 1) == 3;
        assert!(!running
            .run(&conn, &three_notes, &mut |batch| hits.extend(batch))
            .unwrap());
        running.cut_short();
        assert!(running
            .run(&conn, &|| true, &mut |batch| hits.extend(batch))
            .unwrap());
        assert_eq!(ids(&hits), whole[..3]);
    }

    #[test]
    fn a_note_changed_between_two_runs_of_a_search_is_read_as_it_is() {
        let conn = vault();
        let at = "2026-01-01T00:00:00Z";
        for id in ["gains", "loses"] {
            note(&conn, id, id, "", at);
            let body = if id == "loses" { "xy" } else { "" };
            conn.execute("UPDATE notes SET body = ?1 WHERE id = ?2", [body, id])
                .unwrap();
        }
        for (change, left) in [
            (
                "UPDATE notes SET body = 'xy' WHERE id = 'gains'",
                vec!["gains", "loses"],
            ),
            (
                "UPDATE notes SET body = '' WHERE id = 'loses'",
                vec!["gains"],
            ),
        ] {
            let mut running = RunningSearch::start(&conn, "xy", &SearchFilters::default()).unwrap();
            conn.execute(change, []).unwrap();
            let mut hits = Vec::new();
            running
                .run(&conn, &|| false, &mut |batch| hits.extend(batch))
                .unwrap();
            let mut found = ids(hits);
            found.sort();
            assert_eq!(found, left, "{change}");
        }
    }

    #[test]
    fn a_query_too_short_for_the_index_puts_title_hits_first() {
        let conn = vault();
        note(&conn, "title", "Go", "a board game", "2026-01-01T00:00:00Z");
        note(
            &conn,
            "body",
            "Errands",
            "go to the shop",
            "2026-02-01T00:00:00Z",
        );
        note(
            &conn,
            "neither",
            "Recipes",
            "lentils",
            "2026-03-01T00:00:00Z",
        );
        let ids: Vec<String> = search(&conn, "GO", &SearchFilters::default())
            .unwrap()
            .into_iter()
            .map(|hit| hit.note.id)
            .collect();
        assert_eq!(ids, ["title", "body"]);
    }

    #[test]
    fn an_exact_title_comes_first_then_titles_that_start_with_the_query() {
        let conn = vault();
        let old = "2026-01-01T00:00:00Z";
        // The index ranks a match in a long note below one in a short note.
        let long = "words ".repeat(400);
        for i in 0..500 {
            let at = format!("2026-02-01T00:{:02}:{:02}Z", i / 60, i % 60);
            let body = if i % 7 == 0 { &long } else { "" };
            note(&conn, &format!("n{i}"), &format!("Note {i}"), body, &at);
        }
        note(&conn, "go", "Go", "", old);
        note(&conn, "go on", "go on", "", old);
        let often = "projet été ".repeat(20);
        note(&conn, "mentions", "Le projet été, projet été", &often, old);
        note(&conn, "starts", "Projet été 2026", &long, old);
        // Saved with a combining accent, as macOS file names have it.
        note(&conn, "exact", "Projet e\u{301}te\u{301}", &long, old);
        note(&conn, "spaced", "Two  spaces", &long, old);
        note(&conn, "mentions two", "The two spaces", "", old);
        note(&conn, "unaccented", "Projet ete", &often, old);
        for i in 0..5 {
            let at = "2026-03-01T00:00:00Z";
            note(&conn, &format!("ago{i}"), "Long ago", "go go on", at);
        }

        let top = |query: &str, n: usize| -> Vec<String> {
            let hits = search(&conn, query, &SearchFilters::default()).unwrap();
            ids(hits).into_iter().take(n).collect()
        };
        assert_eq!(top("note 0", 1), ["n0"]);
        assert_eq!(top(" NOTE  7 ", 1), ["n7"]);
        assert_eq!(top("two  spaces", 1), ["spaced"]);
        assert_eq!(top("note 49", 4), ["n49", "n499", "n498", "n496"]);
        assert_eq!(top("projet ÉTÉ", 3), ["exact", "starts", "mentions"]);
        // Too short for the index.
        assert_eq!(top("go", 2), ["go", "go on"]);
    }

    /// 210 notes rank above "Old", which has the word once in a long body.
    #[test]
    fn filters_reach_past_the_best_hits() {
        let conn = vault();
        let recent = "2026-06-01T00:00:00Z";
        for i in 0..MAX_HITS + 10 {
            note(&conn, &format!("n{i}"), "Needle", "needle zq", recent);
        }
        let old = "2026-01-01T00:00:00Z";
        for (id, kind, tag) in [
            ("board", "kanban", "work/urgent"),
            ("text", "markdown", "workshop"),
        ] {
            let body = format!("{} needle zq", "hay ".repeat(500));
            note(&conn, id, "Old", &body, old);
            conn.execute("UPDATE notes SET note_kind = ?2 WHERE id = ?1", [id, kind])
                .unwrap();
            conn.execute(
                "INSERT INTO note_tags(note_id, tag) VALUES (?1, ?2)",
                [id, tag],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO favourites(id, created) VALUES ('board', 1)",
            [],
        )
        .unwrap();
        let folder = crate::collections::CreateCollection {
            name: "Folder".into(),
            parent_collection_id: None,
        };
        let folder = crate::collections::create(&conn, folder).unwrap().id;
        conn.execute(
            "UPDATE notes SET parent_collection_id = ?1 WHERE id = 'text'",
            [&folder],
        )
        .unwrap();
        // `zq` is too short for the index.
        for query in ["needle", "zq"] {
            let found = |filters: SearchFilters| ids(search(&conn, query, &filters).unwrap());
            let none = SearchFilters::default;
            let best = found(none());
            assert_eq!(best.len(), MAX_HITS);
            assert!(!best.contains(&"board".to_string()));

            let list = |values: &[&str]| values.iter().map(|v| v.to_string()).collect();
            let kinds = |values: &[&str]| SearchFilters {
                kinds: list(values),
                ..none()
            };
            let tags = |values: &[&str]| SearchFilters {
                tags: list(values),
                ..none()
            };
            assert_eq!(found(kinds(&["kanban", "pdf"])), ["board"]);
            assert_eq!(found(tags(&["work"])), ["board"]);
            assert_eq!(found(tags(&["work/urgent", "work"])), ["board"]);
            assert!(found(tags(&["work", "workshop"])).is_empty());
            assert_eq!(
                found(SearchFilters {
                    favourites_only: true,
                    ..none()
                }),
                ["board"]
            );
            let in_folders = |folders| SearchFilters {
                folders: Some(folders),
                ..none()
            };
            assert_eq!(found(in_folders(vec![folder.clone()])), ["text"]);
            assert!(found(in_folders(vec![])).is_empty());
            let edited_after = |time| SearchFilters {
                edited_after: crate::time::from_rfc3339(time),
                tags: list(&["workshop"]),
                ..none()
            };
            assert_eq!(found(edited_after(old)), ["text"]);
            assert!(found(edited_after(recent)).is_empty());
        }
    }

    /// A backup is a `VACUUM INTO` copy. The index names notes by rowid, which
    /// SQLite's documentation lets a VACUUM change where no column holds it.
    #[test]
    fn a_backup_copy_keeps_the_index_on_its_notes() {
        let conn = vault();
        for id in ["first", "second", "third"] {
            note(&conn, id, id, "", "2026-01-01T00:00:00Z");
        }
        conn.execute("DELETE FROM notes WHERE id = 'first'", [])
            .unwrap();
        assert_eq!(marked(&conn), ["third"]);
        let path = std::env::temp_dir().join(format!("{}.db", uuid::Uuid::new_v4()));
        conn.execute("VACUUM INTO ?1", [path.to_str().unwrap()])
            .unwrap();
        let copy = Connection::open(&path).unwrap();
        install(&copy).unwrap();
        let found = search(&copy, "third", &SearchFilters::default());
        copy.close().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(ids(found.unwrap()), ["third"]);
    }

    fn marked(conn: &Connection) -> Vec<String> {
        conn.prepare("SELECT id FROM notes JOIN note_search_stale ON note = notes.rowid")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn index_writes(ran: &[String]) -> usize {
        ran.iter()
            .filter(|sql| sql.starts_with("REPLACE INTO 'main'.'note_search_data'"))
            .count()
    }

    #[test]
    fn saves_of_one_note_are_indexed_once_by_the_next_search() {
        let mut conn = vault();
        let at = "2026-01-01T00:00:00Z";
        note(&conn, "open", "Open", "first words", at);
        settle(&conn).unwrap();
        let saves = crate::db::statements_of(&mut conn, |conn| {
            for sql in [
                "UPDATE notes SET body = 'second words' WHERE id = 'open'",
                "UPDATE notes SET body = 'third words' WHERE id = 'open'",
                "UPDATE notes SET title = 'Renamed' WHERE id = 'open'",
                "INSERT INTO note_tags VALUES ('open', 'draft')",
            ] {
                conn.execute(sql, []).unwrap();
            }
        });
        assert_eq!(index_writes(&saves), 0);

        let found = |query| ids(search(&conn, query, &SearchFilters::default()).unwrap());
        for query in ["third", "renamed", "draft"] {
            assert_eq!(found(query), ["open"], "{query}");
        }
        for query in ["first", "second", "open"] {
            assert!(found(query).is_empty(), "{query}");
        }
        assert!(marked(&conn).is_empty());
        let again = crate::db::statements_of(&mut conn, |conn| {
            search(conn, "third", &SearchFilters::default()).unwrap()
        });
        assert_eq!(index_writes(&again), 0);
    }

    #[test]
    fn a_full_disk_leaves_a_search_the_index_it_has() {
        let conn = vault();
        let at = "2026-01-01T00:00:00Z";
        note(&conn, "edited", "Plan", "first words", at);
        note(&conn, "other", "Other", "words too", at);
        settle(&conn).unwrap();
        let long: String = (0..20_000).map(|i| format!("w{i} ")).collect();
        conn.execute("UPDATE notes SET body = ?1 WHERE id = 'edited'", [&long])
            .unwrap();
        let pages: i64 = conn
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .unwrap();
        let limit = |pages: i64| {
            conn.query_row(&format!("PRAGMA max_page_count = {pages}"), [], |_| Ok(()))
                .unwrap()
        };
        let found = |query| {
            let mut found = ids(search(&conn, query, &SearchFilters::default()).unwrap());
            found.sort();
            found
        };

        limit(pages);
        assert!(settle(&conn).is_err(), "the disk is full");
        assert_eq!(found("words"), ["edited", "other"]);
        assert!(found("w19999").is_empty());
        assert_eq!(marked(&conn), ["edited"]);

        limit(1 << 30);
        assert_eq!(found("words"), ["other"]);
        assert_eq!(found("w19999"), ["edited"]);
    }

    #[test]
    fn a_changed_note_is_indexed_once_the_vault_is_quiet() {
        let conn = vault();
        let at = "2026-01-01T00:00:00Z";
        let look = |seen| settle_when_quiet(&conn, seen).unwrap();
        assert_eq!(look(None), None);

        note(&conn, "open", "Open", "first words", at);
        let first = look(None);
        assert!(first.is_some());
        // Someone is still writing it.
        conn.execute("UPDATE notes SET body = 'more' WHERE id = 'open'", [])
            .unwrap();
        let second = look(first);
        assert_ne!(second, first);
        assert_eq!(marked(&conn), ["open"]);
        // Any other write counts too.
        conn.execute("INSERT INTO favourites(id, created) VALUES ('x', 1)", [])
            .unwrap();
        let third = look(second);
        assert!(third.is_some());

        assert_eq!(look(third), None);
        assert!(marked(&conn).is_empty());
    }

    /// Whatever writes the notes, a search has one of them to index at most,
    /// and then holds what they say.
    #[test]
    fn the_index_is_never_more_than_one_note_behind() {
        let conn = vault();
        let at = "2026-01-01T00:00:00Z";
        for id in ["a", "b", "c", "d"] {
            note(&conn, id, id, &format!("body of {id}"), at);
            assert_eq!(marked(&conn), [id]);
        }
        for (sql, left) in [
            (
                "UPDATE notes SET body = 'new text' WHERE id = 'a'",
                vec!["a"],
            ),
            // Nothing the index holds.
            (
                "UPDATE notes SET modified = 5, body = body WHERE id = 'b'",
                vec!["a"],
            ),
            // The statement's conflict rule is the triggers' too.
            (
                "INSERT OR IGNORE INTO note_tags VALUES ('b', 'one'), ('a', 'one')",
                vec!["a"],
            ),
            (
                "INSERT OR IGNORE INTO note_tags VALUES ('b', 'two')",
                vec!["b"],
            ),
            (
                "UPDATE note_tags SET note_id = 'c' WHERE tag = 'two'",
                vec!["c"],
            ),
            ("DELETE FROM note_tags WHERE note_id = 'b'", vec!["b"]),
            ("UPDATE notes SET title = title || '!'", vec!["d"]),
            ("DELETE FROM notes WHERE id = 'd'", vec![]),
            // The rowid of the deleted note.
            (
                "INSERT INTO notes(id, title, created, modified) VALUES ('e', 'E', 1, 1)",
                vec!["e"],
            ),
            (
                "UPDATE notes SET note_kind = 'pdf', pdf_text = 'page' WHERE id = 'a'",
                vec!["a"],
            ),
            ("DELETE FROM notes WHERE id IN ('a', 'b')", vec![]),
        ] {
            conn.execute(sql, []).unwrap();
            assert_eq!(marked(&conn), left, "{sql}");
            let tx = conn.unchecked_transaction().unwrap();
            settle(&tx).unwrap();
            let differ: i64 = tx
                .query_row(
                    "SELECT (SELECT COUNT(*) FROM
                               (SELECT * FROM note_search_text
                                EXCEPT SELECT rowid, title, body, tags FROM note_search))
                          + abs((SELECT COUNT(*) FROM notes) - (SELECT COUNT(*) FROM note_search))",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(differ, 0, "{sql}");
            tx.execute_batch("INSERT INTO note_search(note_search) VALUES ('integrity-check')")
                .unwrap();
            // Rolled back, so that the next statement finds the mark.
        }
    }

    fn ids(hits: Vec<SearchHit>) -> Vec<String> {
        hits.into_iter().map(|hit| hit.note.id).collect()
    }

    /// "Café", "한국어" and "Tiếng" as macOS and some Vietnamese keyboards
    /// write them, next to the composed form most others write.
    #[test]
    fn composed_and_decomposed_text_find_each_other() {
        let conn = vault();
        let at = "2026-01-01T00:00:00Z";
        note(
            &conn,
            "composed",
            "Caf\u{e9}",
            "\u{d55c}\u{ad6d}\u{c5b4}",
            at,
        );
        note(
            &conn,
            "decomposed",
            "Cafe\u{301}",
            "\u{1112}\u{1161}\u{11ab}\u{1100}\u{116e}\u{11a8}\u{110b}\u{1165}",
            at,
        );
        for query in [
            "caf\u{e9}",
            "cafe\u{301}",
            // Two syllables once composed, too short for the index.
            "\u{d55c}\u{ad6d}",
            "\u{1112}\u{1161}\u{11ab}\u{1100}\u{116e}\u{11a8}",
            "\u{d55c}\u{ad6d}\u{c5b4}",
        ] {
            let mut found = ids(search(&conn, query, &SearchFilters::default()).unwrap());
            found.sort();
            assert_eq!(found, ["composed", "decomposed"], "{query}");
        }

        conn.execute(
            "UPDATE notes SET title = 'Tie\u{302}\u{301}ng', body = 'ti\u{ea}\u{301}ng'
             WHERE id = 'decomposed'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO note_tags(note_id, tag) VALUES ('composed', 'nai\u{308}ve')",
            [],
        )
        .unwrap();
        assert_eq!(
            ids(search(&conn, "ti\u{1ebf}ng", &SearchFilters::default()).unwrap()),
            ["decomposed"]
        );
        assert_eq!(
            ids(search(&conn, "na\u{ef}ve", &SearchFilters::default()).unwrap()),
            ["composed"]
        );

        index_after(&conn, || {
            note(&conn, "imported", "Re\u{301}sume\u{301}", "", at);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            ids(search(&conn, "r\u{e9}sum\u{e9}", &SearchFilters::default()).unwrap()),
            ["imported"]
        );
    }

    #[test]
    fn a_decomposed_title_is_highlighted_as_it_is_stored() {
        assert_eq!(
            highlighted("Le cafe\u{301} noir", "caf\u{e9}"),
            ["cafe\u{301}"]
        );
        assert_eq!(highlighted("Le cafe\u{301} noir", "noir"), ["noir"]);
        // The angstrom sign becomes the letter, without the digit before it.
        assert_eq!(highlighted("10\u{212b}", "10"), ["10"]);
        assert_eq!(highlighted("10\u{212b}", "\u{e5}"), ["\u{212b}"]);
        // A Bengali vowel sign that could compose, after a letter it can't
        // compose with.
        assert_eq!(highlighted("\u{995}\u{9be}", "\u{995}"), ["\u{995}"]);
    }

    fn highlighted(text: &str, query: &str) -> Vec<String> {
        let terms: Vec<Vec<char>> = query
            .split_whitespace()
            .map(|t| t.to_lowercase().chars().collect())
            .collect();
        let units: Vec<u16> = text.encode_utf16().collect();
        find_matches(text, &terms)
            .iter()
            .map(|m| String::from_utf16(&units[m.start..m.end]).unwrap())
            .collect()
    }

    #[test]
    fn match_ranges_count_utf16_units() {
        assert_eq!(highlighted("🎉 Party plans", "party"), ["Party"]);
        assert_eq!(highlighted("Fun 🎉🎉 times", "🎉"), ["🎉🎉"]);
        assert_eq!(highlighted("İstanbul trip", "trip"), ["trip"]);
    }

    #[test]
    fn snippet_finds_a_match_after_chars_that_lowercase_longer() {
        // Each İ lowercases to two chars.
        let body = format!("{} needle", "İ".repeat(60));
        let (snippet, matches) = build_snippet(&body, &["needle".chars().collect()]);
        let units: Vec<u16> = snippet.encode_utf16().collect();
        let [m] = &matches[..] else {
            panic!("{matches:?}")
        };
        assert_eq!(
            String::from_utf16(&units[m.start..m.end]).unwrap(),
            "needle"
        );
    }
}
