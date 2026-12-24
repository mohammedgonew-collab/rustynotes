//! Text search: an in-memory index per open document, and a folder sweep.
//!
//! The index is built from [`crate::pdf::text::extract_page_chars`], which returns
//! every character of a page with its box in displayed page space. A page's
//! characters are joined into one string with a single space wherever a word or a
//! line ends, so a query written with ordinary spaces also matches text that the
//! PDF broke across a line. A second, folded copy of the same string is what
//! matching runs on: case, Arabic letter variants, Arabic marks and tatweel, and
//! Latin ligatures are folded away there, while the original string keeps the
//! document's own case and spelling for snippets and hit rectangles.
//!
//! The index is per page and built on demand, so a query that hits on page one
//! does not pay for the rest of the handout, and a second query on the same pages
//! extracts nothing. Pages are dropped with the document.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::model::{BBox, Note, NoteId, NoteKind};
use crate::pdf::text::{extract_page_chars, CharCell, TextError};
use crate::pdf::{Document, PdfError};

/// Characters of context kept on each side of a match inside a snippet.
const SNIPPET_CONTEXT_CHARS: usize = 48;

/// Longest snippet produced, in characters, before it is trimmed around the match.
const SNIPPET_MAX_CHARS: usize = 160;

/// `cell_of_char` marker for a character that is a separator, not text on the page.
const SEPARATOR_CELL: usize = usize::MAX;

/// Deepest folder nesting [`search_folder`] will walk.
const MAX_FOLDER_DEPTH: usize = 8;

/// What a hit matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HitKind {
    /// The page's own text layer.
    Text,
    /// A note attached to the page.
    Note,
}

/// Which set a result covers, so the surface never shows a document search as if it
/// had covered the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchScope {
    Document,
    Library,
}

/// One match for a query.
///
/// `bbox` is the union of `rects`, in PDF points on the page as displayed (origin
/// bottom-left, rotation applied), the same space as [`crate::model::Anchor::bbox`].
/// `rects` is one box per line the match covers, so a phrase broken across a line
/// highlights as two boxes rather than one box spanning both margins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    pub page_index: usize,
    /// Index of the first matched word among all words on the page.
    pub word_index: usize,
    pub line_index: usize,
    pub bbox: BBox,
    pub rects: Vec<BBox>,
    /// The matched words plus a little context, in the document's own case.
    pub snippet: String,
    /// The matched text exactly as the page holds it, case included.
    pub text: String,
    /// First character of the match, counted in the page's joined text.
    pub start: usize,
    /// One past the last character of the match.
    pub end: usize,
    /// Whether the page's text or a note matched.
    pub kind: HitKind,
    /// The file this hit is in, so a result row can open it. Filled by both scopes.
    pub file_path: Option<String>,
    pub file_name: Option<String>,
    /// Set on note hits: which note, what kind of note, and its tag.
    pub note_id: Option<NoteId>,
    pub note_kind: Option<NoteKind>,
    pub tag: Option<String>,
}

/// Everything one query found in one document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchReport {
    pub query: String,
    pub hits: Vec<Hit>,
    /// How many matches the document holds, even when `hits` is capped.
    pub total_matches: usize,
    pub pages_with_matches: usize,
    pub pages_searched: usize,
    /// True when `hits` holds fewer matches than `total_matches`.
    pub truncated: bool,
    pub case_sensitive: bool,
    /// Which set this covers.
    pub scope: SearchScope,
    /// Pages of the document with no text layer at all: a scan, not a miss.
    pub pages_without_text: usize,
    /// Notes whose text was looked at.
    pub notes_searched: usize,
    pub elapsed_ms: u64,
}

/// One file's line in a folder sweep.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryFile {
    pub path: String,
    pub name: String,
    pub page_count: usize,
    pub match_count: usize,
    pub pages_with_matches: usize,
    /// Up to `hit_limit` of this file's hits, in page order, so a result list can
    /// show every hit and open the file at the one clicked.
    pub hits: Vec<Hit>,
    /// Page of the first hit in this file, if it has any.
    pub first_page: Option<usize>,
    pub first_snippet: Option<String>,
}

/// A file the sweep could not read, with the reason.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryFailure {
    pub path: String,
    pub name: String,
    pub error: String,
}

/// The result of searching every PDF in a folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryReport {
    pub folder: String,
    pub query: String,
    pub files_scanned: usize,
    pub files_with_matches: usize,
    pub total_matches: usize,
    /// Files holding the query, most matches first.
    pub matches: Vec<LibraryFile>,
    pub failures: Vec<LibraryFailure>,
    /// PDFs left unread because `max_files` was reached.
    pub skipped_files: usize,
    /// True when a per-file hit list or the file list was cut short.
    pub truncated: bool,
    /// Which set this covers: always [`SearchScope::Library`].
    pub scope: SearchScope,
    /// Echo of the caller's own token, so a stale result set can be dropped.
    pub request_id: String,
    pub elapsed_ms: u64,
}

/// Knobs for a folder sweep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryOptions {
    pub case_sensitive: bool,
    /// Walk sub-folders too. Off by default: a library folder is flat.
    pub recursive: bool,
    /// Stop after this many PDFs. `0` means every file.
    pub max_files: usize,
    /// Hits kept per file. `0` keeps none, only the counts.
    pub hit_limit: usize,
    /// Echoed back in the report; the surface uses it to drop stale results.
    pub request_id: String,
}

impl Default for LibraryOptions {
    fn default() -> Self {
        Self {
            case_sensitive: false,
            recursive: false,
            max_files: 0,
            hit_limit: 50,
            request_id: String::new(),
        }
    }
}

/// Everything that can go wrong in this module.
#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("pdf error: {0}")]
    Pdf(#[from] PdfError),
    #[error("text error: {0}")]
    Text(#[from] TextError),
    #[error("the search index lock was lost")]
    IndexPoisoned,
    #[error("page index {0} out of range")]
    PageOutOfRange(usize),
    #[error("query has nothing searchable in it")]
    EmptyQuery,
    #[error("could not read folder {path}: {message}")]
    Folder { path: String, message: String },
}

// ---------------------------------------------------------------------------
// Folding
// ---------------------------------------------------------------------------

/// Characters that carry no glyph and must never break a match: bidi controls,
/// zero-width marks, the soft hyphen and the byte-order mark.
fn is_invisible(ch: char) -> bool {
    matches!(
        ch as u32,
        0x00AD | 0x061C | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x2069 | 0xFEFF
    )
}

/// Arabic tatweel and marks. A reader searching for a word does not type them, and
/// extraction keeps them, so they are dropped from the search key.
fn is_arabic_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0610..=0x061A | 0x0640 | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06ED | 0x08D3..=0x08FF
    )
}

/// Appends the search form of one character: folded case, one Arabic spelling per
/// letter, Latin ligatures expanded, invisible characters dropped.
fn push_fold(out: &mut String, ch: char) {
    if is_invisible(ch) || is_arabic_mark(ch) {
        return;
    }
    match ch {
        // Alef with hamza above, below, madda, and alef wasla all search as bare alef.
        '\u{0622}' | '\u{0623}' | '\u{0625}' | '\u{0671}' => out.push('\u{0627}'),
        // Alef maksura searches as yaa, taa marbuta as haa.
        '\u{0649}' => out.push('\u{064A}'),
        '\u{0629}' => out.push('\u{0647}'),
        // Latin ligatures that PDF fonts emit as one glyph.
        '\u{FB00}' => out.push_str("ff"),
        '\u{FB01}' => out.push_str("fi"),
        '\u{FB02}' => out.push_str("fl"),
        '\u{FB03}' => out.push_str("ffi"),
        '\u{FB04}' => out.push_str("ffl"),
        '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
        other => out.extend(other.to_lowercase()),
    }
}

/// Turns a query into the needle to search for, or `None` when it holds nothing.
///
/// Whitespace runs collapse to one space, so a query typed with a line break in it
/// matches a page where the words sit on one line, and the other way round.
fn query_needle(query: &str, case_sensitive: bool) -> Option<String> {
    let mut out = String::with_capacity(query.len());
    let mut pending_space = false;
    for ch in query.chars() {
        if ch.is_whitespace() || is_invisible(ch) {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        if case_sensitive {
            out.push(ch);
        } else {
            push_fold(&mut out, ch);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The same string with invisible characters removed, for display in a snippet.
fn strip_invisible(text: &str) -> String {
    text.chars().filter(|&ch| !is_invisible(ch)).collect()
}

// ---------------------------------------------------------------------------
// Page index
// ---------------------------------------------------------------------------

/// One page, indexed.
#[derive(Debug)]
struct PageIndex {
    page_index: usize,
    /// The page's text in reading order, original case, one space between words and
    /// across line breaks.
    plain: String,
    /// The search key: `plain` with every character folded. Not the same length in
    /// bytes, which is what `fold_starts` is for.
    fold: String,
    /// Byte offset in `plain` where each character starts.
    char_starts: Vec<usize>,
    /// Byte offset in `fold` where each character of `plain` starts.
    fold_starts: Vec<usize>,
    /// Index into `cells` for each character of `plain`, or [`SEPARATOR_CELL`].
    cell_of_char: Vec<usize>,
    cells: Vec<CharCell>,
}

impl PageIndex {
    fn build(page_index: usize, cells_in: Vec<CharCell>) -> Self {
        let capacity = cells_in.len() + 1;
        let mut plain = String::with_capacity(capacity);
        let mut fold = String::with_capacity(capacity);
        let mut char_starts = Vec::with_capacity(capacity);
        let mut fold_starts = Vec::with_capacity(capacity);
        let mut cell_of_char = Vec::with_capacity(capacity);
        let mut cells = Vec::with_capacity(cells_in.len());
        let mut last_word: Option<usize> = None;

        for cell in cells_in {
            if last_word != Some(cell.word_index) {
                if !plain.is_empty() {
                    char_starts.push(plain.len());
                    fold_starts.push(fold.len());
                    cell_of_char.push(SEPARATOR_CELL);
                    plain.push(' ');
                    fold.push(' ');
                }
                last_word = Some(cell.word_index);
            }
            char_starts.push(plain.len());
            fold_starts.push(fold.len());
            cell_of_char.push(cells.len());
            plain.push(cell.ch);
            push_fold(&mut fold, cell.ch);
            cells.push(cell);
        }

        Self {
            page_index,
            plain,
            fold,
            char_starts,
            fold_starts,
            cell_of_char,
            cells,
        }
    }

    fn char_at(&self, index: usize) -> Option<char> {
        let start = *self.char_starts.get(index)?;
        self.plain[start..].chars().next()
    }

    /// Maps a matched byte range of `offsets`' string to the characters of `plain`.
    fn chars_for(offsets: &[usize], start: usize, end: usize) -> (usize, usize) {
        let first = offsets.partition_point(|&offset| offset <= start).saturating_sub(1);
        let last = offsets.partition_point(|&offset| offset < end);
        (first, last.max(first + 1).min(offsets.len()))
    }

    /// Builds a hit from a character range, or `None` when the range holds no text.
    fn hit_for(&self, first: usize, last: usize) -> Option<Hit> {
        let mut rects: Vec<BBox> = Vec::new();
        let mut line_index: Option<usize> = None;
        let mut word_index: Option<usize> = None;
        let mut rect_line: Option<usize> = None;

        for char_index in first..last {
            let cell_index = *self.cell_of_char.get(char_index)?;
            if cell_index == SEPARATOR_CELL {
                continue;
            }
            let cell = self.cells.get(cell_index)?;
            if word_index.is_none() {
                word_index = Some(cell.word_index);
                line_index = Some(cell.line_index);
            }
            // One box per line the match touches, so a phrase broken over a line
            // break highlights as two boxes instead of one box across the margin.
            match rects.last_mut() {
                Some(current) if rect_line == Some(cell.line_index) => {
                    current.x0 = current.x0.min(cell.bbox.x0);
                    current.y0 = current.y0.min(cell.bbox.y0);
                    current.x1 = current.x1.max(cell.bbox.x1);
                    current.y1 = current.y1.max(cell.bbox.y1);
                }
                _ => {
                    rects.push(cell.bbox);
                    rect_line = Some(cell.line_index);
                }
            }
        }

        let bbox = rects
            .iter()
            .copied()
            .reduce(|left, right| BBox {
                x0: left.x0.min(right.x0),
                y0: left.y0.min(right.y0),
                x1: left.x1.max(right.x1),
                y1: left.y1.max(right.y1),
            })?;

        Some(Hit {
            kind: HitKind::Text,
            file_path: None,
            file_name: None,
            note_id: None,
            note_kind: None,
            tag: None,
            page_index: self.page_index,
            word_index: word_index?,
            line_index: line_index?,
            bbox,
            rects,
            snippet: self.snippet(first, last),
            text: strip_invisible(&self.plain[self.byte_of(first)..self.byte_of(last)]),
            start: first,
            end: last,
        })
    }

    fn byte_of(&self, char_index: usize) -> usize {
        self.char_starts
            .get(char_index)
            .copied()
            .unwrap_or(self.plain.len())
    }

    /// The match with a little context on each side, whole words only, clipped to
    /// [`SNIPPET_MAX_CHARS`] and marked with an ellipsis where it was cut.
    fn snippet(&self, first: usize, last: usize) -> String {
        let char_count = self.char_starts.len();
        let mut start = first.saturating_sub(SNIPPET_CONTEXT_CHARS);
        let mut end = last.saturating_add(SNIPPET_CONTEXT_CHARS).min(char_count);

        while start > 0 && self.char_at(start - 1) != Some(' ') {
            start -= 1;
        }
        while end < char_count && self.char_at(end - 1) != Some(' ') {
            end += 1;
        }

        if end.saturating_sub(start) > SNIPPET_MAX_CHARS {
            start = first.saturating_sub(SNIPPET_MAX_CHARS / 3);
            end = start.saturating_add(SNIPPET_MAX_CHARS).min(char_count);
        }

        let mut snippet = String::new();
        if start > 0 {
            snippet.push('…');
        }
        snippet.push_str(&strip_invisible(
            &self.plain[self.byte_of(start)..self.byte_of(end)],
        ));
        if end < char_count {
            snippet.push('…');
        }
        snippet.trim().to_owned()
    }
}

// ---------------------------------------------------------------------------
// Document index
// ---------------------------------------------------------------------------

/// Per-page search indexes, kept for the life of one open document.
///
/// [`Mutex`] so a `Session` holding this stays `Sync`, [`Arc`] so a search never
/// copies a page. Pages are built on first use, in the order they are asked for.
#[derive(Debug)]
pub struct SearchIndex {
    pages: Mutex<Vec<Option<Arc<PageIndex>>>>,
}

impl SearchIndex {
    /// An empty index sized for `page_count` pages.
    #[must_use]
    pub fn new(page_count: usize) -> Self {
        Self {
            pages: Mutex::new(vec![None; page_count]),
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, Vec<Option<Arc<PageIndex>>>>, SearchError> {
        self.pages.lock().map_err(|_| SearchError::IndexPoisoned)
    }

    /// How many pages have been indexed so far.
    ///
    /// # Errors
    ///
    /// Returns [`SearchError::IndexPoisoned`] if the lock was lost.
    pub fn indexed_pages(&self) -> Result<usize, SearchError> {
        Ok(self.lock()?.iter().filter(|page| page.is_some()).count())
    }

    /// Drops every indexed page, for when the document behind it changed.
    ///
    /// # Errors
    ///
    /// Returns [`SearchError::IndexPoisoned`] if the lock was lost.
    pub fn clear(&self) -> Result<(), SearchError> {
        let mut pages = self.lock()?;
        for page in pages.iter_mut() {
            *page = None;
        }
        Ok(())
    }

    /// Returns the index of `page_index`, building it on first use.
    ///
    /// # Errors
    ///
    /// Returns [`SearchError::PageOutOfRange`] past the last page, or the extraction
    /// error when the page's text cannot be read.
    fn page(&self, doc: &Document, page_index: usize) -> Result<Arc<PageIndex>, SearchError> {
        if let Some(cached) = self.lock()?.get(page_index).and_then(Option::clone) {
            return Ok(cached);
        }
        if page_index >= doc.page_count() {
            return Err(SearchError::PageOutOfRange(page_index));
        }

        // Extract outside the lock: this is the slow part and it must not block
        // another thread reading a page that is already indexed.
        let chars = extract_page_chars(doc.pdfium_document(), page_index)?;
        let built = Arc::new(PageIndex::build(page_index, chars.chars));

        let mut pages = self.lock()?;
        let slot = pages
            .get_mut(page_index)
            .ok_or(SearchError::PageOutOfRange(page_index))?;
        Ok(Arc::clone(slot.insert(built)))
    }
}

/// What one pass over a document produced.
struct Walk {
    hits: Vec<Hit>,
    total: usize,
    pages_matched: Vec<usize>,
    pages_searched: usize,
}

/// Walks every page in order, counting matches and keeping up to `limit` of them.
///
/// With `count_all` false the walk stops as soon as `limit` hits are in hand, which
/// is what an interactive search wants; with it true every page is read, which is
/// what a result count needs.
fn walk(
    doc: &Document,
    index: &SearchIndex,
    needle: &str,
    case_sensitive: bool,
    limit: usize,
    count_all: bool,
) -> Result<Walk, SearchError> {
    let mut result = Walk {
        hits: Vec::new(),
        total: 0,
        pages_matched: Vec::new(),
        pages_searched: 0,
    };
    if needle.is_empty() || doc.page_count() == 0 {
        return Ok(result);
    }

    for page_index in 0..doc.page_count() {
        if !count_all && result.hits.len() >= limit {
            break;
        }
        let page = index.page(doc, page_index)?;
        result.pages_searched += 1;

        let (haystack, offsets) = if case_sensitive {
            (page.plain.as_str(), page.char_starts.as_slice())
        } else {
            (page.fold.as_str(), page.fold_starts.as_slice())
        };

        let mut from = 0usize;
        let mut page_matches = 0usize;
        while from < haystack.len() {
            let Some(found) = haystack[from..].find(needle) else {
                break;
            };
            let start = from + found;
            let end = start + needle.len();
            page_matches += 1;
            result.total += 1;
            if result.hits.len() < limit {
                let (first, last) = PageIndex::chars_for(offsets, start, end);
                if let Some(hit) = page.hit_for(first, last) {
                    result.hits.push(hit);
                }
            } else if !count_all {
                break;
            }
            from = end.max(start + 1);
        }
        if page_matches > 0 {
            result.pages_matched.push(page_index);
        }
    }

    Ok(result)
}

/// Every match of `query` in `doc`, up to `limit`, in page order.
///
/// Stops reading pages once `limit` matches are found, so a query that hits on page
/// one costs one page of extraction.
///
/// # Errors
///
/// Returns [`SearchError::Pdf`] or [`SearchError::Text`] when a page cannot be read,
/// and [`SearchError::IndexPoisoned`] if the index lock was lost.
pub fn search_document(
    doc: &Document,
    index: &SearchIndex,
    query: &str,
    limit: usize,
) -> Result<Vec<Hit>, SearchError> {
    let Some(needle) = query_needle(query, false) else {
        return Ok(Vec::new());
    };
    if limit == 0 {
        return Ok(Vec::new());
    }
    Ok(walk(doc, index, &needle, false, limit, false)?.hits)
}

/// Every match of `query` in `doc` up to `limit`, plus the true total.
///
/// # Errors
///
/// As [`search_document`].
pub fn search_report(
    doc: &Document,
    index: &SearchIndex,
    notes: &[Note],
    query: &str,
    limit: usize,
    case_sensitive: bool,
) -> Result<SearchReport, SearchError> {
    let started = Instant::now();
    let Some(needle) = query_needle(query, case_sensitive) else {
        return Err(SearchError::EmptyQuery);
    };

    let mut found = walk(doc, index, &needle, case_sensitive, limit, true)?;
    let (total, pages_with_matches) =
        merge_notes(&mut found, notes, &needle, limit, case_sensitive);

    let pages_without_text = (0..doc.page_count())
        .filter(|&page| {
            index
                .page(doc, page)
                .map(|indexed| indexed.plain.is_empty())
                .unwrap_or(false)
        })
        .count();

    Ok(SearchReport {
        query: query.to_owned(),
        truncated: found.hits.len() < total,
        hits: found.hits,
        total_matches: total,
        pages_with_matches,
        pages_searched: found.pages_searched,
        case_sensitive,
        scope: SearchScope::Document,
        pages_without_text,
        notes_searched: notes.len(),
        elapsed_ms: elapsed_ms(started.elapsed()),
    })
}

/// Folds note hits into a text walk and returns the combined totals.
///
/// One list, ordered the way a reader reads: by page, text before notes on the same
/// page, then by position. The surface never merges or re-sorts anything.
fn merge_notes(
    found: &mut Walk,
    notes: &[Note],
    needle: &str,
    limit: usize,
    case_sensitive: bool,
) -> (usize, usize) {
    let (note_hits, note_total, note_pages) = search_notes(notes, needle, limit, case_sensitive);

    found.hits.extend(note_hits);
    found.hits.sort_by(|left, right| {
        left.page_index
            .cmp(&right.page_index)
            .then(kind_rank(left.kind).cmp(&kind_rank(right.kind)))
            .then(left.start.cmp(&right.start))
    });
    let total = found.total + note_total;
    found.hits.truncate(limit);

    let mut pages = found.pages_matched.len();
    for page in &note_pages {
        if !found.pages_matched.contains(page) {
            pages += 1;
        }
    }
    (total, pages)
}

/// The notes attached to a file, read without creating a sidecar when there is none.
///
/// The sidecar is checked for before the file is hashed, so a handout nobody has
/// annotated costs one `stat` rather than a SHA-256 of every byte.
fn notes_beside(path: &Path) -> Vec<Note> {
    if !crate::store::has_sidecar(path) {
        return Vec::new();
    }
    let Some(hash) = file_hash(path) else {
        return Vec::new();
    };
    crate::store::notes_for_pdf_read_only(path, &hash)
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// SHA-256 of a file as lowercase hex: the identity the note store records.
fn file_hash(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let bytes = fs::read(path).ok()?;
    let digest = Sha256::digest(&bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    Some(hex)
}

fn kind_rank(kind: HitKind) -> u8 {
    match kind {
        HitKind::Text => 0,
        HitKind::Note => 1,
    }
}

/// Stamps the file a set of hits belongs to, so every row can open what it names.
pub fn stamp_file(hits: &mut [Hit], path: &Path) {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    for hit in hits {
        hit.file_path = Some(path.display().to_string());
        hit.file_name = file_name.clone();
    }
}

/// Matches inside the text of the notes attached to a document's pages.
///
/// A note hit carries the note's id, kind and tag, so clicking it selects the note and
/// not just the page, and the note's anchor box as its rectangle. Only the note's body
/// is searched; its tag is not.
pub fn search_notes(
    notes: &[Note],
    needle: &str,
    limit: usize,
    case_sensitive: bool,
) -> (Vec<Hit>, usize, Vec<usize>) {
    let mut hits = Vec::new();
    let mut total = 0usize;
    let mut pages: Vec<usize> = Vec::new();
    if needle.is_empty() {
        return (hits, total, pages);
    }

    for note in notes {
        let body = FoldedText::new(&note.body);
        let mut from = 0usize;
        loop {
            let haystack = body.haystack(case_sensitive);
            if from >= haystack.len() {
                break;
            }
            let Some(found) = haystack[from..].find(needle) else {
                break;
            };
            let start = from + found;
            let end = start + needle.len();
            total += 1;
            if !pages.contains(&note.anchor.page_index) {
                pages.push(note.anchor.page_index);
            }
            if hits.len() < limit {
                let (first, last) = FoldedText::chars_for(body.offsets(case_sensitive), start, end);
                hits.push(Hit {
                    kind: HitKind::Note,
                    file_path: None,
                    file_name: None,
                    note_id: Some(note.id),
                    note_kind: Some(note.kind),
                    tag: note.tag.clone(),
                    page_index: note.anchor.page_index,
                    word_index: note.anchor.word_index,
                    line_index: note.anchor.line_index,
                    bbox: note.anchor.bbox,
                    rects: vec![note.anchor.bbox],
                    snippet: body.snippet(first, last),
                    text: body.plain[body.byte_of(first)..body.byte_of(last)].to_owned(),
                    start: first,
                    end: last,
                });
            }
            from = end.max(start + 1);
        }
    }
    (hits, total, pages)
}

/// A short piece of text with the same two views the page index keeps: the text as it
/// was written, and a folded copy that matching runs on.
struct FoldedText {
    plain: String,
    fold: String,
    char_starts: Vec<usize>,
    fold_starts: Vec<usize>,
}

impl FoldedText {
    /// Collapses every whitespace run to one space, then folds.
    fn new(text: &str) -> Self {
        let mut plain = String::with_capacity(text.len());
        let mut fold = String::with_capacity(text.len());
        let mut char_starts = Vec::with_capacity(text.len());
        let mut fold_starts = Vec::with_capacity(text.len());
        let mut pending_space = false;

        for ch in text.chars() {
            if ch.is_whitespace() || is_invisible(ch) {
                pending_space = !plain.is_empty();
                continue;
            }
            if pending_space {
                char_starts.push(plain.len());
                fold_starts.push(fold.len());
                plain.push(' ');
                fold.push(' ');
                pending_space = false;
            }
            char_starts.push(plain.len());
            fold_starts.push(fold.len());
            plain.push(ch);
            push_fold(&mut fold, ch);
        }

        Self {
            plain,
            fold,
            char_starts,
            fold_starts,
        }
    }

    fn haystack(&self, case_sensitive: bool) -> &str {
        if case_sensitive {
            &self.plain
        } else {
            &self.fold
        }
    }

    fn offsets(&self, case_sensitive: bool) -> &[usize] {
        if case_sensitive {
            &self.char_starts
        } else {
            &self.fold_starts
        }
    }

    fn chars_for(offsets: &[usize], start: usize, end: usize) -> (usize, usize) {
        PageIndex::chars_for(offsets, start, end)
    }

    fn byte_of(&self, char_index: usize) -> usize {
        self.char_starts
            .get(char_index)
            .copied()
            .unwrap_or(self.plain.len())
    }

    fn char_at(&self, index: usize) -> Option<char> {
        let start = *self.char_starts.get(index)?;
        self.plain[start..].chars().next()
    }

    /// The same shape of snippet the page index produces.
    fn snippet(&self, first: usize, last: usize) -> String {
        let char_count = self.char_starts.len();
        let mut start = first.saturating_sub(SNIPPET_CONTEXT_CHARS);
        let mut end = last.saturating_add(SNIPPET_CONTEXT_CHARS).min(char_count);

        while start > 0 && self.char_at(start - 1) != Some(' ') {
            start -= 1;
        }
        while end < char_count && self.char_at(end - 1) != Some(' ') {
            end += 1;
        }
        if end.saturating_sub(start) > SNIPPET_MAX_CHARS {
            start = first.saturating_sub(SNIPPET_MAX_CHARS / 3);
            end = start.saturating_add(SNIPPET_MAX_CHARS).min(char_count);
        }

        let mut snippet = String::new();
        if start > 0 {
            snippet.push('…');
        }
        snippet.push_str(&self.plain[self.byte_of(start)..self.byte_of(end)]);
        if end < char_count {
            snippet.push('…');
        }
        snippet.trim().to_owned()
    }
}


fn elapsed_ms(elapsed: std::time::Duration) -> u64 {
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

// ---------------------------------------------------------------------------
// Folder sweep
// ---------------------------------------------------------------------------

/// Searches every PDF in `folder` for `query`.
///
/// Files are opened one at a time and dropped before the next one is read, so peak
/// memory is one document, not the folder. A file that cannot be opened is reported
/// in `failures` and the sweep carries on.
///
/// # Errors
///
/// Returns [`SearchError::EmptyQuery`] for a query with nothing in it, and
/// [`SearchError::Folder`] when the folder itself cannot be listed.
pub fn search_folder(
    folder: &Path,
    query: &str,
    options: &LibraryOptions,
) -> Result<LibraryReport, SearchError> {
    let started = Instant::now();
    let Some(needle) = query_needle(query, options.case_sensitive) else {
        return Err(SearchError::EmptyQuery);
    };

    let mut paths = Vec::new();
    collect_pdfs(folder, options.recursive, 0, &mut paths)?;
    paths.sort();

    let mut report = LibraryReport {
        folder: folder.display().to_string(),
        query: query.to_owned(),
        files_scanned: 0,
        files_with_matches: 0,
        total_matches: 0,
        matches: Vec::new(),
        failures: Vec::new(),
        skipped_files: 0,
        truncated: false,
        scope: SearchScope::Library,
        request_id: options.request_id.clone(),
        elapsed_ms: 0,
    };

    for path in paths {
        if options.max_files > 0 && report.files_scanned >= options.max_files {
            report.skipped_files += 1;
            continue;
        }
        report.files_scanned += 1;

        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();

        let doc = match Document::open(&path) {
            Ok(doc) => doc,
            Err(err) => {
                report.failures.push(LibraryFailure {
                    path: path.display().to_string(),
                    name,
                    error: err.to_string(),
                });
                continue;
            }
        };

        // Notes live in a sidecar beside the file. Reading one that exists is free;
        // reading a file that has none must not create one, so this asks first.
        let notes = notes_beside(&path);
        let index = SearchIndex::new(doc.page_count());
        match walk(&doc, &index, &needle, options.case_sensitive, options.hit_limit, true) {
            Ok(mut found) => {
                let (total, pages_with_matches) =
                    merge_notes(&mut found, &notes, &needle, options.hit_limit, options.case_sensitive);
                if total == 0 {
                    continue;
                }
                if found.hits.len() < total {
                    report.truncated = true;
                }
                let mut hits = found.hits;
                stamp_file(&mut hits, &path);
                let first = hits.first();
                report.matches.push(LibraryFile {
                    path: path.display().to_string(),
                    name,
                    page_count: doc.page_count(),
                    match_count: total,
                    pages_with_matches,
                    first_page: first.map(|hit| hit.page_index),
                    first_snippet: first.map(|hit| hit.snippet.clone()),
                    hits,
                });
                report.total_matches += total;
            }
            Err(err) => report.failures.push(LibraryFailure {
                path: path.display().to_string(),
                name,
                error: err.to_string(),
            }),
        }
    }

    if report.skipped_files > 0 {
        report.truncated = true;
    }
    report.files_with_matches = report.matches.len();
    report.matches.sort_by(|left, right| {
        right
            .match_count
            .cmp(&left.match_count)
            .then_with(|| left.name.cmp(&right.name))
    });
    report.elapsed_ms = elapsed_ms(started.elapsed());
    Ok(report)
}

/// Adds every `*.pdf` in `folder` to `out`, walking sub-folders when `recursive`.
fn collect_pdfs(
    folder: &Path,
    recursive: bool,
    depth: usize,
    out: &mut Vec<PathBuf>,
) -> Result<(), SearchError> {
    let entries = fs::read_dir(folder).map_err(|err| SearchError::Folder {
        path: folder.display().to_string(),
        message: err.to_string(),
    })?;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if recursive && depth < MAX_FOLDER_DEPTH {
                collect_pdfs(&path, recursive, depth + 1, out)?;
            }
            continue;
        }
        let is_pdf = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"));
        if is_pdf {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    use lopdf::{dictionary, Document as LopdfDocument, Object, Stream};

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const PAGE_WIDTH: i64 = 612;
    const PAGE_HEIGHT: i64 = 792;

    // ---- fixtures -------------------------------------------------------------

    /// Builds a PDF whose pages each hold one Helvetica content stream.
    fn build_pdf(pages: &[&str]) -> Result<Vec<u8>, std::io::Error> {
        let mut doc = LopdfDocument::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        });

        let mut kids = Vec::with_capacity(pages.len());
        for content in pages {
            let content_id = doc.add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Integer(PAGE_WIDTH),
                    Object::Integer(PAGE_HEIGHT),
                ],
                "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
                "Contents" => content_id,
            });
            kids.push(Object::Reference(page_id));
        }

        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => kids,
                "Count" => i64::try_from(pages.len()).unwrap_or(0),
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let mut bytes = Vec::new();
        doc.save_to(&mut bytes)?;
        Ok(bytes)
    }

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Result<Self, std::io::Error> {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!(
                "rustynotes_search_test_{}_{label}_{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&path)?;
            Ok(Self { path })
        }

        fn write(&self, name: &str, pages: &[&str]) -> Result<PathBuf, std::io::Error> {
            let path = self.path.join(name);
            fs::write(&path, build_pdf(pages)?)?;
            Ok(path)
        }

        fn dir(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn search(path: &Path, query: &str, limit: usize) -> Result<SearchReport, SearchError> {
        let doc = Document::open(path)?;
        let index = SearchIndex::new(doc.page_count());
        search_report(&doc, &index, &[], query, limit, false)
    }

    /// Two lines of text on one page: the phrase "beta gamma" is broken by the line
    /// break, which is the case a word-by-word search gets wrong.
    const BROKEN_LINE_PAGE: &str =
        "BT /F1 12 Tf 72 700 Td (Alpha beta) Tj 0 -24 Td (gamma delta) Tj ET\n";

    // ---- matching -------------------------------------------------------------

    #[test]
    fn finds_a_phrase_the_pdf_broke_across_a_line() -> TestResult {
        let dir = TestDir::new("linebreak")?;
        let path = dir.write("line.pdf", &[BROKEN_LINE_PAGE])?;

        let report = search(&path, "beta gamma", 10)?;
        assert_eq!(report.total_matches, 1, "phrase spanning a line break");

        let hit = &report.hits[0];
        assert_eq!(hit.page_index, 0);
        assert_eq!(hit.rects.len(), 2, "one box per line the match covers");
        assert!(
            hit.rects[0].y0 > hit.rects[1].y0,
            "the first line sits above the second"
        );
        assert!(hit.snippet.contains("beta"));
        assert!(hit.snippet.contains("gamma"));
        Ok(())
    }

    #[test]
    fn query_whitespace_matches_however_the_page_broke_it() -> TestResult {
        let dir = TestDir::new("query_space")?;
        let path = dir.write("line.pdf", &[BROKEN_LINE_PAGE])?;

        assert_eq!(search(&path, "beta   gamma", 10)?.total_matches, 1);
        assert_eq!(search(&path, "beta\tgamma", 10)?.total_matches, 1);
        assert_eq!(search(&path, "beta\ngamma", 10)?.total_matches, 1);
        assert_eq!(search(&path, "beta gamma", 10)?.total_matches, 1);
        Ok(())
    }

    #[test]
    fn matching_is_case_insensitive_and_finds_partial_words() -> TestResult {
        let dir = TestDir::new("case")?;
        let path = dir.write("case.pdf", &["BT /F1 12 Tf 72 700 Td (Insulin infusion) Tj ET\n"])?;

        assert_eq!(search(&path, "insulin", 10)?.total_matches, 1);
        assert_eq!(search(&path, "INSULIN", 10)?.total_matches, 1);
        assert_eq!(search(&path, "nsul", 10)?.total_matches, 1, "mid-word match");
        assert_eq!(search(&path, "insulin infusion", 10)?.total_matches, 1);
        assert_eq!(search(&path, "insulin glucagon", 10)?.total_matches, 0);
        Ok(())
    }

    #[test]
    fn case_sensitive_search_is_opt_in() -> TestResult {
        let dir = TestDir::new("case_sensitive")?;
        let path = dir.write("case.pdf", &["BT /F1 12 Tf 72 700 Td (Insulin insulin) Tj ET\n"])?;

        let doc = Document::open(&path)?;
        let index = SearchIndex::new(doc.page_count());

        let exact = search_report(&doc, &index, &[], "Insulin", 10, true)?;
        assert_eq!(exact.total_matches, 1);

        let wrong_case = search_report(&doc, &index, &[], "INSULIN", 10, true)?;
        assert_eq!(wrong_case.total_matches, 0);

        let folded = search_report(&doc, &index, &[], "INSULIN", 10, false)?;
        assert_eq!(folded.total_matches, 2);
        Ok(())
    }

    #[test]
    fn hundreds_of_matches_are_all_counted_and_capped_hits_report_truncation() -> TestResult {
        let dir = TestDir::new("many")?;
        // 300 occurrences across 10 lines of 30 words.
        let mut content = String::from("BT /F1 9 Tf 72 720 Td\n");
        for line in 0..10 {
            if line > 0 {
                content.push_str("0 -20 Td\n");
            }
            content.push('(');
            content.push_str(&vec!["needle"; 30].join(" "));
            content.push_str(") Tj\n");
        }
        content.push_str("ET\n");
        let path = dir.write("many.pdf", &[content.as_str()])?;

        let started = Instant::now();
        let report = search(&path, "needle", 50)?;
        let elapsed = started.elapsed();
        assert_eq!(report.total_matches, 300);
        assert_eq!(report.hits.len(), 50);
        assert!(report.truncated);
        assert_eq!(report.pages_with_matches, 1);
        eprintln!("300 matches: {elapsed:?}, {} hits returned", report.hits.len());

        let all = search(&path, "needle", 500)?;
        assert_eq!(all.hits.len(), 300);
        assert!(!all.truncated);
        Ok(())
    }

    #[test]
    fn hits_carry_a_snippet_and_boxes_inside_the_page() -> TestResult {
        let dir = TestDir::new("snippet")?;
        let path = dir.write("snippet.pdf", &[BROKEN_LINE_PAGE])?;

        let report = search(&path, "delta", 10)?;
        let hit = &report.hits[0];
        assert!(hit.snippet.contains("delta"), "snippet: {}", hit.snippet);
        assert!(hit.snippet.contains("gamma"), "snippet keeps context");
        assert!(hit.rects[0].x0 >= 0.0 && hit.rects[0].x1 <= PAGE_WIDTH as f32 + 1.0);
        assert!(hit.rects[0].y0 >= 0.0 && hit.rects[0].y1 <= PAGE_HEIGHT as f32 + 1.0);
        assert_eq!(hit.text, "delta");
        assert_eq!(hit.start + "delta".len(), hit.end);
        Ok(())
    }

    #[test]
    fn pages_are_searched_in_order_and_indexed_once() -> TestResult {
        let dir = TestDir::new("order")?;
        let path = dir.write(
            "order.pdf",
            &[
                "BT /F1 12 Tf 72 700 Td (first needle) Tj ET\n",
                "BT /F1 12 Tf 72 700 Td (second needle needle) Tj ET\n",
            ],
        )?;

        let doc = Document::open(&path)?;
        let index = SearchIndex::new(doc.page_count());
        let report = search_report(&doc, &index, &[], "needle", 10, false)?;
        assert_eq!(report.total_matches, 3);
        assert_eq!(report.hits[0].page_index, 0);
        assert_eq!(report.hits[1].page_index, 1);
        assert_eq!(index.indexed_pages()?, 2);

        // A second query over the same pages extracts nothing.
        let again = search_report(&doc, &index, &[], "needle", 10, false)?;
        assert_eq!(again.total_matches, 3);
        assert_eq!(index.indexed_pages()?, 2);

        index.clear()?;
        assert_eq!(index.indexed_pages()?, 0);
        Ok(())
    }

    #[test]
    fn empty_query_and_zero_limit_are_handled() -> TestResult {
        let dir = TestDir::new("empty")?;
        let path = dir.write("empty.pdf", &[BROKEN_LINE_PAGE])?;
        let doc = Document::open(&path)?;
        let index = SearchIndex::new(doc.page_count());

        assert!(matches!(
            search_report(&doc, &index, &[], "   ", 10, false),
            Err(SearchError::EmptyQuery)
        ));
        assert!(search_document(&doc, &index, "beta", 0)?.is_empty());
        Ok(())
    }

    // ---- folding, without PDFium ---------------------------------------------

    fn folded(text: &str) -> String {
        let mut out = String::new();
        for ch in text.chars() {
            push_fold(&mut out, ch);
        }
        out
    }

    #[test]
    fn folding_drops_arabic_marks_and_tatweel() {
        // "مـحـاضـرة" with tatweel, and the same word with a fatha on the haa.
        assert_eq!(folded("مـحـاضـرة"), folded("محاضرة"));
        assert_eq!(folded("مُحَاضَرَة"), folded("محاضرة"));
    }

    #[test]
    fn folding_maps_arabic_letter_variants() {
        assert_eq!(folded("أ"), folded("ا"));
        assert_eq!(folded("إ"), folded("ا"));
        assert_eq!(folded("آ"), folded("ا"));
        assert_eq!(folded("مستشفى"), folded("مستشفي"));
        assert_eq!(folded("كلية"), folded("كليه"));
    }

    #[test]
    fn folding_drops_bidi_controls_and_expands_latin_ligatures() {
        assert_eq!(folded("\u{202b}بتاع\u{202c}"), "بتاع");
        assert_eq!(folded("ﬁbrosis"), "fibrosis");
        assert_eq!(folded("ﬂow"), "flow");
        assert_eq!(folded("Straße"), "straße");
    }

    #[test]
    fn query_needle_collapses_whitespace_and_keeps_case_when_asked() {
        assert_eq!(query_needle("  left   ventricular ", false).as_deref(), Some("left ventricular"));
        assert_eq!(query_needle("Left Ventricular", true).as_deref(), Some("Left Ventricular"));
        assert_eq!(query_needle("\u{202b}\u{202c}  ", false), None);
    }

    // ---- folder sweep ---------------------------------------------------------

    #[test]
    fn folder_sweep_reports_every_file_with_its_count() -> TestResult {
        let dir = TestDir::new("folder")?;
        dir.write("a.pdf", &["BT /F1 12 Tf 72 700 Td (needle needle) Tj ET\n"])?;
        dir.write("b.pdf", &["BT /F1 12 Tf 72 700 Td (haystack) Tj ET\n"])?;
        dir.write(
            "c.pdf",
            &[
                "BT /F1 12 Tf 72 700 Td (nothing here) Tj ET\n",
                "BT /F1 12 Tf 72 700 Td (one needle) Tj ET\n",
            ],
        )?;
        fs::write(dir.dir().join("notes.txt"), b"needle")?;

        let report = search_folder(dir.dir(), "needle", &LibraryOptions::default())?;
        assert_eq!(report.files_scanned, 3, "only PDFs are read");
        assert_eq!(report.files_with_matches, 2);
        assert_eq!(report.total_matches, 3);
        assert_eq!(report.matches[0].name, "a.pdf", "most matches first");
        assert_eq!(report.matches[0].match_count, 2);
        assert_eq!(report.matches[0].hits.len(), 2);
        assert!(report.matches[0].hits[0].bbox.x1 > report.matches[0].hits[0].bbox.x0);
        assert_eq!(report.matches[1].first_page, Some(1));
        assert_eq!(report.matches[1].hits[0].page_index, 1);
        assert!(report.failures.is_empty());

        let few_hits = search_folder(
            dir.dir(),
            "needle",
            &LibraryOptions {
                hit_limit: 1,
                ..LibraryOptions::default()
            },
        )?;
        assert_eq!(few_hits.matches[0].match_count, 2);
        assert_eq!(few_hits.matches[0].hits.len(), 1, "hit_limit caps the list, not the count");

        let capped = search_folder(
            dir.dir(),
            "needle",
            &LibraryOptions {
                max_files: 1,
                ..LibraryOptions::default()
            },
        )?;
        assert_eq!(capped.files_scanned, 1);
        assert_eq!(capped.skipped_files, 2);
        Ok(())
    }

    #[test]
    fn folder_sweep_rejects_an_empty_query() -> TestResult {
        let dir = TestDir::new("folder_empty")?;
        assert!(matches!(
            search_folder(dir.dir(), " ", &LibraryOptions::default()),
            Err(SearchError::EmptyQuery)
        ));
        Ok(())
    }

    // ---- notes and scopes -----------------------------------------------------

    fn note(id: NoteId, page: usize, body: &str) -> Note {
        Note {
            id,
            kind: NoteKind::Note,
            tag: Some("exam".to_owned()),
            body: body.to_owned(),
            anchor: crate::model::Anchor {
                file_hash: "hash".to_owned(),
                page_index: page,
                word_index: 0,
                line_index: 0,
                bbox: BBox {
                    x0: 72.0,
                    y0: 700.0,
                    x1: 120.0,
                    y1: 712.0,
                },
                word_text: String::new(),
                context_before: String::new(),
                context_after: String::new(),
            },
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn a_note_match_is_a_note_hit_with_its_id_kind_and_tag() -> TestResult {
        let dir = TestDir::new("notes")?;
        let path = dir.write("notes.pdf", &[BROKEN_LINE_PAGE])?;
        let doc = Document::open(&path)?;
        let index = SearchIndex::new(doc.page_count());
        let notes = vec![
            note(7, 0, "Diverticular disease is common in the sigmoid."),
            note(8, 0, "Nothing relevant here."),
        ];

        let report = search_report(&doc, &index, &notes, "diverticular", 10, false)?;
        assert_eq!(report.total_matches, 1);
        assert_eq!(report.notes_searched, 2);
        let hit = &report.hits[0];
        assert_eq!(hit.kind, HitKind::Note);
        assert_eq!(hit.note_id, Some(7));
        assert_eq!(hit.note_kind, Some(NoteKind::Note));
        assert_eq!(hit.tag.as_deref(), Some("exam"));
        assert_eq!(hit.page_index, 0);
        assert!(hit.snippet.contains("Diverticular"));
        Ok(())
    }

    #[test]
    fn text_and_note_hits_come_back_in_one_list_ordered_by_page() -> TestResult {
        let dir = TestDir::new("mixed")?;
        let path = dir.write(
            "mixed.pdf",
            &[
                "BT /F1 12 Tf 72 700 Td (alpha needle) Tj ET\n",
                "BT /F1 12 Tf 72 700 Td (beta) Tj ET\n",
            ],
        )?;
        let doc = Document::open(&path)?;
        let index = SearchIndex::new(doc.page_count());
        let notes = vec![note(3, 1, "needle on the second page")];

        let report = search_report(&doc, &index, &notes, "needle", 10, false)?;
        assert_eq!(report.total_matches, 2);
        assert_eq!(report.hits.len(), 2);
        assert_eq!(report.hits[0].kind, HitKind::Text);
        assert_eq!(report.hits[0].page_index, 0);
        assert_eq!(report.hits[1].kind, HitKind::Note);
        assert_eq!(report.hits[1].page_index, 1);
        assert_eq!(report.pages_with_matches, 2);
        assert_eq!(report.scope, SearchScope::Document);
        Ok(())
    }

    #[test]
    fn a_hit_carries_the_file_it_belongs_to() -> TestResult {
        let dir = TestDir::new("identity")?;
        dir.write("one.pdf", &["BT /F1 12 Tf 72 700 Td (needle) Tj ET\n"])?;
        let report = search_folder(dir.dir(), "needle", &LibraryOptions::default())?;
        let hit = &report.matches[0].hits[0];
        assert!(hit.file_path.as_deref().unwrap_or_default().ends_with("one.pdf"));
        assert_eq!(hit.file_name.as_deref(), Some("one.pdf"));
        assert_eq!(hit.kind, HitKind::Text);
        assert_eq!(report.scope, SearchScope::Library);
        Ok(())
    }

    #[test]
    fn a_truncated_library_sweep_says_so_and_echoes_the_token() -> TestResult {
        let dir = TestDir::new("token")?;
        dir.write("many.pdf", &["BT /F1 12 Tf 72 700 Td (needle needle needle) Tj ET\n"])?;
        let report = search_folder(
            dir.dir(),
            "needle",
            &LibraryOptions {
                hit_limit: 1,
                request_id: "req-42".to_owned(),
                ..LibraryOptions::default()
            },
        )?;
        assert!(report.truncated);
        assert_eq!(report.request_id, "req-42");
        assert_eq!(report.total_matches, 3);
        assert_eq!(report.matches[0].hits.len(), 1);
        Ok(())
    }

    #[test]
    fn a_library_sweep_finds_note_hits_and_creates_no_sidecar() -> TestResult {
        let dir = TestDir::new("library_notes")?;
        let annotated = dir.write("annotated.pdf", &["BT /F1 12 Tf 72 700 Td (page body) Tj ET\n"])?;
        let plain = dir.write("plain.pdf", &["BT /F1 12 Tf 72 700 Td (page body) Tj ET\n"])?;

        let hash = file_hash(&annotated).ok_or("annotated.pdf has no hash")?;
        let note_id = {
            let (mut store, _warning) = crate::store::Store::open_for_pdf(&annotated, &hash)?;
            let mut written = note(0, 0, "Remember the sigmoid volvulus twist.");
            written.anchor.file_hash = hash.clone();
            store.insert(&written)?
        };

        let report = search_folder(dir.dir(), "volvulus", &LibraryOptions::default())?;
        assert_eq!(report.files_with_matches, 1, "only the annotated file matches");
        let hit = &report.matches[0].hits[0];
        assert_eq!(hit.kind, HitKind::Note);
        assert_eq!(hit.note_id, Some(note_id));
        assert_eq!(hit.file_name.as_deref(), Some("annotated.pdf"));
        assert_eq!(report.matches[0].match_count, 1);

        let plain_sidecar = crate::store::sidecar_path(&plain)?;
        assert!(
            !plain_sidecar.is_file(),
            "the sweep must not create a note database next to a file that has none"
        );
        Ok(())
    }

    // ---- real handouts --------------------------------------------------------

    fn handout_path() -> Option<PathBuf> {
        match env::var_os("PDF_TEXT_TEST_FILE") {
            Some(path) if !path.is_empty() => Some(PathBuf::from(path)),
            _ => {
                eprintln!("skipping: PDF_TEXT_TEST_FILE is unset");
                None
            }
        }
    }

    #[test]
    fn real_handout_search_finds_common_words() -> TestResult {
        let Some(path) = handout_path() else {
            return Ok(());
        };
        let doc = Document::open(&path)?;
        let index = SearchIndex::new(doc.page_count());

        let started = Instant::now();
        let first = search_report(&doc, &index, &[], "the", 20, false)?;
        eprintln!(
            "first query: {} ms, {} matches on {} pages, {} hits",
            first.elapsed_ms,
            first.total_matches,
            first.pages_with_matches,
            first.hits.len()
        );
        assert!(first.total_matches > 20, "a handout says 'the' many times");

        let warm = Instant::now();
        let again = search_report(&doc, &index, &[], "the", 20, false)?;
        eprintln!("second query: {:?}", warm.elapsed());
        assert_eq!(again.total_matches, first.total_matches);
        assert!(started.elapsed().as_secs() < 60);
        Ok(())
    }

    #[test]
    fn real_handout_arabic_words_are_found() -> TestResult {
        let Some(path) = handout_path() else {
            return Ok(());
        };
        let doc = Document::open(&path)?;
        let index = SearchIndex::new(doc.page_count());

        let report = search_report(&doc, &index, &[], "بتاع", 5, false)?;
        eprintln!("arabic: {} matches, first snippet {:?}", report.total_matches, report.hits.first().map(|hit| hit.snippet.clone()));
        assert!(report.total_matches > 0, "the handouts carry Arabic notes");
        Ok(())
    }
}
