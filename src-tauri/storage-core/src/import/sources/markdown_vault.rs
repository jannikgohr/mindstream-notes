//! Markdown-on-disk sources: a plain GFM folder today, Obsidian and Joplin's
//! Markdown export layered on the same walker later.
//!
//! Everything these formats disagree about is a [`Flavour`] flag; the walking,
//! folder mapping, frontmatter handling and attachment resolution are shared,
//! because they are the same job in all three.
//!
//! This is also the source the big-vault performance test runs through:
//! `mediawiki-to-markdown` emits exactly this shape — one `.md` per page,
//! YAML frontmatter, relative links between pages.

use crate::error::{AppError, AppResult};
use crate::import::files::ImportFiles;
use crate::import::links::{self, RewriteOptions};
use crate::import::markdown;
use crate::import::mime;
use crate::import::model::{
    AliasTier, AttachmentRef, FolderIndex, ItemIndex, SourceIndex, StagedNote,
};
use crate::import::read_ahead::{read_each, ReadAhead};
use crate::import::source::{ImportSource, LoadedItem};
use crate::notes::NoteKind;
use crate::search::nfc;
use std::borrow::Cow;
use std::collections::HashMap;

/// Directories that are never note content. Dot-directories are skipped
/// wholesale on top of this, which covers `.obsidian`, `.trash` and `.git`.
const SKIPPED_DIRS: &[&str] = &["node_modules", "__MACOSX"];

/// How much of a file to read during phase 1 to recover its frontmatter.
///
/// Phase 1 is meant to be a body-free walk, and this is the one deliberate
/// exception: a note's real title and its `aliases:` are link targets, so
/// missing them means missing links. Capping the peek keeps it to one open and
/// one read per file — the tail of a 500 KB note is never touched, and the
/// second (full) read in phase 2 hits a warm page cache.
const FRONTMATTER_PEEK_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavour {
    /// Plain markdown folder. Links are ordinary relative markdown links;
    /// `[[…]]` is not a link syntax here and must not be treated as one.
    Gfm,
    /// An Obsidian vault: `[[wikilinks]]`, `![[embeds]]`, inline `#tags`, and
    /// frontmatter `aliases:`. Obsidian resolves both links and attachments by
    /// *name* rather than by path, so a bare `![[diagram.png]]` finds the file
    /// wherever it lives in the vault.
    Obsidian,
    /// Joplin's "Markdown + Front Matter" export: a real folder tree, YAML
    /// frontmatter, resources under `_resources/`.
    ///
    /// Joplin rewrites resource links to relative paths on the way out, but
    /// whether it rewrites *note* links depends on the version — older exports
    /// leave `:/id` in place. Both forms are therefore enabled, and the `:/id`
    /// pass simply finds nothing when the export already resolved them.
    JoplinMarkdown,
}

pub struct MarkdownVaultSource {
    files: Box<dyn ImportFiles>,
    flavour: Flavour,
    /// Root-relative directory path → minted collection id, so phase 2 can
    /// place a note without re-walking.
    folder_ids: HashMap<String, String>,
    /// Lowercased file name → root-relative path, for every non-markdown file
    /// in the vault.
    ///
    /// Obsidian addresses attachments by bare name (`![[diagram.png]]`) no
    /// matter which folder they sit in, so resolving one means knowing every
    /// file's name up front. Built during the index walk, which is already
    /// visiting all of them.
    attachments_by_name: HashMap<String, String>,
    /// Composed path → path, for each such file whose path is not composed.
    /// macOS writes the `ü` of a file name as two characters.
    decomposed_paths: HashMap<String, String>,
    notes: ReadAhead,
}

impl MarkdownVaultSource {
    pub fn new(files: Box<dyn ImportFiles>, flavour: Flavour) -> Self {
        Self {
            files,
            flavour,
            folder_ids: HashMap::new(),
            attachments_by_name: HashMap::new(),
            decomposed_paths: HashMap::new(),
            notes: ReadAhead::default(),
        }
    }
}

impl ImportSource for MarkdownVaultSource {
    fn index(&mut self) -> AppResult<SourceIndex> {
        let mut out = SourceIndex::default();
        let mut notes = Vec::new();
        for entry in self.files.walk(&is_skipped_dir) {
            let relative = entry.path;
            if entry.is_dir {
                let id = format!("col_{}", uuid::Uuid::new_v4());
                let parent = parent_dir(&relative)
                    .and_then(|p| self.folder_ids.get(p))
                    .cloned();
                let name = file_name(&relative);
                self.folder_ids.insert(relative, id.clone());
                out.folders.push(FolderIndex {
                    id,
                    parent_id: parent,
                    name,
                });
                continue;
            }

            if !mime::is_markdown(&relative) {
                // First one wins, so a deterministic sorted walk makes the
                // choice between same-named files stable across runs.
                self.attachments_by_name
                    .entry(name_key(&relative))
                    .or_insert_with(|| relative.clone());
                if let Cow::Owned(composed) = nfc(&relative) {
                    self.decomposed_paths.insert(composed, relative);
                }
                continue;
            }
            notes.push(relative);
        }
        read_each(
            self.files.as_ref(),
            &notes,
            Some(FRONTMATTER_PEEK_BYTES),
            |path, head| {
                out.items.push(self.index_note(path, head.ok().as_deref()));
            },
        );
        self.notes = ReadAhead::new(notes);
        Ok(out)
    }

    fn load(&mut self, item: &ItemIndex) -> AppResult<LoadedItem> {
        let raw = self
            .notes
            .read(self.files.as_ref(), &item.locator)
            .map_err(|err| AppError::InvalidArg(format!("{}: {err}", item.locator)))?;
        // Vaults exported from older tools carry stray Latin-1 bytes; losing
        // one character to a replacement marker beats losing the whole note.
        let raw = String::from_utf8_lossy(&raw).into_owned();
        let (frontmatter, body) = markdown::split_frontmatter(&raw);
        let stem = file_stem(&item.locator);

        let title = frontmatter
            .title
            .clone()
            .unwrap_or_else(|| markdown::infer_title(body, &stem));

        let body = links::html_images_to_markdown(body);

        // Rewrite `![[file.png]]` into ordinary image syntax BEFORE anything
        // else looks at the body: left alone, the wikilink pass would turn an
        // embedded image into a note link.
        let body = match self.flavour {
            Flavour::Obsidian => self.expand_file_links(&item.locator, &body),
            Flavour::Gfm | Flavour::JoplinMarkdown => body,
        };

        let mut tags = frontmatter.tags.clone();
        if self.flavour == Flavour::Obsidian {
            for tag in markdown::extract_inline_tags(&body) {
                if !tags.contains(&tag) {
                    tags.push(tag);
                }
            }
        }

        let attachments = self.collect_attachments(&item.locator, &body);

        let fs_modified = self.files.modified(&item.locator);

        Ok(LoadedItem {
            note: StagedNote {
                note_id: item.note_id.clone(),
                title,
                folder_id: item.folder_id.clone(),
                body: body.trim_start_matches(['\n', '\r']).to_string(),
                tags,
                created: normalize_timestamp(frontmatter.created.as_deref()),
                modified: normalize_timestamp(frontmatter.modified.as_deref()).or(fs_modified),
                note_kind: NoteKind::Markdown,
            },
            attachments,
        })
    }

    fn attachment_bytes(&mut self, reference: &AttachmentRef) -> AppResult<Option<Vec<u8>>> {
        match self.files.read(&reference.locator) {
            Ok(bytes) => Ok(Some(bytes)),
            // Vanished between the index walk and now, or a permission
            // problem. One missing image is not a failed import.
            Err(err) => {
                log::warn!(
                    "[import] attachment {} unreadable: {err}",
                    reference.locator
                );
                Ok(None)
            }
        }
    }

    fn rewrite_options(&self) -> RewriteOptions {
        match self.flavour {
            // `[[…]]` in plain GFM is far more likely to be a citation marker
            // than a link, so the wikilink pass stays off.
            Flavour::Gfm => RewriteOptions {
                markdown_links: true,
                ..Default::default()
            },
            Flavour::Obsidian => RewriteOptions {
                wikilinks: true,
                markdown_links: true,
                ..Default::default()
            },
            Flavour::JoplinMarkdown => RewriteOptions {
                markdown_links: true,
                id_links: true,
                ..Default::default()
            },
        }
    }
}

impl MarkdownVaultSource {
    /// `head` is the start of the file, `None` if it could not be read.
    fn index_note(&self, relative: &str, head: Option<&[u8]>) -> ItemIndex {
        let stem = file_stem(relative);
        let frontmatter = head
            .map(|head| markdown::split_frontmatter(&String::from_utf8_lossy(head)).0)
            .unwrap_or_default();
        let title = frontmatter
            .title
            .clone()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| stem.clone());

        let mut aliases = vec![
            (AliasTier::FullPath, relative.to_string()),
            (AliasTier::FullPath, strip_extension(relative)),
            (AliasTier::Basename, file_name(relative)),
            (AliasTier::Basename, stem.clone()),
            (AliasTier::Title, title.clone()),
            (AliasTier::NormalizedTitle, links::normalize_title(&title)),
            // The file stem matters even when frontmatter renamed the note:
            // links in the vault were written against the file name.
            (AliasTier::NormalizedTitle, links::normalize_title(&stem)),
        ];
        for alias in &frontmatter.aliases {
            aliases.push((AliasTier::Title, alias.clone()));
            aliases.push((AliasTier::NormalizedTitle, links::normalize_title(alias)));
        }

        ItemIndex {
            note_id: format!("note_{}", uuid::Uuid::new_v4()),
            title,
            folder_id: parent_dir(relative).and_then(|p| self.folder_ids.get(p).cloned()),
            locator: relative.to_string(),
            aliases,
        }
    }

    /// Turn `![[a pic.png]]` into `![a pic.png](/a%20pic.png)`, and
    /// `[[a plan.pdf|the plan]]` into `[the plan](/a%20plan.pdf)`, so the rest
    /// of the pipeline sees ordinary markdown. The path starts at the vault's
    /// root, so it names this file from any folder.
    ///
    /// Only what resolves to a real *file* is converted. A link to another
    /// note is left for the wikilink pass, and so is an embed of one
    /// (`![[Some note]]`), which that pass degrades to a plain link —
    /// Mindstream has no transclusion, and a link to the same note is the
    /// closest thing that still works.
    ///
    /// Obsidian allows a display option after a pipe (`![[img.png|300]]`),
    /// which is a width in an embed and the text of a link.
    fn expand_file_links(&self, note_relative: &str, body: &str) -> String {
        let base_dir = parent_dir(note_relative).unwrap_or("");
        links::rewrite_outside_code(body, |plain| {
            self.expand_file_links_in_prose(base_dir, plain)
        })
    }

    fn expand_file_links_in_prose(&self, base_dir: &str, body: &str) -> String {
        let mut out = String::with_capacity(body.len());
        let mut rest = body;
        while let Some(at) = rest.find("[[") {
            let is_embed = rest[..at].ends_with('!');
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            let Some(length) = links::wikilink_length(rest) else {
                if !rest.contains("]]") {
                    break;
                }
                out.push_str("[[");
                rest = &rest[2..];
                continue;
            };
            let (link, after) = rest.split_at(length);
            let (target, alias) = links::split_wikilink_alias(&link[2..length - 2]);
            // `[[Plan]]` is a note even next to a file called `Plan`.
            let path = ((is_embed || target.contains('.')) && !links::is_external(target))
                .then(|| self.resolve_file_link(base_dir, target))
                .flatten();
            match path {
                Some(path) => out.push_str(&format!(
                    "[{}](/{})",
                    links::escape_link_text(alias.filter(|_| !is_embed).unwrap_or(target))
                        .replace('`', "\\`"),
                    links::encode_path(&path)
                )),
                None => out.push_str(link),
            }
            rest = after;
        }
        out.push_str(rest);
        out
    }

    fn resolve_file_link(&self, base_dir: &str, target: &str) -> Option<String> {
        // Obsidian takes the name as it is written, and `![[a.pdf#page=2]]`
        // shows a page of the file.
        let path = target.split('#').next().unwrap_or_default();
        [
            target.to_string(),
            links::percent_decode(target),
            path.to_string(),
            links::percent_decode(path),
        ]
        .iter()
        .find_map(|path| self.resolve_vault_file(base_dir, path))
    }

    /// The file `path` names, unless that is a note.
    fn resolve_vault_file(&self, base_dir: &str, path: &str) -> Option<String> {
        if path.is_empty() || mime::is_markdown(path) {
            return None;
        }
        let dirs = if path.starts_with('/') {
            ["", base_dir]
        } else {
            [base_dir, ""]
        };
        dirs.into_iter()
            .filter_map(|dir| links::rebase(dir, path))
            .find_map(|candidate| self.existing_file(candidate))
            .or_else(|| self.attachment_by_name(path))
    }

    /// The file at `path`, in whichever Unicode form it is stored.
    fn existing_file(&self, path: String) -> Option<String> {
        if self.files.is_file(&path) {
            return Some(path);
        }
        let composed = nfc(&path);
        self.decomposed_paths
            .get(composed.as_ref())
            .cloned()
            .or_else(|| match composed {
                Cow::Owned(path) => self.files.is_file(&path).then_some(path),
                Cow::Borrowed(_) => None,
            })
    }

    /// Obsidian's name-based attachment lookup. Returns `None` for every other
    /// flavour, which keeps GFM's path resolution strict.
    fn attachment_by_name(&self, target: &str) -> Option<String> {
        if self.flavour != Flavour::Obsidian {
            return None;
        }
        self.attachments_by_name.get(&name_key(target)).cloned()
    }

    /// Find every link in the body that points at a real non-markdown file
    /// inside the vault.
    ///
    /// Links to files we can't find are left alone rather than guessed at —
    /// an external URL and a broken relative path both end up untouched,
    /// which is the honest rendering of each.
    fn collect_attachments(&self, note_relative: &str, body: &str) -> Vec<AttachmentRef> {
        let base_dir = parent_dir(note_relative).unwrap_or("");
        let mut seen: Vec<AttachmentRef> = Vec::new();
        for link in links::inline_links(body) {
            if links::is_external(link.target) || seen.iter().any(|a| a.placeholder == link.target)
            {
                continue;
            }
            let resolved = links::target_spellings(link.target)
                .iter()
                .find_map(|path| self.resolve_vault_file(base_dir, path));
            let Some(resolved) = resolved else {
                continue;
            };
            seen.push(AttachmentRef {
                mime_type: mime::from_path(&resolved).to_string(),
                locator: resolved,
                placeholder: link.target.to_string(),
            });
        }
        seen
    }
}

fn is_skipped_dir(name: &str) -> bool {
    name.starts_with('.') && name != "." || SKIPPED_DIRS.contains(&name)
}

fn parent_dir(relative: &str) -> Option<&str> {
    relative.rfind('/').map(|idx| &relative[..idx])
}

fn file_name(relative: &str) -> String {
    relative.rsplit('/').next().unwrap_or(relative).to_string()
}

/// What a file is looked up by when only its name is known.
fn name_key(path: &str) -> String {
    nfc(&file_name(path)).to_lowercase()
}

fn file_stem(relative: &str) -> String {
    let name = file_name(relative);
    match name.rfind('.') {
        Some(idx) if idx > 0 => name[..idx].to_string(),
        _ => name,
    }
}

fn strip_extension(relative: &str) -> String {
    match relative.rfind('.') {
        Some(idx) if idx > relative.rfind('/').map(|s| s + 1).unwrap_or(0) => {
            relative[..idx].to_string()
        }
        _ => relative.to_string(),
    }
}

/// Coerce the date formats vaults write into the RFC 3339 the notes table
/// stores. Anything unrecognised yields `None`, so the note falls back to the
/// file's own timestamps rather than to a wrong date.
pub fn normalize_timestamp(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(raw) {
        return Some(parsed.with_timezone(&chrono::Utc).to_rfc3339());
    }
    for format in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y/%m/%d %H:%M:%S",
    ] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(raw, format) {
            return Some(naive.and_utc().to_rfc3339());
        }
    }
    for format in ["%Y-%m-%d", "%Y/%m/%d", "%d.%m.%Y"] {
        if let Ok(date) = chrono::NaiveDate::parse_from_str(raw, format) {
            return Some(date.and_hms_opt(0, 0, 0)?.and_utc().to_rfc3339());
        }
    }
    None
}
