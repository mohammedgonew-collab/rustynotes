//! UI-facing application session layer.
//!
//! Exposes every operation a frontend needs without depending on any UI
//! framework or Tauri types, so it compiles and can be tested standalone.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::export::{
    export_annotated_pdf_with_all_marks, ExportError, ExportReport, FullExportReport, PageMarkSet,
};
use crate::assemble::{self, Assembly};
use crate::doc::{self, RecentFile, RecentStore};
use crate::marks::{self, ImageMark, InkStroke, MarkId, RectMark, StrokeKind, TextBox};
use crate::model::{normalize_tag, Anchor, BBox, FileHash, Note, NoteId, NoteKind, PdfPoint};
use crate::pdf::drawing_move;
use crate::pdf::edit::{self, NudgeReport, DeleteMode, DeleteReport, EditReport, EditStyle, PageChar, RunTarget};
use crate::pdf::object_edit::{self, PageObject};
use crate::pdf::text::{extract_page_text, TextError};
use crate::pdf::{Document, PdfError, TileRect};
use crate::search::{self, Hit, SearchError, SearchIndex, SearchReport};
use crate::safety::{self, BackupError};
use crate::store::{HashWarning, Store, StoreError};

const MIN_RENDER_WIDTH_PX: u32 = 200;
const MAX_RENDER_WIDTH_PX: u32 = 4000;

/// Page dimensions in PDF user-space points, after page rotation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PageSize {
    pub index: usize,
    pub width: f32,
    pub height: f32,
}

/// A single extracted word on a page in reading order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub word_index: usize,
    pub line_index: usize,
    pub text: String,
    pub bbox: BBox,
}

/// Extracted words and metadata for one page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageWords {
    pub page_index: usize,
    pub has_text_layer: bool,
    pub width: f32,
    pub height: f32,
    pub words: Vec<Word>,
}

/// Input payload for creating a new note without store-assigned metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteDraft {
    pub page_index: usize,
    pub word_index: usize,
    pub line_index: usize,
    pub bbox: BBox,
    pub word_text: String,
    pub context_before: String,
    pub context_after: String,
    pub kind: NoteKind,
    pub tag: Option<String>,
    pub body: String,
}

/// One drawing move, as undo and redo need it: the move, not copies of the file.
#[derive(Debug, Clone)]
pub struct DrawingStep {
    page: usize,
    /// The drawing where the step last left it.
    at: drawing_move::Drawing,
    dx: f32,
    dy: f32,
    undone: bool,
}

/// Errors produced by [`Session`].
/// One region of a page, rendered and encoded on its own.
///
/// `x`, `y`, `width` and `height` are the place the tile was actually cut from, in
/// pixels of the page render, so the frontend can put it back exactly where it came
/// from even when the page edge clamped the request.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PageTile {
    /// Left edge of the tile, in pixels of the page render.
    pub x: u32,
    /// Top edge of the tile, in pixels of the page render.
    pub y: u32,
    /// Width of the tile in pixels, after clamping to the page.
    pub width: u32,
    /// Height of the tile in pixels, after clamping to the page.
    pub height: u32,
    /// The tile's own pixels, PNG-encoded.
    pub png: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("pdf error: {0}")]
    Pdf(#[from] PdfError),
    #[error("text error: {0}")]
    Text(#[from] TextError),
    #[error("store error: {0}")]
    Store(#[from] StoreError),
    #[error("export error: {0}")]
    Export(#[from] ExportError),
    #[error("page {0} out of range")]
    PageOutOfRange(usize),
    #[error("png encode error: {0}")]
    Png(String),
    #[error("mark {0} not found")]
    MarkNotFound(MarkId),
    #[error("doc error: {0}")]
    Doc(crate::doc::DocError),
    #[error("mark error: {0}")]
    Marks(#[from] crate::marks::MarksError),
    #[error("edit error: {0}")]
    Edit(#[from] crate::pdf::edit::EditError),
    #[error("{0}")]
    ObjectEdit(#[from] crate::pdf::object_edit::ObjectEditError),
    #[error(transparent)]
    Drawing(#[from] crate::pdf::drawing_move::DrawingError),
    #[error("could not write the document: {0}")]
    Io(#[from] std::io::Error),
    #[error("nothing was written: {0}")]
    Backup(#[from] BackupError),
    #[error("{0}")]
    Ocr(#[from] crate::ocr::OcrError),
    #[error("{0}")]
    OcrLayer(#[from] crate::pdf::ocr_layer::OcrLayerError),
    #[error("page range {0}-{1} is not inside this document, which has {2} pages")]
    PageRange(usize, usize, usize),
    #[error("a separate notes file needs a path")]
    NotesPathRequired,
    #[error("the notes file cannot be the PDF being written ({0})")]
    NotesPathSameAsPdf(String),
    #[error("the PDF was written to \"{0}\", but its notes file could not be written: {1}")]
    NotesWriteFailed(String, String),
    #[error("search error: {0}")]
    Search(#[from] SearchError),
    #[error("this document is a converted presentation; its pages can be read, marked and exported, but the deck itself is never changed")]
    ReadOnly,
}

impl From<crate::doc::DocError> for AppError {
    fn from(err: crate::doc::DocError) -> Self {
        match err {
            crate::doc::DocError::Pdf(inner) => Self::Pdf(inner),
            crate::doc::DocError::Text(inner) => Self::Text(inner),
            crate::doc::DocError::PageOutOfRange(page) => Self::PageOutOfRange(page),
            crate::doc::DocError::Png(message) => Self::Png(message),
            other => Self::Doc(other),
        }
    }
}

/// Counts the pages of a PDF on disk without opening it as the session document.
///
/// Used to expand a merged file into one plan entry per page before export.
pub fn count_pdf_pages(path: &Path) -> Result<usize, AppError> {
    let doc = Document::open(path)?;
    Ok(doc.page_count())
}


/// The text file that carries a document's notes.
///
/// This is the same text the range export writes beside a PDF, lifted out of the
/// session so the whole-document view can write it on its own and so the format
/// can be tested without opening a PDF.
///
/// The file names the handout, says which pages it covers and how many notes it
/// holds, then gives each note its page, kind, tag, anchored word and body, in
/// the order the store returns them. It ends on the last line of the last note,
/// not on a blank line.
#[must_use]
pub fn notes_text(
    name: &str,
    path: &str,
    page_count: usize,
    notes: &[Note],
    first_page: usize,
    last_page: usize,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Notes for {name}");
    let _ = writeln!(out, "{path}");
    let _ = writeln!(
        out,
        "pages {}-{} of {page_count}",
        first_page + 1,
        last_page + 1
    );
    let count = notes.len();
    let _ = writeln!(
        out,
        "{count} {}",
        if count == 1 { "note" } else { "notes" }
    );
    for note in notes {
        let _ = writeln!(out);
        let tag = note
            .tag
            .as_deref()
            .map_or_else(String::new, |tag| format!("  tag: {tag}"));
        let _ = writeln!(
            out,
            "page {}  {}{}",
            note.anchor.page_index + 1,
            note.kind.as_str(),
            tag
        );
        let _ = writeln!(out, "  word: {}", note.anchor.word_text);
        for line in note.body.lines() {
            let _ = writeln!(out, "  {}", line.trim_end());
        }
    }
    // The file ends on the last line of the last note, not on a blank one.
    while out.ends_with('\n') {
        out.pop();
    }
    out.push('\n');
    out
}

/// Render resolution used for OCR: 300 dpi is the point where tesseract's
/// English model stops improving on A4 text, and it keeps a full page under
/// 2500x3500 pixels, which recognises in about a second.
pub const DEFAULT_OCR_DPI: u32 = 300;

/// What a page looks like to the OCR feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageOcrState {
    /// The page has a real text layer; nothing to recognise.
    HasText,
    /// The page carries a layer this feature wrote.
    Recognised,
    /// The page is a picture with no usable text layer.
    NeedsOcr,
}

/// One page's state, for the UI to badge and to offer OCR on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageOcrStatus {
    /// Page index.
    pub page_index: usize,
    /// What the page is.
    pub state: PageOcrState,
    /// Characters the page's own text layer yields.
    pub text_chars: usize,
    /// Languages the layer was written with, when [`PageOcrState::Recognised`].
    pub languages: Option<String>,
    /// Words in the layer, when [`PageOcrState::Recognised`].
    pub words: Option<usize>,
}

/// Whether OCR can run at all on this machine, and with which languages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrReadiness {
    /// True when the engine library loaded. Cheap to compute: it loads the
    /// library and reads the data folder, and never renders or recognises.
    pub available: bool,
    /// File name of the engine that loaded, e.g. `tesseract55.dll`.
    pub engine: Option<String>,
    /// Folder the language files are read from, when the engine loaded.
    pub data_dir: Option<String>,
    /// One entry per shipped language.
    pub languages: Vec<OcrLanguageStatus>,
    /// Why OCR cannot run, or why a shipped language is unavailable.
    pub reason: Option<String>,
}

/// One shipped language's data file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrLanguageStatus {
    /// Tesseract code, `eng` or `ara`.
    pub code: String,
    /// File name it looks for.
    pub file: String,
    /// True when the file is in the data folder.
    pub present: bool,
}

/// The whole answer to "what is the OCR state of this document".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrStatus {
    /// Whether OCR can run, and with which languages.
    pub readiness: OcrReadiness,
    /// One entry per page, in page order.
    pub pages: Vec<PageOcrStatus>,
}

/// How one page's OCR run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OcrOutcome {
    /// Skipped: the page already extracts text.
    AlreadyHasText,
    /// Skipped: the page already carries a recognised layer.
    AlreadyRecognised,
    /// A layer was written.
    Recognised,
    /// The engine ran and found nothing worth keeping.
    NoWords,
    /// The run failed; `error` says why.
    Failed,
}

/// What one page's OCR run did, with the numbers that justify it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrPageReport {
    /// Page index.
    pub page_index: usize,
    /// Result of the run.
    pub outcome: OcrOutcome,
    /// Words written into the layer.
    pub words: usize,
    /// Mean confidence of those words, 0-100.
    pub mean_confidence: f32,
    /// Language list used, e.g. `eng+ara`.
    pub languages: String,
    /// Wall time of the run, in milliseconds.
    pub elapsed_ms: u64,
    /// Why the run failed, when it did.
    pub error: Option<String>,
}

/// What a document-wide OCR run did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrDocumentReport {
    /// One entry per page, in page order.
    pub pages: Vec<OcrPageReport>,
    /// Pages that gained a layer.
    pub recognised: usize,
    /// Pages skipped because they needed nothing.
    pub skipped: usize,
    /// Pages that failed.
    pub failed: usize,
    /// Wall time of the whole run, in milliseconds.
    pub elapsed_ms: u64,
}

/// An open PDF document paired with its SHA-256 hash, cached page sizes, and note store.
pub struct Session {
    /// The file the reader opened. Notes, marks, versions and the recent list are keyed
    /// to it, and it is never written when the pages came from a conversion.
    path: PathBuf,
    /// The PDF the pages are read from. The same file as `path` for a PDF; for a
    /// presentation it is the converted copy in the app's cache.
    render_path: PathBuf,
    /// True when `render_path` is a conversion rather than the file itself.
    converted: bool,
    file_hash: FileHash,
    doc: Document,
    store: Store,
    page_sizes: Vec<PageSize>,
    page_text_cache: doc::PageTextCache,
    search_index: SearchIndex,
    recent: Option<RecentStore>,
    /// Counts the writes that changed the file under the open document. It is part of
    /// the page URL, so the webview asks for a new render instead of reusing the picture
    /// it already holds.
    render_generation: u64,
}

/// Where an export puts the notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotesPlacement {
    /// Notes become annotations inside the exported PDF.
    Embedded,
    /// Notes go to a text file of their own. Ink, text boxes, covers and placed
    /// pictures still go into the PDF.
    Separate,
}

/// What writing a document's notes as a text file did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotesTextReport {
    /// The file that was written.
    pub path: String,
    /// Notes it holds.
    pub notes: usize,
    /// Pages the range covered.
    pub pages: usize,
    /// Its size on disk, in bytes.
    pub bytes: u64,
}

/// What an export of one page range did.
#[derive(Debug, Clone, Serialize)]
pub struct RangeExportReport {
    /// First page exported, zero-based.
    pub first_page: usize,
    /// Last page exported, zero-based and inclusive.
    pub last_page: usize,
    /// Pages in the exported file: `last_page - first_page + 1`.
    pub pages_written: usize,
    /// The file that was written.
    pub output: String,
    /// Its size on disk after the write, in bytes.
    pub output_bytes: u64,
    /// Notes whose page falls inside the range.
    pub notes_in_range: usize,
    /// Notes written into the PDF; 0 when they went to their own file.
    pub notes_embedded: usize,
    /// The notes file that was written, when the notes were separated.
    pub notes_file: Option<String>,
    /// Notes and marks written into the PDF.
    pub annotations_written: usize,
    /// Distinct output pages that received at least one mark.
    pub pages_touched: usize,
    /// Notes whose page the range left out.
    pub skipped_notes: usize,
    /// Ink strokes whose page the range left out.
    pub skipped_strokes: usize,
    /// Text boxes whose page the range left out.
    pub skipped_boxes: usize,
    /// Covers whose page the range left out.
    pub skipped_rects: usize,
    /// Placed pictures whose page the range left out.
    pub skipped_images: usize,
    /// Pictures that could not be written; the rest of the export still happened.
    pub image_failures: usize,
}

/// What accepting a hash warning did to the marks.
///
/// The warning means the file's bytes changed while its marks stayed filed under the
/// old hash. Accepting it moves them to the hash of the version now open, so the marks
/// are visible again in the same session and in every later one.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HashAcceptReport {
    /// Marks that moved to the file's current hash.
    pub moved: usize,
    /// The hashes those marks came from. Empty when there was nothing to move.
    pub from: Vec<FileHash>,
    /// Marks that were already filed under the current hash, which the moved ones
    /// join rather than replace. Non-zero when something was noted on the replaced
    /// file before the warning was accepted.
    pub already_here: usize,
    /// The hash the marks are now filed under.
    pub file_hash: FileHash,
}

/// One step of a plan: a delete or an edit, applied in the order given.
///
/// A delete and the write that follows it are one action to the user - a backspace
/// that joins two words removes one and rewrites the other - but as two calls they are
/// two writes, and a failure between them leaves the first one on disk with nothing in
/// its place. A plan is applied to a scratch copy and the file itself is replaced once,
/// at the end.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PlanStep {
    Delete {
        ranges: Vec<(usize, usize)>,
        #[serde(default)]
        close_gap: bool,
    },
    Edit {
        ranges: Vec<(usize, usize, String)>,
        #[serde(default)]
        style: EditStyle,
    },
}

/// What one step of a plan did, in the order the steps were given.
#[derive(Debug, Clone, Serialize)]
pub enum StepReport {
    Deleted(Vec<DeleteReport>),
    Edited(Vec<EditReport>),
}

impl Session {
    /// Reads and hashes the PDF at `path`, opens it via `PDFium`, caches all page sizes,
    /// and opens its sidecar SQLite database.
    pub fn open(path: &Path) -> Result<(Self, Option<HashWarning>), AppError> {
        Self::open_pair(path, path, false)
    }

    /// True when the pages come from a converted copy of another file.
    pub fn is_converted(&self) -> bool {
        self.converted
    }

    /// The PDF the pages are read from.
    pub fn render_path(&self) -> &Path {
        &self.render_path
    }

    /// Refuses a write to a document whose pages are a conversion.
    fn editable(&self) -> Result<(), AppError> {
        if self.converted {
            Err(AppError::ReadOnly)
        } else {
            Ok(())
        }
    }

    /// Opens a presentation that was converted to `pdf`, keeping `source` as the file
    /// the reader opened.
    ///
    /// Everything that identifies the document - its hash, its notes, its marks, its
    /// versions and its place in the recent list - follows `source`, so the deck stays
    /// one document across conversions. Every write path refuses a session opened this
    /// way, because the bytes on screen are a rendering of the deck, not the deck.
    pub fn open_converted(
        source: &Path,
        pdf: &Path,
    ) -> Result<(Self, Option<HashWarning>), AppError> {
        Self::open_pair(source, pdf, true)
    }

    fn open_pair(
        path: &Path,
        render_path: &Path,
        converted: bool,
    ) -> Result<(Self, Option<HashWarning>), AppError> {
        let file_hash = hash_file(path)?;
        let doc = Document::open(render_path)?;
        let page_count = doc.page_count();

        let mut page_sizes = Vec::with_capacity(page_count);
        for index in 0..page_count {
            let (width, height) = doc.page_size(index)?;
            page_sizes.push(PageSize {
                index,
                width,
                height,
            });
        }

        let (store, warning) = Store::open_for_pdf(path, &file_hash)?;
        // A new document is a new editing session: the first write to any file in it
        // takes a fresh copy of that file.
        safety::begin_session();
        Ok((
            Self {
                path: path.to_path_buf(),
                render_path: render_path.to_path_buf(),
                converted,
                file_hash,
                doc,
                store,
                page_sizes,
                page_text_cache: doc::PageTextCache::new(),
                search_index: SearchIndex::new(page_count),
                recent: None,
                render_generation: 0,
            },
            warning,
        ))
    }

    /// Lists the characters of one page with their boxes.
    ///
    /// The indices it returns are what [`Session::edit_page_text`] expects.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::PageOutOfRange`] for a bad page index, or
    /// [`AppError::Edit`] when the page has no text layer.
    pub fn page_chars(&self, page: usize) -> Result<Vec<PageChar>, AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        Ok(edit::page_chars(self.doc.pdfium_document(), page)?)
    }

    /// Replaces one run of the page's own text, in place.
    ///
    /// The run is rewritten inside the page's content stream, so the old glyphs
    /// leave the text layer as well as the page image, and the new text stays
    /// selectable and searchable. The file on disk is rewritten, and the session's
    /// hash and cached page text are refreshed afterwards.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::PageOutOfRange`] for a bad page index,
    /// [`AppError::Edit`] when the edit is refused (in which case nothing is
    /// written), or [`AppError::Pdf`] / [`AppError::Io`] when the file cannot be
    /// read or written.
    pub fn edit_page_text(
        &mut self,
        page: usize,
        start: usize,
        end: usize,
        new_text: &str,
    ) -> Result<EditReport, AppError> {
        self.edit_page_text_styled(page, start, end, new_text, EditStyle::default())
    }

    /// Replaces one run of the page's own text, optionally recolouring, resizing or
    /// moving it in the same pass.
    ///
    /// # Errors
    ///
    /// Same as [`Session::edit_page_text`].
    pub fn edit_page_text_styled(
        &mut self,
        page: usize,
        start: usize,
        end: usize,
        new_text: &str,
        style: EditStyle,
    ) -> Result<EditReport, AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        self.editable()?;
        let outcome = edit::edit_text_with_style(
            self.doc.pdfium_document(),
            &self.path,
            RunTarget { page_index: page, start, end },
            new_text,
            style,
        )?;
        self.write_document(&outcome.bytes)?;
        Ok(outcome.report)
    }

    /// Moves the text the ranges name, and nothing else, by `(dx, dy)` page points.
    ///
    /// This is the arrow-key nudge: the unit that moves is the text block, and the
    /// selection's own delta is what the conservation check is given, so the file is
    /// proven to carry exactly that move and no other.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::PageOutOfRange`] for a bad page index, [`AppError::Edit`]
    /// when the text cannot be located or the write would move something else, and
    /// [`AppError::Pdf`] / [`AppError::Io`] when the document cannot be read or written.
    pub fn nudge_text(
        &mut self,
        page: usize,
        ranges: &[(usize, usize)],
        dx: f32,
        dy: f32,
    ) -> Result<NudgeReport, AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        self.editable()?;
        let targets: Vec<RunTarget> = ranges
            .iter()
            .map(|(start, end)| RunTarget { page_index: page, start: *start, end: *end })
            .collect();
        let (bytes, report) =
            edit::nudge_text(self.doc.pdfium_document(), &self.path, page, &targets, dx, dy)?;
        self.write_document(&bytes)?;
        Ok(report)
    }

    /// Removes runs of text from one page.
    ///
    /// With `close_gap` false the text goes and the space stays empty, so the page
    /// keeps its shape and nothing below it moves. With `close_gap` true everything
    /// below moves up by the height of the line that was removed, and the report
    /// carries how far it moved so the frontend can match the movement.
    ///
    /// Every range is resolved against the page as it is now, and the file is
    /// written once at the end. A range that cannot be cut out of the content stream
    /// is painted over instead of refused, and its report says `covered`.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::PageOutOfRange`] for a bad page index,
    /// [`AppError::Edit`] when the ranges span more than one page or overlap, or
    /// [`AppError::Pdf`] / [`AppError::Io`] when the file cannot be read or written.
    pub fn delete_page_text(
        &mut self,
        page: usize,
        ranges: &[(usize, usize)],
        close_gap: bool,
    ) -> Result<Vec<DeleteReport>, AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        self.editable()?;
        let targets: Vec<RunTarget> = ranges
            .iter()
            .map(|(start, end)| RunTarget { page_index: page, start: *start, end: *end })
            .collect();
        let mode = if close_gap { DeleteMode::CloseGap } else { DeleteMode::Empty };
        let (bytes, reports) =
            edit::delete_ranges_mode(self.doc.pdfium_document(), &self.path, page, &targets, mode)?;
        self.write_document(&bytes)?;
        Ok(reports)
    }

    /// The objects one page is drawn from, in painting order.
    ///
    /// This is what a click in edit mode resolves against when it lands on
    /// something that is not a word: the shapes, pictures and text runs the page
    /// paints, with the box each of them covers and the reason any of them
    /// cannot be changed.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::PageOutOfRange`] for a bad page index and
    /// [`AppError::Pdf`] when PDFium cannot read the page.
    pub fn page_objects(&self, page: usize) -> Result<Vec<PageObject>, AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        Ok(object_edit::objects_on_page(self.doc.pdfium_document(), page)?)
    }

    /// Moves one page object by a delta in page points, and reports the page's
    /// objects as they are afterwards.
    ///
    /// `anchor` is the point he clicked, in displayed page points. The object at
    /// `index` must still cover it, which is what keeps a stale index from moving
    /// its neighbour.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::ObjectEdit`] when the move is refused, and
    /// [`AppError::Io`] / [`AppError::Backup`] when the file cannot be written.
    pub fn move_page_object(
        &mut self,
        page: usize,
        index: usize,
        anchor: (f32, f32),
        dx: f32,
        dy: f32,
        keep_frame: bool,
    ) -> Result<Vec<PageObject>, AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        self.editable()?;
        let bytes = object_edit::move_object(
            self.doc.pdfium_document(),
            page,
            index,
            anchor,
            dx,
            dy,
            keep_frame,
        )?;
        self.write_document(&bytes)?;
        self.page_objects(page)
    }

    /// The drawings on a page, as [`Session::move_drawing`] takes them.
    ///
    /// # Errors
    ///
    /// When the file or the page cannot be read.
    pub fn page_drawings(&self, page: usize) -> Result<Vec<drawing_move::Drawing>, AppError> {
        Ok(drawing_move::drawings_on_page(&std::fs::read(&self.path)?, page)?)
    }

    /// Moves one drawing with a single write and returns its undo step.
    ///
    /// The open document is never mutated before the write, so a refusal or a
    /// failed check leaves nothing to roll back.
    ///
    /// # Errors
    ///
    /// When the move is refused or the file cannot be written.
    pub fn move_drawing(
        &mut self,
        page: usize,
        picked: &drawing_move::Drawing,
        dx: f32,
        dy: f32,
    ) -> Result<(drawing_move::MoveReport, DrawingStep), AppError> {
        let report = self.write_drawing_move(page, picked, dx, dy)?;
        let step = DrawingStep { page, at: report.drawing.clone(), dx, dy, undone: false };
        Ok((report, step))
    }

    /// Moves the drawing back.
    ///
    /// # Errors
    ///
    /// Refused when the step is already undone, or the drawing is no longer where
    /// the step left it.
    pub fn undo_drawing_move(&mut self, step: &mut DrawingStep) -> Result<(), AppError> {
        self.replay(step, true)
    }

    /// Applies an undone move again.
    ///
    /// # Errors
    ///
    /// As [`Session::undo_drawing_move`].
    pub fn redo_drawing_move(&mut self, step: &mut DrawingStep) -> Result<(), AppError> {
        self.replay(step, false)
    }

    fn replay(&mut self, step: &mut DrawingStep, undo: bool) -> Result<(), AppError> {
        if step.undone == undo {
            return Err(drawing_move::DrawingError::Refused(
                "[history] that step is already in that state".to_string(),
            )
            .into());
        }
        let sign = if undo { -1.0 } else { 1.0 };
        let report = self.write_drawing_move(step.page, &step.at, sign * step.dx, sign * step.dy)?;
        step.at = report.drawing;
        step.undone = undo;
        Ok(())
    }

    fn write_drawing_move(
        &mut self,
        page: usize,
        picked: &drawing_move::Drawing,
        dx: f32,
        dy: f32,
    ) -> Result<drawing_move::MoveReport, AppError> {
        self.editable()?;
        let (bytes, report) = drawing_move::move_drawing(&std::fs::read(&self.path)?, page, picked, dx, dy)?;
        self.write_document(&bytes)?;
        Ok(report)
    }

    /// Removes one page object, and reports the page's objects as they are
    /// afterwards.
    ///
    /// # Errors
    ///
    /// As [`Session::move_page_object`].
    pub fn delete_page_object(
        &mut self,
        page: usize,
        index: usize,
        anchor: (f32, f32),
    ) -> Result<Vec<PageObject>, AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        self.editable()?;
        let bytes = object_edit::delete_object(self.doc.pdfium_document(), page, index, anchor)?;
        self.write_document(&bytes)?;
        self.page_objects(page)
    }

    /// Copies one page object, moves the copy by a delta, and reports the page's
    /// objects as they are afterwards.
    ///
    /// # Errors
    ///
    /// As [`Session::move_page_object`].
    pub fn duplicate_page_object(
        &mut self,
        page: usize,
        index: usize,
        anchor: (f32, f32),
        dx: f32,
        dy: f32,
    ) -> Result<Vec<PageObject>, AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        self.editable()?;
        let bytes =
            object_edit::duplicate_object(self.doc.pdfium_document(), page, index, anchor, dx, dy)?;
        self.write_document(&bytes)?;
        self.page_objects(page)
    }

    /// Adds a filled rectangle to a page, and reports the page's objects as they
    /// are afterwards.
    ///
    /// # Errors
    ///
    /// As [`Session::move_page_object`].
    pub fn add_page_rect(
        &mut self,
        page: usize,
        bbox: BBox,
        rgb: [u8; 3],
    ) -> Result<Vec<PageObject>, AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        self.editable()?;
        let bytes = object_edit::add_rect(self.doc.pdfium_document(), page, bbox, rgb)?;
        self.write_document(&bytes)?;
        self.page_objects(page)
    }

    /// Rewrites several runs of one page in a single pass.
    ///
    /// Every range is resolved against the page as it is now, so all the indices
    /// refer to the same text. If any range is refused nothing is written and the
    /// refusal names that range; on success the file is written once and one
    /// report comes back per range, in order.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::PageOutOfRange`] for a bad page index,
    /// [`AppError::Edit`] when any range is refused, or [`AppError::Pdf`] /
    /// [`AppError::Io`] when the file cannot be read or written.
    pub fn edit_page_text_batch(
        &mut self,
        page: usize,
        edits: &[(usize, usize, String)],
        style: EditStyle,
    ) -> Result<Vec<EditReport>, AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        self.editable()?;
        let targets: Vec<(RunTarget, String)> = edits
            .iter()
            .map(|(start, end, text)| (RunTarget { page_index: page, start: *start, end: *end }, text.clone()))
            .collect();
        let (bytes, reports) = edit::edit_ranges_with_style(
            self.doc.pdfium_document(),
            &self.path,
            page,
            &targets,
            style,
        )?;
        self.write_document(&bytes)?;
        Ok(reports)
    }

    /// Applies a delete and a write as one action: all of it, or none of it.
    ///
    /// Each step runs against a scratch copy of the document beside the real file, and
    /// the real file is replaced once, at the end, through the same atomic rename every
    /// other write uses. A step that is refused, and a step that fails, removes the
    /// scratch copy and leaves the document exactly as it was: the file itself is never
    /// opened for writing before the last step has succeeded, so a crash between two
    /// steps leaves the file he opened untouched.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::PageOutOfRange`] for a bad page index, [`AppError::Edit`]
    /// when a step is refused, and [`AppError::Pdf`] / [`AppError::Io`] when the
    /// document cannot be read or the scratch copy cannot be written. A refusal or a
    /// failure leaves the document on disk unchanged.
    pub fn apply_plan(&mut self, page: usize, steps: &[PlanStep]) -> Result<Vec<StepReport>, AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        self.editable()?;
        if steps.is_empty() {
            return Ok(Vec::new());
        }
        let mut bytes = std::fs::read(&self.path)?;
        let scratch = self.plan_scratch_path();
        let outcome = Self::run_plan(&scratch, page, steps, &mut bytes);
        /* The scratch copy goes on every exit, the success path included: the only
           thing that ever reaches his folder is the file itself, through replace_file. */
        let _ = std::fs::remove_file(&scratch);
        let reports = outcome?;
        self.write_document(&bytes)?;
        Ok(reports)
    }

    /// A scratch path beside the document, so the final rename stays on one filesystem.
    fn plan_scratch_path(&self) -> PathBuf {
        let dir = self.path.parent().unwrap_or_else(|| Path::new("."));
        let name = self
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document.pdf".to_string());
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        /* The suffix stays `.pdf`: PDFium opens the scratch copy as a document, and a
           name it will not open is a plan that cannot run. */
        dir.join(format!(".{name}.rn-plan-{}-{stamp}.tmp.pdf", std::process::id()))
    }

    /// Runs every step against the scratch copy, carrying the bytes forward.
    fn run_plan(
        scratch: &Path,
        page: usize,
        steps: &[PlanStep],
        bytes: &mut Vec<u8>,
    ) -> Result<Vec<StepReport>, AppError> {
        let mut reports = Vec::with_capacity(steps.len());
        for step in steps {
            std::fs::write(scratch, &bytes[..])?;
            let document = Document::open(scratch)?;
            let (next, report) = match step {
                PlanStep::Delete { ranges, close_gap } => {
                    let targets: Vec<RunTarget> = ranges
                        .iter()
                        .map(|(start, end)| RunTarget { page_index: page, start: *start, end: *end })
                        .collect();
                    let mode = if *close_gap { DeleteMode::CloseGap } else { DeleteMode::Empty };
                    let (next, done) =
                        edit::delete_ranges_mode(document.pdfium_document(), scratch, page, &targets, mode)?;
                    (next, StepReport::Deleted(done))
                }
                PlanStep::Edit { ranges, style } => {
                    let targets: Vec<(RunTarget, String)> = ranges
                        .iter()
                        .map(|(start, end, text)| {
                            (RunTarget { page_index: page, start: *start, end: *end }, text.clone())
                        })
                        .collect();
                    let (next, done) = edit::edit_ranges_with_style(
                        document.pdfium_document(),
                        scratch,
                        page,
                        &targets,
                        *style,
                    )?;
                    (next, StepReport::Edited(done))
                }
            };
            /* The document holds the scratch bytes it was opened with; it has to go
               before the next step overwrites them. */
            drop(document);
            *bytes = next;
            reports.push(report);
        }
        Ok(reports)
    }

    /// Rewrites one run into the lines a box wraps into.
    ///
    /// The run keeps the first line; every further line is written as its own text
    /// object below it, on the page's own line pitch. All or nothing: a line that has
    /// nowhere to go is refused and the document on disk is not touched.
    pub fn wrap_page_lines(
        &mut self,
        page: usize,
        start: usize,
        end: usize,
        lines: &[String],
        sources: &[Vec<(usize, usize)>],
    ) -> Result<(EditReport, Vec<edit::AddedLine>), AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        self.editable()?;
        let target = RunTarget { page_index: page, start, end };
        let outcome =
            edit::wrap_run_into_lines_from(self.doc.pdfium_document(), &self.path, target, lines, sources)?;
        self.write_document(&outcome.bytes)?;
        Ok((outcome.report, outcome.added))
    }

    /// Puts new bytes of the document in place, behind the version store's gate.
    ///
    /// This is the one place a text edit reaches the disk. The file as it was is
    /// copied aside first, once per editing session, and a copy that cannot be made
    /// fails the edit before anything is written.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::Backup`] when the copy cannot be made, and
    /// [`AppError::Io`] when the write itself fails.
    fn write_document(&mut self, bytes: &[u8]) -> Result<(), AppError> {
        self.editable()?;
        safety::replace_file(&self.path, bytes)?;
        // The hash of the file that was just written, from the bytes in hand. Reading
        // the file back to hash it costs another pass over the whole handout on every
        // edit, which is the difference between an edit that lands at once and one that
        // pauses on a large deck.
        self.rekey_marks(sha256_hex(bytes))?;
        self.reload_document();
        Ok(())
    }

    /// Reads the file again into the open document after it was written under us.
    ///
    /// [`Document`] holds the bytes it was opened with, so a write leaves every reader
    /// of the document describing the page as it was before: the render the reader is
    /// looking at, the words a click resolves against and the characters an edit is
    /// measured from all keep coming from the old bytes until the file is closed and
    /// opened again. Re-opening here is what makes an edit visible on the page he is
    /// looking at, and keeps a second edit aimed at the text now in the file.
    fn reload_document(&mut self) {
        match Document::open(&self.render_path) {
            Ok(doc) => {
                let sizes: Vec<PageSize> = (0..doc.page_count())
                    .filter_map(|index| {
                        doc.page_size(index)
                            .ok()
                            .map(|(width, height)| PageSize {
                                index,
                                width,
                                height,
                            })
                    })
                    .collect();
                // A page whose size cannot be read would leave the stage one page short,
                // so the sizes are only taken when they describe every page.
                if sizes.len() == doc.page_count() {
                    self.page_sizes = sizes;
                }
                self.doc = doc;
            }
            // The write has already landed, so a file that cannot be read back is
            // reported by the readers that need it, not by a write that succeeded.
            Err(_) => {}
        }
        self.page_text_cache = doc::PageTextCache::new();
        // The page text changed, so the search index no longer describes this file.
        let pages = self.page_count();
        self.search_index = SearchIndex::new(pages);
        self.render_generation = self.render_generation.wrapping_add(1);
    }

    /// Which write of this file the open document describes, for the page URL.
    #[must_use]
    pub fn render_generation(&self) -> u64 {
        self.render_generation
    }

    /// Takes the file's new hash after the app wrote the file, keeping the marks.
    ///
    /// Every note, stroke, box, rect and placed picture is filed under the hash of
    /// the bytes it was drawn on. When this app rewrites those bytes the document is
    /// still the same handout, so the marks move to the new hash instead of being
    /// stranded under the old one, where nothing would ever show them again.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::Store`] when the marks cannot be moved. The write has
    /// already happened by then, so the caller reports it rather than retrying.
    fn rekey_marks(&mut self, new_hash: String) -> Result<(), AppError> {
        let old_hash = std::mem::replace(&mut self.file_hash, new_hash);
        if old_hash != self.file_hash {
            self.store.rekey(&old_hash, &self.file_hash)?;
        }
        Ok(())
    }

    /// Takes a hash warning as the answer: the marks move to the file's current hash.
    ///
    /// Opening a file whose bytes changed outside the app raises the warning and keeps
    /// the sidecar open, but the marks are still filed under the hash they were drawn
    /// on, while the session asks for the new one. The person then sees an empty page
    /// with every mark sitting on disk, which reads as loss. Accepting moves every note,
    /// stroke, text box, cover and picture to the current hash and records it, so the
    /// marks come back at once and the warning does not fire again on the next open.
    ///
    /// Every hash other than the current one is swept, not only the one the warning
    /// names. A sidecar belongs to one file, so any other hash is another version of
    /// this handout, and a note written after a replacement is filed under the hash on
    /// screen at the time; leaving those behind would hide them in the same way.
    ///
    /// Marks already filed under the current hash are left alone and the moved ones join
    /// them. Nothing is deleted, and every row keeps its own id.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::Store`] when the rows cannot be moved or the recorded hash
    /// cannot be written. A refused move changes nothing.
    pub fn accept_hash_change(&mut self) -> Result<HashAcceptReport, AppError> {
        // The marks belong to the handout on screen, which is this session's hash.
        let to = self.file_hash.clone();
        let already_here = self.store.mark_counts(&to)?.total();
        let from = self.store.other_hashes(&to)?;
        let mut moved = 0usize;
        for hash in &from {
            moved += self.store.rekey(hash, &to)?;
        }
        // With nothing to move the rows already agree; the recorded hash still has to
        // agree too, or the warning keeps firing on a mismatch that no longer exists.
        self.store.set_file_hash(&to)?;
        Ok(HashAcceptReport {
            moved,
            from,
            already_here,
            file_hash: to,
        })
    }

    /// Re-reads the file after something else wrote it, so the cached hash and
    /// page text reflect what is on disk rather than what was there before.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read.
    pub fn refresh_after_write(&mut self) -> Result<(), AppError> {
        self.rekey_marks(hash_file(&self.path)?)?;
        self.reload_document();
        Ok(())
    }

    /// Returns the path of the opened PDF.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the lowercase hex SHA-256 digest of the opened PDF's bytes.
    #[must_use]
    pub fn file_hash(&self) -> &str {
        &self.file_hash
    }

    /// Returns the total number of pages in the PDF.
    #[must_use]
    pub fn page_count(&self) -> usize {
        self.doc.page_count()
    }

    /// Returns the cached displayed dimensions for every page.
    #[must_use]
    pub fn page_sizes(&self) -> &[PageSize] {
        &self.page_sizes
    }

    /// Extracts all words and their displayed-space bounding boxes for `page`.
    pub fn page_words(&self, page: usize) -> Result<PageWords, AppError> {
        self.check_page(page)?;
        let page_text = extract_page_text(self.doc.pdfium_document(), page)?;
        let words = page_text
            .words
            .into_iter()
            .map(|word| Word {
                word_index: word.word_index,
                line_index: word.line_index,
                text: word.text,
                bbox: word.bbox,
            })
            .collect();
        Ok(PageWords {
            page_index: page_text.page_index,
            has_text_layer: page_text.has_text_layer,
            width: page_text.page_width,
            height: page_text.page_height,
            words,
        })
    }

    /// Renders `page` and encodes it as PNG bytes.
    ///
    /// A `width_px` of `0` is rejected before calling `PDFium`. Non-zero widths are
    /// clamped into `200..=4000`.
    pub fn page_png(&self, page: usize, width_px: u32) -> Result<Vec<u8>, AppError> {
        self.check_page(page)?;
        if width_px == 0 {
            return Err(AppError::Pdf(PdfError::RenderFailed(page)));
        }
        let clamped_width = width_px.clamp(MIN_RENDER_WIDTH_PX, MAX_RENDER_WIDTH_PX);
        let rendered = self.doc.render_page(page, clamped_width)?;
        encode_rgba_png(rendered.width_px, rendered.height_px, &rendered.rgba)
    }

    /// Renders `page` and encodes only `tile` of it as PNG bytes.
    ///
    /// The page is rendered exactly as [`Session::page_png`] renders it, at the same
    /// width, and the tile is cut out of that render rather than drawn on its own. So
    /// the tile is the same pixels the full-page image carries at that place, and
    /// everything the frontend paints around it stays as it was. Only the encoding is
    /// cut down to the tile, which is the part that made typing slow.
    ///
    /// # Errors
    ///
    /// Returns an error when the page is out of range, when `width_px` is `0`, when the
    /// tile has no area, or when the tile falls entirely outside the page.
    pub fn page_tile_png(
        &self,
        page: usize,
        width_px: u32,
        tile: TileRect,
    ) -> Result<PageTile, AppError> {
        self.check_page(page)?;
        if width_px == 0 {
            return Err(AppError::Pdf(PdfError::RenderFailed(page)));
        }
        if tile.width == 0 || tile.height == 0 {
            return Err(AppError::Png("a tile needs a width and a height".to_owned()));
        }
        let clamped_width = width_px.clamp(MIN_RENDER_WIDTH_PX, MAX_RENDER_WIDTH_PX);
        let rendered = self.doc.render_page(page, clamped_width)?;
        let x = tile.x.min(rendered.width_px);
        let y = tile.y.min(rendered.height_px);
        let cut = rendered.tile(tile).ok_or_else(|| {
            AppError::Png(format!("tile {tile:?} falls outside page {page}"))
        })?;
        let png = encode_rgba_png(cut.width_px, cut.height_px, &cut.rgba)?;
        Ok(PageTile {
            x,
            y,
            width: cut.width_px,
            height: cut.height_px,
            png,
        })
    }

    /// Renders `page` with one range of text removed, and encodes `tile` of it.
    ///
    /// This is the strip the editor draws behind the line it is editing: the page as it
    /// looks without that line, so the page's own glyphs cannot show through the box.
    /// The range is cut out of a scratch copy, so the open document is untouched and the
    /// strip carries whatever paper the page really has.
    pub fn suppressed_tile_png(
        &self,
        page: usize,
        width_px: u32,
        start: usize,
        end: usize,
        tile: TileRect,
    ) -> Result<PageTile, AppError> {
        self.check_page(page)?;
        if width_px == 0 {
            return Err(AppError::Pdf(PdfError::RenderFailed(page)));
        }
        if tile.width == 0 || tile.height == 0 {
            return Err(AppError::Png("a tile needs a width and a height".to_owned()));
        }
        let clamped_width = width_px.clamp(MIN_RENDER_WIDTH_PX, MAX_RENDER_WIDTH_PX);
        let rendered = crate::pdf::edit::render_without_range(
            &self.render_path,
            page,
            start,
            end,
            clamped_width,
            tile,
        )?;
        let png = encode_rgba_png(rendered.width_px, rendered.height_px, &rendered.rgba)?;
        Ok(PageTile {
            x: tile.x,
            y: tile.y,
            width: rendered.width_px,
            height: rendered.height_px,
            png,
        })
    }

    /// Returns all notes attached to `page` for this session's file hash.
    pub fn notes_for_page(&self, page: usize) -> Result<Vec<Note>, AppError> {
        self.check_page(page)?;
        Ok(self.store.notes_for_page(&self.file_hash, page)?)
    }

    /// Returns all notes across every page for this session's file hash.
    pub fn all_notes(&self) -> Result<Vec<Note>, AppError> {
        Ok(self.store.all_notes(&self.file_hash)?)
    }

    /// Inserts a new note from `draft`, populating `id`, `file_hash`, `created_at`,
    /// and `updated_at` from the store, session, and caller-supplied `now`.
    pub fn insert_note(&mut self, draft: NoteDraft, now: i64) -> Result<Note, AppError> {
        self.check_page(draft.page_index)?;
        let mut note = Note {
            id: 0,
            kind: draft.kind,
            tag: draft.tag.as_deref().and_then(normalize_tag),
            body: draft.body,
            anchor: Anchor {
                file_hash: self.file_hash.clone(),
                page_index: draft.page_index,
                word_index: draft.word_index,
                line_index: draft.line_index,
                bbox: draft.bbox,
                word_text: draft.word_text,
                context_before: draft.context_before,
                context_after: draft.context_after,
            },
            created_at: now,
            updated_at: now,
        };
        let id = self.store.insert(&note)?;
        note.id = id;
        Ok(note)
    }

    /// Updates only the editable fields (`body`, `tag`) and `updated_at` of note `id`.
    /// Never modifies `anchor`, `created_at`, or `file_hash`.
    pub fn update_note(
        &mut self,
        id: NoteId,
        body: String,
        tag: Option<String>,
        now: i64,
    ) -> Result<Note, AppError> {
        let mut note = self
            .store
            .get(id)?
            .ok_or(AppError::Store(StoreError::NotFound(id)))?;
        note.body = body;
        note.tag = tag.as_deref().and_then(normalize_tag);
        note.updated_at = now;
        self.store.update(&note)?;
        Ok(note)
    }

    /// Deletes note `id`, returning `Ok(false)` if no such note exists.
    pub fn delete_note(&mut self, id: NoteId) -> Result<bool, AppError> {
        Ok(self.store.delete(id)?)
    }

    /// Exports all notes for this session's file hash into a copy of the PDF at `output`.
    pub fn export(&self, output: &Path) -> Result<ExportReport, AppError> {
        let notes = self.all_notes()?;
        let strokes = self.all_strokes()?;
        let boxes = self.all_boxes()?;
        let rects = self.all_rects()?;
        let images = self.all_images()?;
        let full = export_annotated_pdf_with_all_marks(
            &self.render_path,
            output,
            &notes,
            PageMarkSet {
                strokes: &strokes,
                boxes: &boxes,
                rects: &rects,
                images: &images,
            },
        )?;
        Ok(full.annotations)
    }


    // ---- marks: ink and text placed on the page ----

    /// Ink strokes on one page.
    pub fn strokes_for_page(&self, page: usize) -> Result<Vec<InkStroke>, AppError> {
        self.check_page(page)?;
        Ok(self.store.strokes_for_page(&self.file_hash, page)?)
    }

    /// Text boxes on one page.
    pub fn boxes_for_page(&self, page: usize) -> Result<Vec<TextBox>, AppError> {
        self.check_page(page)?;
        Ok(self.store.boxes_for_page(&self.file_hash, page)?)
    }

    /// Every stroke in the document, for export.
    pub fn all_strokes(&self) -> Result<Vec<InkStroke>, AppError> {
        let mut out = Vec::new();
        for page in 0..self.page_count() {
            out.extend(self.store.strokes_for_page(&self.file_hash, page)?);
        }
        Ok(out)
    }

    /// Every text box in the document, for export.
    pub fn all_boxes(&self) -> Result<Vec<TextBox>, AppError> {
        let mut out = Vec::new();
        for page in 0..self.page_count() {
            out.extend(self.store.boxes_for_page(&self.file_hash, page)?);
        }
        Ok(out)
    }

    /// Validates a new stroke against the page it is drawn on, then stores it.
    pub fn add_stroke(
        &mut self,
        page: usize,
        points: Vec<PdfPoint>,
        color: [u8; 3],
        width: f32,
        kind: StrokeKind,
        alpha: f32,
        now: i64,
    ) -> Result<InkStroke, AppError> {
        self.check_page(page)?;
        let (page_width, page_height) = self.page_size_pts(page)?;
        let mut stroke = InkStroke {
            id: 0,
            page_index: page,
            points,
            color,
            width,
            kind,
            alpha,
            created_at: now,
            updated_at: now,
        };
        marks::validate_stroke(&stroke, page_width, page_height)?;
        let id = self.store.insert_stroke(&self.file_hash, &stroke)?;
        stroke.id = id;
        Ok(stroke)
    }

    /// Changes a stroke's colour, width and opacity in place, keeping its points and
    /// its place on the page.
    ///
    /// # Errors
    ///
    /// Returns an error if the stroke is gone or the new style is out of range.
    pub fn restyle_stroke(
        &mut self,
        id: MarkId,
        color: [u8; 3],
        width: f32,
        alpha: f32,
        now: i64,
    ) -> Result<InkStroke, AppError> {
        let mut stroke = self.store.stroke_by_id(id)?;
        stroke.color = color;
        stroke.width = width;
        stroke.alpha = alpha;
        stroke.updated_at = now;
        let (page_width, page_height) = self.page_size_pts(stroke.page_index)?;
        marks::validate_stroke(&stroke, page_width, page_height)?;
        self.store.update_stroke(&stroke)?;
        Ok(stroke)
    }

    /// Validates a new text box against its page, then stores it.
    pub fn add_box(
        &mut self,
        page: usize,
        bbox: BBox,
        text: String,
        color: [u8; 3],
        font_size: f32,
        now: i64,
    ) -> Result<TextBox, AppError> {
        self.check_page(page)?;
        let (page_width, page_height) = self.page_size_pts(page)?;
        let mut text_box = TextBox {
            id: 0,
            page_index: page,
            bbox,
            text,
            color,
            font_size,
            created_at: now,
            updated_at: now,
        };
        marks::validate_box(&text_box, page_width, page_height)?;
        let id = self.store.insert_box(&self.file_hash, &text_box)?;
        text_box.id = id;
        Ok(text_box)
    }

    /// Changes a text box's text and/or its box, keeping its creation time.
    ///
    /// The box stays on the page it is on; [`Session::move_box_mark`] is what moves it
    /// to another page.
    pub fn update_box(
        &mut self,
        id: MarkId,
        bbox: Option<BBox>,
        text: Option<String>,
        now: i64,
    ) -> Result<TextBox, AppError> {
        let mut existing = self.find_box(id)?.ok_or(AppError::MarkNotFound(id))?;
        if let Some(bbox) = bbox {
            existing.bbox = bbox;
        }
        if let Some(text) = text {
            existing.text = text;
        }
        existing.updated_at = now;
        let (page_width, page_height) = self.page_size_pts(existing.page_index)?;
        marks::validate_box(&existing, page_width, page_height)?;
        self.store.update_box(&existing)?;
        Ok(existing)
    }

    /// Moves a text box to another place on its page, or to another page, keeping its
    /// text, colour, size and creation time.
    ///
    /// The box is checked against the page it is moving *to*, so a box that fits the
    /// old page but not the new one is refused instead of landing half off the paper.
    /// A refused move changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::PageOutOfRange`] for a page the document does not have,
    /// [`AppError::MarkNotFound`] when no text box carries `id`, or
    /// [`AppError::Marks`] when the box is empty, not finite, or not inside the target
    /// page.
    pub fn move_box_mark(
        &mut self,
        id: MarkId,
        page_index: usize,
        bbox: BBox,
        now: i64,
    ) -> Result<TextBox, AppError> {
        self.check_page(page_index)?;
        let mut text_box = self.find_box(id)?.ok_or(AppError::MarkNotFound(id))?;
        let (page_width, page_height) = self.page_size_pts(page_index)?;
        text_box.page_index = page_index;
        text_box.bbox = bbox;
        text_box.updated_at = now;
        marks::validate_box(&text_box, page_width, page_height)?;
        self.store.update_box(&text_box)?;
        Ok(text_box)
    }

    /// Cover rectangles on one page.
    pub fn rects_for_page(&self, page: usize) -> Result<Vec<RectMark>, AppError> {
        self.check_page(page)?;
        Ok(self.store.rects_for_page(&self.file_hash, page)?)
    }

    /// Placed images on one page.
    pub fn images_for_page(&self, page: usize) -> Result<Vec<ImageMark>, AppError> {
        self.check_page(page)?;
        Ok(self.store.images_for_page(&self.file_hash, page)?)
    }

    pub fn all_rects(&self) -> Result<Vec<RectMark>, AppError> {
        let mut out = Vec::new();
        for page in 0..self.page_count() {
            out.extend(self.store.rects_for_page(&self.file_hash, page)?);
        }
        Ok(out)
    }

    pub fn all_images(&self) -> Result<Vec<ImageMark>, AppError> {
        let mut out = Vec::new();
        for page in 0..self.page_count() {
            out.extend(self.store.images_for_page(&self.file_hash, page)?);
        }
        Ok(out)
    }

    /// Adds an opaque cover over part of a page.
    pub fn add_rect(
        &mut self,
        page: usize,
        bbox: BBox,
        color: [u8; 3],
        now: i64,
    ) -> Result<RectMark, AppError> {
        self.check_page(page)?;
        let (page_width, page_height) = self.page_size_pts(page)?;
        let mut rect = RectMark {
            id: 0,
            page_index: page,
            bbox,
            color,
            created_at: now,
            updated_at: now,
        };
        marks::validate_rect(&rect, page_width, page_height)?;
        let id = self.store.insert_rect(&self.file_hash, &rect)?;
        rect.id = id;
        Ok(rect)
    }

    /// Places image bytes (PNG or JPEG) on part of a page.
    pub fn add_image(
        &mut self,
        page: usize,
        bbox: BBox,
        data: Vec<u8>,
        now: i64,
    ) -> Result<ImageMark, AppError> {
        self.check_page(page)?;
        let (page_width, page_height) = self.page_size_pts(page)?;
        let mut image = ImageMark {
            id: 0,
            page_index: page,
            bbox,
            data,
            created_at: now,
            updated_at: now,
        };
        marks::validate_image(&image, page_width, page_height)?;
        let id = self.store.insert_image(&self.file_hash, &image)?;
        image.id = id;
        Ok(image)
    }

    /// Moves a placed image to another place on its page, or to another page, keeping
    /// its bytes and its creation time.
    ///
    /// The bytes are the picture itself, so they are carried over untouched: this moves
    /// the mark, it does not re-place or re-encode anything. The box is checked against
    /// the page it is moving *to*. A refused move changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::PageOutOfRange`] for a page the document does not have,
    /// [`AppError::MarkNotFound`] when no image carries `id`, or [`AppError::Marks`]
    /// when the box is not finite, is empty, or is not inside the target page.
    pub fn move_image_mark(
        &mut self,
        id: MarkId,
        page_index: usize,
        bbox: BBox,
        now: i64,
    ) -> Result<ImageMark, AppError> {
        self.check_page(page_index)?;
        let mut image = self.find_image(id)?.ok_or(AppError::MarkNotFound(id))?;
        let (page_width, page_height) = self.page_size_pts(page_index)?;
        image.page_index = page_index;
        image.bbox = bbox;
        image.updated_at = now;
        marks::validate_image(&image, page_width, page_height)?;
        self.store.update_image(&image)?;
        Ok(image)
    }

    /// Moves one ink stroke by a delta in page points, the same way a box or a picture
    /// moves: every point travels, so a pen mark stays on the words it was drawn over.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::MarkNotFound`] when the id is not a stroke on this file,
    /// [`AppError::Marks`] when a point would land off the page, and
    /// [`AppError::Store`] when the row cannot be written.
    pub fn move_stroke_mark(
        &mut self,
        id: MarkId,
        page_index: usize,
        dx: f32,
        dy: f32,
        now: i64,
    ) -> Result<InkStroke, AppError> {
        self.check_page(page_index)?;
        let mut stroke = self.find_stroke(id)?.ok_or(AppError::MarkNotFound(id))?;
        let (page_width, page_height) = self.page_size_pts(page_index)?;
        for point in &mut stroke.points {
            point.x += dx;
            point.y += dy;
        }
        stroke.page_index = page_index;
        stroke.updated_at = now;
        marks::validate_stroke(&stroke, page_width, page_height)?;
        self.store.update_stroke(&stroke)?;
        Ok(stroke)
    }

    pub fn delete_rect(&mut self, id: MarkId) -> Result<bool, AppError> {
        Ok(self.store.delete_rect(id)?)
    }

    pub fn delete_image(&mut self, id: MarkId) -> Result<bool, AppError> {
        Ok(self.store.delete_image(id)?)
    }

    pub fn delete_stroke(&mut self, id: MarkId) -> Result<bool, AppError> {
        Ok(self.store.delete_stroke(id)?)
    }

    pub fn delete_box(&mut self, id: MarkId) -> Result<bool, AppError> {
        Ok(self.store.delete_box(id)?)
    }

    /// Finds one ink stroke by id, whichever page it is on.
    fn find_stroke(&self, id: MarkId) -> Result<Option<InkStroke>, AppError> {
        for page in 0..self.page_count() {
            if let Some(found) = self
                .store
                .strokes_for_page(&self.file_hash, page)?
                .into_iter()
                .find(|s| s.id == id)
            {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// Finds one text box by id, whichever page it is on.
    fn find_box(&self, id: MarkId) -> Result<Option<TextBox>, AppError> {
        for page in 0..self.page_count() {
            if let Some(found) = self
                .store
                .boxes_for_page(&self.file_hash, page)?
                .into_iter()
                .find(|b| b.id == id)
            {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// Finds one placed image by id, whichever page it is on.
    fn find_image(&self, id: MarkId) -> Result<Option<ImageMark>, AppError> {
        for page in 0..self.page_count() {
            if let Some(found) = self
                .store
                .images_for_page(&self.file_hash, page)?
                .into_iter()
                .find(|image| image.id == id)
            {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// Page size in PDF points, after rotation.
    fn page_size_pts(&self, page: usize) -> Result<(f32, f32), AppError> {
        let size = self
            .page_sizes
            .get(page)
            .ok_or(AppError::PageOutOfRange(page))?;
        Ok((size.width, size.height))
    }

    /// Exports with a page plan: the planned pages are assembled first, then every
    /// note, stroke, box, cover and image is baked onto the page that carries it.
    ///
    /// `merged` holds the extra PDFs the plan refers to as sources `1..`.
    pub fn export_with_plan(
        &self,
        output: &Path,
        assembly: &Assembly,
        merged: &[PathBuf],
    ) -> Result<FullExportReport, AppError> {
        let notes = self.all_notes()?;
        let strokes = self.all_strokes()?;
        let boxes = self.all_boxes()?;
        let rects = self.all_rects()?;
        let images = self.all_images()?;
        Ok(assemble::assemble_pdf(
            &self.render_path,
            merged,
            assembly,
            &notes,
            &strokes,
            &boxes,
            &rects,
            &images,
            output,
        )?)
    }

    /// Exports pages `first_page..=last_page`, with the notes inside the PDF or in a
    /// file of their own.
    ///
    /// Page numbers are zero-based indexes into the open document and both ends are
    /// included. Ink, text boxes, covers and placed pictures always go into the PDF;
    /// only the notes can be separated. `notes_path` is required for
    /// [`NotesPlacement::Separate`] and ignored otherwise.
    ///
    /// Nothing is written to `output` when the range is rejected.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::PageRange`] when the range is empty or reaches past the
    /// document, [`AppError::NotesPathRequired`] when a separate notes file was asked
    /// for without a path, [`AppError::NotesPathSameAsPdf`] when that path is the PDF
    /// being written, [`AppError::NotesWrite`] when the notes file cannot be written,
    /// and the [`crate::assemble`] and [`crate::export`] errors for a PDF this cannot
    /// read or write.
    pub fn export_range(
        &self,
        output: &Path,
        first_page: usize,
        last_page: usize,
        placement: NotesPlacement,
        notes_path: Option<&Path>,
    ) -> Result<RangeExportReport, AppError> {
        let page_count = self.page_count();
        if first_page > last_page || last_page >= page_count {
            return Err(AppError::PageRange(first_page, last_page, page_count));
        }

        let notes_file = match placement {
            NotesPlacement::Separate => {
                let path = notes_path.ok_or(AppError::NotesPathRequired)?;
                if path == output {
                    return Err(AppError::NotesPathSameAsPdf(path.display().to_string()));
                }
                Some(path.to_path_buf())
            }
            NotesPlacement::Embedded => None,
        };

        // Every note goes to the assembler when the notes are embedded: it writes the
        // ones the range covers and counts the rest as skipped, exactly as it treats
        // ink, boxes, covers and pictures. A separate notes file gets the range only.
        let all_notes = self.all_notes()?;
        let in_range: Vec<Note> = all_notes
            .iter()
            .filter(|note| {
                note.anchor.page_index >= first_page && note.anchor.page_index <= last_page
            })
            .cloned()
            .collect();

        let embedded: &[Note] = match placement {
            NotesPlacement::Embedded => &all_notes,
            NotesPlacement::Separate => &[],
        };

        let assembly = Assembly {
            pages: (first_page..=last_page)
                .map(|page_index| assemble::PagePlan {
                    source: 0,
                    page_index,
                    rotation: 0,
                })
                .collect(),
            blank_size: None,
        };

        let report = assemble::assemble_pdf(
            &self.render_path,
            &[],
            &assembly,
            embedded,
            &self.all_strokes()?,
            &self.all_boxes()?,
            &self.all_rects()?,
            &self.all_images()?,
            output,
        )?;

        let notes_file = match notes_file {
            Some(path) => {
                let text = self.notes_file_text(&in_range, first_page, last_page);
                // The same gate every other write goes through: an existing notes file is
                // kept as a version before it is replaced. The PDF is already written at
                // this point, so the error says exactly that instead of pretending
                // nothing happened.
                if let Err(err) = safety::replace_file(&path, text.as_bytes()) {
                    return Err(AppError::NotesWriteFailed(
                        output.display().to_string(),
                        err.to_string(),
                    ));
                }
                Some(path.to_string_lossy().into_owned())
            }
            None => None,
        };

        let output_bytes = std::fs::metadata(output).map_or(0, |meta| meta.len());
        let notes_embedded = match placement {
            NotesPlacement::Embedded => in_range.len(),
            NotesPlacement::Separate => 0,
        };
        Ok(RangeExportReport {
            first_page,
            last_page,
            pages_written: last_page - first_page + 1,
            output: output.display().to_string(),
            output_bytes,
            notes_in_range: in_range.len(),
            notes_embedded,
            notes_file,
            annotations_written: report.annotations.annotations_written,
            pages_touched: report.annotations.pages_touched,
            skipped_notes: report.annotations.skipped_notes,
            skipped_strokes: report.annotations.skipped_strokes,
            skipped_boxes: report.annotations.skipped_boxes,
            skipped_rects: report.annotations.skipped_rects,
            skipped_images: report.annotations.skipped_images,
            image_failures: report.image_failures.len(),
        })
    }

    /// The text of a separate notes file: one block per note, in page order.
    fn notes_file_text(&self, notes: &[Note], first_page: usize, last_page: usize) -> String {
        let name = self.path.file_name().map_or_else(
            || self.path.to_string_lossy().into_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        notes_text(
            &name,
            &self.path.display().to_string(),
            self.page_count(),
            notes,
            first_page,
            last_page,
        )
    }

    /// Writes the document's notes as a text file of their own, and nothing else.
    ///
    /// The whole-document view needs the notes as something to read or print, and
    /// the range export is the wrong door to it: that one writes a PDF as well.
    /// This is the same text, through the same gate - an existing file is kept as
    /// a version before it is replaced - with no PDF written at all.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::PageRange`] when the range is empty or past the end of
    /// the document, [`AppError::Store`] when the notes cannot be read, and
    /// [`AppError::Backup`] when the file cannot be kept or written.
    pub fn write_notes_text(
        &self,
        path: &Path,
        first_page: usize,
        last_page: usize,
    ) -> Result<NotesTextReport, AppError> {
        let page_count = self.page_count();
        if first_page > last_page || last_page >= page_count {
            return Err(AppError::PageRange(first_page, last_page, page_count));
        }
        let notes: Vec<Note> = self
            .all_notes()?
            .into_iter()
            .filter(|note| {
                note.anchor.page_index >= first_page && note.anchor.page_index <= last_page
            })
            .collect();
        let text = self.notes_file_text(&notes, first_page, last_page);
        safety::replace_file(path, text.as_bytes())?;
        Ok(NotesTextReport {
            path: path.to_string_lossy().into_owned(),
            notes: notes.len(),
            pages: last_page - first_page + 1,
            bytes: u64::try_from(text.len()).unwrap_or(u64::MAX),
        })
    }

    /// Attaches the recent-files store the recents commands read and write.
    ///
    /// Without it the recents methods are no-ops rather than errors, so a session
    /// opened before the store is available still works.
    pub fn attach_recent_store(&mut self, store: RecentStore) {
        self.recent = Some(store);
    }

    /// Renders `page` as a small PNG, at most `max_width_px` wide.
    pub fn page_thumbnail(&self, page: usize, max_width_px: u32) -> Result<Vec<u8>, AppError> {
        self.check_page(page)?;
        Ok(doc::render_thumbnail(&self.doc, page, max_width_px)?)
    }

    /// Records the open document in the recent list, remembering `last_page`.
    ///
    /// `now` is Unix seconds from the caller; this layer never reads a clock.
    pub fn record_recent(&self, last_page: usize, now: i64) -> Result<(), AppError> {
        let Some(recent) = &self.recent else {
            return Ok(());
        };
        let entry = RecentFile {
            path: self.path.to_string_lossy().into_owned(),
            display_name: doc::display_name_for(&self.path),
            page_count: self.page_count(),
            last_page,
            last_opened: now,
            folder: None,
            folder_id: None,
            removed: false,
            added_at: None,
        };
        Ok(recent.add_or_update(&entry)?)
    }

    /// Returns up to `limit` recent files, most recently opened first.
    pub fn recent_files(&self, limit: usize) -> Result<Vec<RecentFile>, AppError> {
        let Some(recent) = &self.recent else {
            return Ok(Vec::new());
        };
        Ok(recent.list(limit)?)
    }

    /// Forgets one path in the recent list, reporting whether it was there.
    pub fn remove_recent(&self, path: &str) -> Result<bool, AppError> {
        let Some(recent) = &self.recent else {
            return Ok(false);
        };
        Ok(recent.remove(path)?)
    }

    /// Empties the recent list.
    pub fn clear_recent(&self) -> Result<(), AppError> {
        let Some(recent) = &self.recent else {
            return Ok(());
        };
        Ok(recent.clear()?)
    }

    /// Searches the open document's text, returning at most `limit` hits.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>, AppError> {
        let mut hits = search::search_document(&self.doc, &self.search_index, query, limit)?;
        search::stamp_file(&mut hits, &self.path);
        Ok(hits)
    }

    /// Searches the open document's text and notes, and reports the true match count.
    ///
    /// Unlike [`Session::search`] this reads every page, because the total is what it
    /// returns; `hits` still holds at most `limit` of them.
    pub fn search_report(
        &self,
        query: &str,
        limit: usize,
        case_sensitive: bool,
    ) -> Result<SearchReport, AppError> {
        let notes = self.store.all_notes(&self.file_hash)?;
        let mut report = search::search_report(
            &self.doc,
            &self.search_index,
            &notes,
            query,
            limit,
            case_sensitive,
        )?;
        search::stamp_file(&mut report.hits, &self.path);
        Ok(report)
    }

    /// How many pages of the open document have been indexed for search.
    pub fn indexed_pages(&self) -> Result<usize, AppError> {
        Ok(self.search_index.indexed_pages()?)
    }


    /// Reports what every page is: text, recognised, or still a picture.
    ///
    /// This is the one call the frontend needs. It answers both questions at
    /// once ("does this page have text?" and "did we already recognise it?"), so
    /// the UI can badge recognised pages and offer OCR only where it is useful.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::OcrLayer`] when the file cannot be read as a PDF, or
    /// [`AppError::Text`] when a page's text layer cannot be inspected.
    pub fn ocr_status(&self) -> Result<OcrStatus, AppError> {
        let markers = crate::pdf::ocr_layer::markers_for(&self.path)?;
        let mut out = Vec::with_capacity(self.page_count());
        for page in 0..self.page_count() {
            let page_text = extract_page_text(self.doc.pdfium_document(), page)?;
            let text_chars = crate::ocr::text_char_count(&page_text);
            let marker = markers.get(page).cloned().flatten();
            let state = match marker {
                Some(_) => PageOcrState::Recognised,
                None if text_chars >= crate::ocr::MIN_TEXT_CHARS_FOR_TEXT_PAGE => PageOcrState::HasText,
                None => PageOcrState::NeedsOcr,
            };
            out.push(PageOcrStatus {
                page_index: page,
                state,
                text_chars,
                languages: marker.as_ref().map(|marker| marker.languages.clone()),
                words: marker.as_ref().map(|marker| marker.words),
            });
        }
        Ok(OcrStatus {
            readiness: self.ocr_readiness(),
            pages: out,
        })
    }

    /// Whether the engine loads and which language files are present.
    ///
    /// Loading the library is a loader call and a folder read, no rendering and no
    /// recognition, so this is cheap enough to run on every [`Session::ocr_status`].
    #[must_use]
    pub fn ocr_readiness(&self) -> OcrReadiness {
        let shipped = crate::ocr::OcrLanguage::shipped();
        match crate::ocr::Engine::open_default() {
            Ok(engine) => {
                let mut missing_reason: Option<String> = None;
                let languages: Vec<OcrLanguageStatus> = shipped
                    .iter()
                    .map(|language| {
                        let file = format!("{}.traineddata", language.code());
                        let absent = engine.missing_language_files(language.code());
                        if !absent.is_empty() && missing_reason.is_none() {
                            missing_reason = Some(match engine.data_dir() {
                                Some(dir) => format!("{file} is missing from {}", dir.display()),
                                None => format!("{file} is missing and no data folder was found"),
                            });
                        }
                        OcrLanguageStatus {
                            code: language.code().to_string(),
                            file,
                            present: absent.is_empty(),
                        }
                    })
                    .collect();
                OcrReadiness {
                    available: true,
                    engine: engine
                        .library_path()
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned()),
                    data_dir: engine.data_dir().map(|dir| dir.display().to_string()),
                    languages,
                    reason: missing_reason,
                }
            }
            Err(err) => OcrReadiness {
                available: false,
                engine: None,
                data_dir: None,
                languages: shipped
                    .iter()
                    .map(|language| OcrLanguageStatus {
                        code: language.code().to_string(),
                        file: format!("{}.traineddata", language.code()),
                        present: false,
                    })
                    .collect(),
                reason: Some(err.to_string()),
            },
        }
    }

    /// Recognises one page and writes the invisible text layer into the file.
    ///
    /// A page that already extracts text, or already carries a layer, is left
    /// alone: the run reports which and costs nothing. On success the session
    /// reopens the file, so [`Session::page_words`], [`Session::page_chars`],
    /// [`Session::search`] and [`Session::edit_page_text`] see the new text
    /// immediately, with no other change anywhere in the app.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::PageOutOfRange`] for a bad page index, and
    /// [`AppError::Ocr`] when the engine is missing or cannot start (the message
    /// names the missing DLL or language file), or [`AppError::OcrLayer`] when
    /// the layer cannot be written.
    pub fn ocr_page(&mut self, page: usize, languages: &[String]) -> Result<OcrPageReport, AppError> {
        let started = std::time::Instant::now();
        self.check_page(page)?;
        self.editable()?;
        // OCR writes its text layer into the handout, so this is a write path like any
        // other and it goes through the same gate. The copy is taken here, before the
        // recognition work, so a store that cannot keep one refuses the run before it
        // spends a minute recognising pages it could not save.
        crate::safety::guard(&self.path)?;
        let chosen = crate::ocr::parse_languages(languages)?;
        let language_string = crate::ocr::language_string(&chosen);

        let page_text = extract_page_text(self.doc.pdfium_document(), page)?;
        if !crate::ocr::page_needs_ocr(&page_text) {
            return Ok(self.ocr_report(page, OcrOutcome::AlreadyHasText, 0, 0.0, &language_string, started, None));
        }
        let markers = crate::pdf::ocr_layer::markers_for(&self.path)?;
        if markers.get(page).cloned().flatten().is_some() {
            return Ok(self.ocr_report(page, OcrOutcome::AlreadyRecognised, 0, 0.0, &language_string, started, None));
        }

        let engine = crate::ocr::Engine::open_default()?;
        let (page_width, page_height) = self.doc.page_size(page)?;
        let target_width = ((page_width / 72.0) * DEFAULT_OCR_DPI as f32).round() as u32;
        let rendered = self.doc.render_page(page, target_width.clamp(200, MAX_RENDER_WIDTH_PX))?;
        let hocr_text = engine.recognise(
            &crate::ocr::Image {
                width: rendered.width_px,
                height: rendered.height_px,
                rgba: &rendered.rgba,
            },
            &language_string,
            DEFAULT_OCR_DPI,
        )?;
        let recognition = crate::ocr::recognition_from_hocr(
            &hocr_text,
            (rendered.width_px, rendered.height_px),
            (page_width, page_height),
            crate::ocr::DEFAULT_MIN_CONFIDENCE,
        );
        if recognition.words.is_empty() {
            return Ok(self.ocr_report(page, OcrOutcome::NoWords, 0, 0.0, &language_string, started, None));
        }

        let layer_words: Vec<crate::pdf::ocr_layer::LayerWord> = recognition
            .words
            .iter()
            .map(|word| crate::pdf::ocr_layer::LayerWord {
                text: word.text.clone(),
                bbox: word.bbox,
            })
            .collect();
        crate::pdf::ocr_layer::write_layer(&self.path, page, &layer_words, &language_string)?;

        // The file changed under the open document: reopen it so every reader in
        // the app (text, search, editing, rendering) sees the new text layer.
        self.doc = Document::open(&self.render_path)?;
        self.file_hash = hash_file(&self.path)?;
        self.page_text_cache = doc::PageTextCache::new();
        // The page text changed, so the search index no longer describes this file.
        let pages = self.page_count();
        self.search_index = SearchIndex::new(pages);

        Ok(self.ocr_report(
            page,
            OcrOutcome::Recognised,
            layer_words.len(),
            recognition.mean_confidence,
            &language_string,
            started,
            None,
        ))
    }

    /// Recognises every page that needs it, reporting each one as it finishes.
    ///
    /// `on_page` is called after each page, so the UI can show progress without
    /// waiting for the document. A page that fails does not stop the run; its
    /// report carries the reason.
    ///
    /// # Errors
    ///
    /// Only when the document itself cannot be inspected. Per-page failures are
    /// reported in the result.
    pub fn ocr_document(
        &mut self,
        languages: &[String],
        max_pages: Option<usize>,
        on_page: &mut dyn FnMut(&OcrPageReport),
    ) -> Result<OcrDocumentReport, AppError> {
        let started = std::time::Instant::now();
        let limit = max_pages.unwrap_or(self.page_count()).min(self.page_count());
        let mut pages = Vec::with_capacity(limit);
        let (mut recognised, mut skipped, mut failed) = (0usize, 0usize, 0usize);
        for page in 0..limit {
            let report = match self.ocr_page(page, languages) {
                Ok(report) => report,
                Err(err) => self.ocr_report(
                    page,
                    OcrOutcome::Failed,
                    0,
                    0.0,
                    &crate::ocr::language_string(&crate::ocr::parse_languages(languages).unwrap_or_default()),
                    std::time::Instant::now(),
                    Some(err.to_string()),
                ),
            };
            match report.outcome {
                OcrOutcome::Recognised => recognised += 1,
                OcrOutcome::AlreadyHasText | OcrOutcome::AlreadyRecognised | OcrOutcome::NoWords => {
                    skipped += 1;
                }
                OcrOutcome::Failed => failed += 1,
            }
            on_page(&report);
            pages.push(report);
        }
        Ok(OcrDocumentReport {
            pages,
            recognised,
            skipped,
            failed,
            elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }

    fn ocr_report(
        &self,
        page: usize,
        outcome: OcrOutcome,
        words: usize,
        mean_confidence: f32,
        languages: &str,
        started: std::time::Instant,
        error: Option<String>,
    ) -> OcrPageReport {
        OcrPageReport {
            page_index: page,
            outcome,
            words,
            mean_confidence,
            languages: languages.to_string(),
            elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            error,
        }
    }

    fn check_page(&self, page: usize) -> Result<(), AppError> {
        if page >= self.page_count() {
            return Err(AppError::PageOutOfRange(page));
        }
        Ok(())
    }
}

fn hash_file(path: &Path) -> Result<FileHash, AppError> {
    let bytes = std::fs::read(path).map_err(PdfError::Io)?;
    Ok(sha256_hex(&bytes))
}

fn sha256_hex(bytes: &[u8]) -> FileHash {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn encode_rgba_png(width_px: u32, height_px: u32, rgba: &[u8]) -> Result<Vec<u8>, AppError> {
    let expected_len = usize::try_from(width_px)
        .ok()
        .and_then(|w| usize::try_from(height_px).ok().and_then(|h| w.checked_mul(h)))
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| AppError::Png("image dimensions overflow buffer size".to_owned()))?;
    if rgba.len() != expected_len {
        return Err(AppError::Png(format!(
            "RGBA buffer length mismatch: expected {expected_len}, got {}",
            rgba.len()
        )));
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width_px, height_px);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|err| AppError::Png(err.to_string()))?;
        writer
            .write_image_data(rgba)
            .map_err(|err| AppError::Png(err.to_string()))?;
        writer
            .finish()
            .map_err(|err| AppError::Png(err.to_string()))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::model::ModelError;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Result<Self, std::io::Error> {
            let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = env::temp_dir().join(format!(
                "rustynotes_app_test_{label}_{}_{nanos}_{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&path)?;
            Ok(Self { path })
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn open_handout_copy(
        label: &str,
        test_name: &str,
    ) -> Result<Option<(TempDir, PathBuf, Session)>, Box<dyn std::error::Error>> {
        let Some(source_path) = env::var_os("PDF_TEXT_TEST_FILE") else {
            eprintln!("skipping {test_name}: PDF_TEXT_TEST_FILE is unset");
            return Ok(None);
        };
        let source = PathBuf::from(source_path);
        let dir = TempDir::new(label)?;
        let file_name = source
            .file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("handout.pdf"));
        let copied = dir.path().join(file_name);
        fs::copy(&source, &copied)?;
        let (session, warning) = Session::open(&copied)?;
        assert!(warning.is_none(), "expected no hash warning on fresh copy");
        Ok(Some((dir, copied, session)))
    }

    fn sample_draft(page_index: usize, kind: NoteKind, tag: Option<&str>, body: &str) -> NoteDraft {
        NoteDraft {
            page_index,
            word_index: 0,
            line_index: 0,
            bbox: BBox {
                x0: 72.0,
                y0: 700.0,
                x1: 140.0,
                y1: 716.0,
            },
            word_text: "lecture".to_owned(),
            context_before: "intro".to_owned(),
            context_after: "notes".to_owned(),
            kind,
            tag: tag.map(str::to_owned),
            body: body.to_owned(),
        }
    }

    /// A real 2x2 RGBA PNG: (255,0,0,255), (0,255,0,128), (0,0,255,255), (255,255,255,0).
    const PNG_2X2_HEX: &str = "\
    89504e470d0a1a0a0000000d494844520000000200000002080600000072b60d\
    240000001749444154789c05c101010000008220a6f7dc402443550e43d30879\
    2e42a5360000000049454e44ae426082";

    fn png_bytes() -> Vec<u8> {
        assert_eq!(PNG_2X2_HEX.len() % 2, 0, "odd number of hex digits");
        (0..PNG_2X2_HEX.len())
            .step_by(2)
            .map(|start| {
                u8::from_str_radix(&PNG_2X2_HEX[start..start + 2], 16).expect("test hex is valid")
            })
            .collect()
    }

    fn bbox(x0: f32, y0: f32, x1: f32, y1: f32) -> BBox {
        BBox { x0, y0, x1, y1 }
    }

    /// Two plain 612 x 792 pt pages, written into `dir`, so a mark can be moved from
    /// one page to the other.
    fn two_page_pdf(dir: &Path) -> PathBuf {
        two_page_pdf_as(dir, "two-pages.pdf", "")
    }

    /// The same two pages under a chosen name, with `marker` in the page text.
    ///
    /// Two of these written with different markers are two valid PDFs of the same
    /// shape and different bytes, which is what a handout replaced from outside the
    /// app looks like from the session's side.
    fn two_page_pdf_as(dir: &Path, file_name: &str, marker: &str) -> PathBuf {
        use lopdf::{dictionary, Dictionary, Document as LopdfDocument, Object, Stream};

        let mut doc = LopdfDocument::with_version("1.5");
        let font = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let mut fonts = Dictionary::new();
        fonts.set("F1", Object::Reference(font));
        let mut resources = Dictionary::new();
        resources.set("Font", Object::Dictionary(fonts));
        let resources = doc.add_object(Object::Dictionary(resources));

        let contents: Vec<_> = ["Page one", "Page two"]
            .iter()
            .map(|text| {
                let body = format!("BT /F1 24 Tf 72 700 Td ({text} {marker}) Tj ET").into_bytes();
                let mut stream = Stream::new(Dictionary::new(), body);
                let length = stream.content.len() as i64;
                stream.dict.set("Length", Object::Integer(length));
                doc.add_object(Object::Stream(stream))
            })
            .collect();

        let pages = doc.new_object_id();
        let mut kids = Vec::new();
        for content in &contents {
            let page = doc.new_object_id();
            doc.objects.insert(
                page,
                Object::Dictionary(dictionary! {
                    "Type" => "Page",
                    "Parent" => Object::Reference(pages),
                    "Contents" => Object::Reference(*content),
                    "Resources" => Object::Reference(resources),
                    "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
                }),
            );
            kids.push(Object::Reference(page));
        }
        doc.objects.insert(
            pages,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => kids,
                "Count" => 2,
            }),
        );
        let catalog = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages),
        });
        doc.trailer.set("Root", Object::Reference(catalog));

        let path = dir.join(file_name);
        doc.save(&path).expect("the fixture saves");
        path
    }

    fn session_with_two_pages(label: &str) -> Result<(TempDir, Session), Box<dyn std::error::Error>> {
        let dir = TempDir::new(label)?;
        let path = two_page_pdf(dir.path());
        let (session, warning) = Session::open(&path)?;
        assert!(warning.is_none(), "expected no hash warning on a fresh fixture");
        assert_eq!(session.page_count(), 2, "the fixture has two pages");
        Ok((dir, session))
    }

    #[test]
    fn accepting_a_hash_warning_brings_the_notes_back_and_stops_the_warning() -> TestResult {
        let dir = TempDir::new("hash_accept")?;
        let path = two_page_pdf_as(dir.path(), "handout.pdf", "first version");

        let (mut session, warning) = Session::open(&path)?;
        assert!(warning.is_none(), "a file nobody has touched yet has no warning");
        session.insert_note(
            sample_draft(0, NoteKind::Highlight, Some("exam"), "the shunt runs right to left"),
            1_700_000_000,
        )?;
        assert_eq!(session.notes_for_page(0)?.len(), 1);
        let first_hash = session.file_hash().to_string();
        drop(session);

        // Something outside the app puts a new version of the handout in place.
        let replaced = two_page_pdf_as(dir.path(), "handout.pdf", "second version");
        assert_ne!(hash_file(&replaced)?, first_hash, "the fixture really is new bytes");

        let (mut reopened, warning) = Session::open(&replaced)?;
        let warning = warning.expect("a replaced file raises the warning");
        assert_eq!(warning.stored, first_hash);
        assert_eq!(warning.current, reopened.file_hash().to_string());
        assert!(
            reopened.notes_for_page(0)?.is_empty(),
            "before accepting, the page looks empty while the rows are still on disk"
        );

        let report = reopened.accept_hash_change()?;
        assert_eq!(report.moved, 1, "the note moved to the current hash");
        assert_eq!(report.from, vec![first_hash.clone()], "it came from the hash it was drawn on");
        assert_eq!(report.already_here, 0, "nothing was filed under the new hash yet");
        assert_eq!(report.file_hash, reopened.file_hash().to_string());
        let notes = reopened.notes_for_page(0)?;
        assert_eq!(notes.len(), 1, "the note is back on the page it was written on");
        assert_eq!(notes[0].body, "the shunt runs right to left");
        assert_eq!(notes[0].anchor.page_index, 0);
        drop(reopened);

        let (again, warning) = Session::open(&replaced)?;
        assert!(
            warning.is_none(),
            "accepting it stops the warning repeating: {warning:?}"
        );
        assert_eq!(again.notes_for_page(0)?.len(), 1, "and the note is still there");
        Ok(())
    }

    #[test]
    fn a_note_written_after_the_replacement_joins_the_old_one_instead_of_replacing_it() -> TestResult {
        let dir = TempDir::new("hash_accept_merge")?;
        let path = two_page_pdf_as(dir.path(), "handout.pdf", "first version");

        let (mut session, _warning) = Session::open(&path)?;
        session.insert_note(
            sample_draft(0, NoteKind::Highlight, None, "marked on the first version"),
            1_700_000_000,
        )?;
        drop(session);

        let replaced = two_page_pdf_as(dir.path(), "handout.pdf", "second version");
        let (mut reopened, warning) = Session::open(&replaced)?;
        assert!(warning.is_some());
        // With the warning still up, a note is written on the version now on screen and
        // is filed under the new hash. Accepting must not lose either note.
        reopened.insert_note(
            sample_draft(0, NoteKind::Question, None, "asked on the second version"),
            1_700_000_100,
        )?;

        let report = reopened.accept_hash_change()?;
        assert_eq!(report.moved, 1, "only the older note had to move");
        assert_eq!(report.already_here, 1, "one note was already under the new hash");

        let notes = reopened.notes_for_page(0)?;
        assert_eq!(notes.len(), 2, "both notes are on the page");
        let bodies: Vec<&str> = notes.iter().map(|note| note.body.as_str()).collect();
        assert!(bodies.contains(&"marked on the first version"));
        assert!(bodies.contains(&"asked on the second version"));
        Ok(())
    }

    #[test]
    fn moving_an_image_mark_changes_its_page_and_keeps_its_bytes() -> TestResult {
        let (_dir, mut session) = session_with_two_pages("move_image")?;
        let data = png_bytes();
        let image = session.add_image(0, bbox(72.0, 600.0, 172.0, 660.0), data.clone(), 1_790_000_000)?;

        let moved = session.move_image_mark(
            image.id,
            1,
            bbox(300.0, 400.0, 500.0, 500.0),
            1_790_000_500,
        )?;

        assert_eq!(moved.id, image.id);
        assert_eq!(moved.page_index, 1, "the mark is now on the page it was moved to");
        assert_eq!(moved.bbox, bbox(300.0, 400.0, 500.0, 500.0));
        assert_eq!(moved.data, data, "the bytes are the picture and must not change");
        assert_eq!(moved.created_at, image.created_at, "moving is not re-placing");
        assert_eq!(moved.updated_at, 1_790_000_500);

        assert!(
            session.images_for_page(0)?.is_empty(),
            "the old page no longer carries the mark"
        );
        let on_new_page = session.images_for_page(1)?;
        assert_eq!(on_new_page.len(), 1);
        assert_eq!(on_new_page[0].id, image.id);
        assert_eq!(on_new_page[0].bbox, bbox(300.0, 400.0, 500.0, 500.0));
        assert_eq!(on_new_page[0].data, data);
        Ok(())
    }

    #[test]
    fn a_refused_image_move_changes_nothing() -> TestResult {
        let (_dir, mut session) = session_with_two_pages("move_image_refused")?;
        let data = png_bytes();
        let original = bbox(72.0, 600.0, 172.0, 660.0);
        let image = session.add_image(0, original, data.clone(), 1_790_000_000)?;

        let off_page = session
            .move_image_mark(image.id, 1, bbox(500.0, 700.0, 700.0, 760.0), 1_790_000_500)
            .expect_err("a box past the page edge is refused");
        let message = off_page.to_string();
        assert!(
            message.contains("outside page 1") && message.contains("612"),
            "the message names the page and its size: {message}"
        );

        let past_end = session
            .move_image_mark(image.id, 7, original, 1_790_000_500)
            .expect_err("a page the document does not have is refused");
        assert_eq!(past_end.to_string(), "page 7 out of range");

        let untouched = session.images_for_page(0)?;
        assert_eq!(untouched.len(), 1, "a refused move leaves the mark where it was");
        assert_eq!(untouched[0].page_index, 0);
        assert_eq!(untouched[0].bbox, original);
        assert_eq!(untouched[0].updated_at, image.updated_at);
        assert_eq!(untouched[0].data, data);
        assert!(session.images_for_page(1)?.is_empty());
        Ok(())
    }

    #[test]
    fn a_text_box_moves_across_pages_and_a_box_off_the_page_is_refused() -> TestResult {
        let (_dir, mut session) = session_with_two_pages("move_box")?;
        let original = bbox(72.0, 700.0, 240.0, 720.0);
        let text_box = session.add_box(
            0,
            original,
            "carry me over".to_owned(),
            [0, 0, 0],
            12.0,
            1_790_000_000,
        )?;

        let moved = session.move_box_mark(text_box.id, 1, bbox(90.0, 500.0, 300.0, 520.0), 1_790_000_500)?;
        assert_eq!(moved.page_index, 1);
        assert_eq!(moved.bbox, bbox(90.0, 500.0, 300.0, 520.0));
        assert_eq!(moved.text, "carry me over", "the words come with the box");
        assert_eq!(moved.font_size, 12.0);
        assert_eq!(moved.created_at, text_box.created_at);
        assert!(session.boxes_for_page(0)?.is_empty());
        assert_eq!(session.boxes_for_page(1)?.len(), 1);

        let off_page = session
            .move_box_mark(text_box.id, 0, bbox(0.0, 0.0, 900.0, 40.0), 1_790_000_900)
            .expect_err("a box wider than the page is refused");
        let message = off_page.to_string();
        assert!(
            message.contains("outside page 0") && message.contains("612"),
            "the message names the page and its size: {message}"
        );

        let still_on_its_page = session.boxes_for_page(1)?;
        assert_eq!(still_on_its_page.len(), 1, "a refused move leaves the box where it was");
        assert_eq!(still_on_its_page[0].bbox, bbox(90.0, 500.0, 300.0, 520.0));
        assert_eq!(still_on_its_page[0].updated_at, 1_790_000_500);
        assert!(session.boxes_for_page(0)?.is_empty());
        Ok(())
    }

    #[test]
    fn open_real_handout_caches_sizes_and_hashes_sha256() -> TestResult {
        let Some((_dir, _copied, session)) =
            open_handout_copy("open", "open_real_handout_caches_sizes_and_hashes_sha256")?
        else {
            return Ok(());
        };

        assert!(session.page_count() > 0, "expected at least one page");
        assert_eq!(session.page_sizes().len(), session.page_count());
        for (idx, size) in session.page_sizes().iter().enumerate() {
            assert_eq!(size.index, idx);
            assert!(size.width.is_finite() && size.width > 0.0);
            assert!(size.height.is_finite() && size.height > 0.0);
        }

        let hash = session.file_hash();
        assert_eq!(hash.len(), 64, "SHA-256 hex digest must be 64 characters");
        assert!(
            hash.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "file_hash must be lowercase hex, got {hash:?}"
        );
        Ok(())
    }

    #[test]
    fn page_words_on_text_page_returns_sane_words_and_bboxes() -> TestResult {
        let Some((_dir, _copied, session)) =
            open_handout_copy("words", "page_words_on_text_page_returns_sane_words_and_bboxes")?
        else {
            return Ok(());
        };

        let mut found_text_page = None;
        for page_index in 0..session.page_count() {
            let page_words = session.page_words(page_index)?;
            if page_words.has_text_layer && !page_words.words.is_empty() {
                found_text_page = Some(page_words);
                break;
            }
        }

        let page = found_text_page.ok_or("no page with a text layer found in test handout")?;
        assert!(page.has_text_layer);
        assert!(page.width.is_finite() && page.width > 0.0);
        assert!(page.height.is_finite() && page.height > 0.0);
        for word in &page.words {
            assert!(!word.text.is_empty(), "extracted word text must not be empty");
            let b = word.bbox;
            assert!(
                b.x0.is_finite() && b.y0.is_finite() && b.x1.is_finite() && b.y1.is_finite(),
                "word bbox coordinates must be finite: {b:?}"
            );
            assert!(b.x0 < b.x1, "expected x0 < x1, got {b:?}");
            assert!(b.y0 < b.y1, "expected y0 < y1, got {b:?}");
        }

        let oob = session.page_words(session.page_count());
        assert!(matches!(oob, Err(AppError::PageOutOfRange(_))));
        Ok(())
    }

    #[test]
    fn page_png_encodes_valid_png_varies_by_width_and_rejects_zero() -> TestResult {
        let Some((_dir, _copied, session)) = open_handout_copy(
            "png",
            "page_png_encodes_valid_png_varies_by_width_and_rejects_zero",
        )?
        else {
            return Ok(());
        };

        let small = session.page_png(0, 400)?;
        let large = session.page_png(0, 800)?;

        assert!(
            small.starts_with(&PNG_SIGNATURE),
            "expected PNG signature for width 400"
        );
        assert!(
            large.starts_with(&PNG_SIGNATURE),
            "expected PNG signature for width 800"
        );
        assert_ne!(
            small.len(),
            large.len(),
            "different render widths should produce different PNG byte lengths"
        );

        let zero = session.page_png(0, 0);
        assert!(
            matches!(zero, Err(AppError::Pdf(PdfError::RenderFailed(0)))),
            "expected RenderFailed(0) for width_px == 0, got {zero:?}"
        );

        let oob = session.page_png(session.page_count(), 400);
        assert!(matches!(oob, Err(AppError::PageOutOfRange(_))));
        Ok(())
    }

    #[test]
    fn page_tile_png_encodes_only_the_tile() -> TestResult {
        let Some((_dir, _copied, session)) = open_handout_copy(
            "tile",
            "page_tile_png_encodes_only_the_tile",
        )?
        else {
            return Ok(());
        };

        let full = session.page_png(0, 400)?;
        let tile = session.page_tile_png(
            0,
            400,
            TileRect {
                x: 0,
                y: 0,
                width: 100,
                height: 80,
            },
        )?;
        assert!(
            tile.png.starts_with(&PNG_SIGNATURE),
            "expected PNG signature for the tile"
        );
        assert_eq!((tile.x, tile.y, tile.width, tile.height), (0, 0, 100, 80));
        assert!(
            tile.png.len() < full.len(),
            "a tile should encode to fewer bytes than the whole page ({} vs {})",
            tile.png.len(),
            full.len()
        );

        /* A tile with no area, and one that starts past the page, are both refused
           rather than answered with a picture of nothing. */
        let empty = session.page_tile_png(
            0,
            400,
            TileRect {
                x: 0,
                y: 0,
                width: 0,
                height: 10,
            },
        );
        assert!(matches!(empty, Err(AppError::Png(_))));
        let outside = session.page_tile_png(
            0,
            400,
            TileRect {
                x: 100_000,
                y: 0,
                width: 10,
                height: 10,
            },
        );
        assert!(matches!(outside, Err(AppError::Png(_))));
        let oob = session.page_tile_png(
            session.page_count(),
            400,
            TileRect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
        );
        assert!(matches!(oob, Err(AppError::PageOutOfRange(_))));
        Ok(())
    }

    #[test]
    fn encoding_a_tile_costs_a_fraction_of_encoding_the_page() -> TestResult {
        /* The page's own encode is what made typing slow, so the number that matters is
           how much of it a tile costs. The buffers are made here rather than read from a
           file: this is about the encoder, not about PDFium. */
        let width: u32 = 1600;
        let height: u32 = 2200;
        let len = usize::try_from(width)? * usize::try_from(height)? * 4;
        let rgba: Vec<u8> = (0..len).map(|at| u8::try_from(at % 251).unwrap_or(0)).collect();
        let page = crate::pdf::RenderedPage {
            width_px: width,
            height_px: height,
            rgba,
        };

        let started = std::time::Instant::now();
        let full = encode_rgba_png(width, height, &page.rgba)?;
        let full_ms = started.elapsed().as_secs_f64() * 1000.0;

        let cut = page
            .tile(TileRect {
                x: 200,
                y: 300,
                width: 1200,
                height: 260,
            })
            .ok_or("a tile inside the page is always cut")?;
        let started = std::time::Instant::now();
        let tile = encode_rgba_png(cut.width_px, cut.height_px, &cut.rgba)?;
        let tile_ms = started.elapsed().as_secs_f64() * 1000.0;

        println!(
            "page {width}x{height}: {full_ms:.1} ms, {} bytes; tile {}x{}: {tile_ms:.1} ms, {} bytes",
            full.len(),
            cut.width_px,
            cut.height_px,
            tile.len()
        );
        assert!(
            tile_ms * 3.0 < full_ms,
            "a tile of one tenth the pixels should encode far faster: page {full_ms:.1} ms, tile {tile_ms:.1} ms"
        );
        Ok(())
    }

    #[test]
    fn note_insert_update_delete_lifecycle() -> TestResult {
        let Some((_dir, _copied, mut session)) =
            open_handout_copy("crud", "note_insert_update_delete_lifecycle")?
        else {
            return Ok(());
        };

        let created_at = 1_700_000_000;
        let updated_at = 1_700_000_500;
        let draft = sample_draft(0, NoteKind::Note, Some("  In Exam  "), "initial note body");
        let inserted = session.insert_note(draft, created_at)?;

        assert_eq!(inserted.anchor.file_hash, session.file_hash());
        assert_eq!(inserted.created_at, created_at);
        assert_eq!(inserted.updated_at, created_at);
        assert_eq!(inserted.tag.as_deref(), Some("in exam"));

        let page_notes = session.notes_for_page(0)?;
        assert_eq!(page_notes.len(), 1);
        assert_eq!(page_notes[0].id, inserted.id);
        assert_eq!(page_notes[0].anchor.file_hash, session.file_hash());
        assert_eq!(page_notes[0].created_at, created_at);
        assert_eq!(page_notes[0].updated_at, created_at);
        assert_eq!(page_notes[0].body, "initial note body");

        let updated = session.update_note(
            inserted.id,
            "revised note body".to_owned(),
            Some("   ".to_owned()),
            updated_at,
        )?;
        assert_eq!(updated.id, inserted.id);
        assert_eq!(updated.body, "revised note body");
        assert_eq!(updated.tag, None);
        assert_eq!(updated.created_at, created_at);
        assert_eq!(updated.updated_at, updated_at);
        assert_eq!(updated.anchor, inserted.anchor);

        let reloaded = session.notes_for_page(0)?;
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].body, "revised note body");
        assert_eq!(reloaded[0].tag, None);
        assert_eq!(reloaded[0].created_at, created_at);
        assert_eq!(reloaded[0].updated_at, updated_at);
        assert_eq!(reloaded[0].anchor, inserted.anchor);

        assert!(session.delete_note(inserted.id)?);
        assert!(session.notes_for_page(0)?.is_empty());

        assert!(!session.delete_note(inserted.id)?);

        let missing_update =
            session.update_note(inserted.id, "nope".to_owned(), None, updated_at + 10);
        assert!(matches!(
            missing_update,
            Err(AppError::Store(StoreError::NotFound(id))) if id == inserted.id
        ));
        Ok(())
    }

    #[test]
    fn invalid_question_draft_is_rejected_without_writing() -> TestResult {
        let Some((_dir, _copied, mut session)) = open_handout_copy(
            "invalid",
            "invalid_question_draft_is_rejected_without_writing",
        )?
        else {
            return Ok(());
        };

        let invalid = sample_draft(0, NoteKind::Question, Some("quiz"), "   \t\n");
        let err = session.insert_note(invalid, 1_700_000_000);
        assert!(
            matches!(
                err,
                Err(AppError::Store(StoreError::Model(ModelError::EmptyBody(
                    NoteKind::Question
                ))))
            ),
            "expected EmptyBody(Question), got {err:?}"
        );
        assert!(session.all_notes()?.is_empty());
        Ok(())
    }

    #[test]
    fn export_writes_different_bytes_and_preserves_input_hash() -> TestResult {
        let Some((dir, copied, mut session)) = open_handout_copy(
            "export",
            "export_writes_different_bytes_and_preserves_input_hash",
        )?
        else {
            return Ok(());
        };

        let input_bytes_before = fs::read(&copied)?;
        let hash_before = sha256_hex(&input_bytes_before);
        assert_eq!(hash_before, session.file_hash());

        let draft = sample_draft(0, NoteKind::Note, Some("export"), "Export check note");
        session.insert_note(draft, 1_700_000_000)?;

        let output_path = dir.path().join("exported.pdf");
        let report = session.export(&output_path)?;
        assert_eq!(report.annotations_written, 1);
        assert_eq!(report.pages_touched, 1);

        let output_bytes = fs::read(&output_path)?;
        let input_bytes_after = fs::read(&copied)?;
        let hash_after = sha256_hex(&input_bytes_after);

        assert_ne!(output_bytes, input_bytes_after);
        assert_eq!(hash_after, hash_before);
        assert_eq!(hash_after, session.file_hash());
        Ok(())
    }

    #[test]
    fn real_handout_edit_rewrites_the_page() -> Result<(), Box<dyn std::error::Error>> {
        let Some(source) = std::env::var_os("PDF_TEXT_TEST_FILE") else {
            eprintln!("skipping real_handout_edit_rewrites_the_page: PDF_TEXT_TEST_FILE is unset");
            return Ok(());
        };
        let dir = std::env::temp_dir().join(format!("rustynotes_edit_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let copy = dir.join("handout.pdf");
        std::fs::copy(&source, &copy)?;

        let needle = "Most prevalent surgical emergency";
        let replacement = "Most common surgical emergency";

        let (mut session, _warning) = Session::open(&copy)?;
        let chars = session.page_chars(0)?;
        let text: String = chars.iter().map(|c| c.text.as_str()).collect();
        let at = text.find(needle).ok_or("needle not found in the page text")?;
        let start = text[..at].chars().count();
        let end = start + needle.chars().count();

        let report = session.edit_page_text(0, start, end, replacement)?;
        assert_eq!(report.old_text, needle);
        assert!(!report.used_fallback, "this line should be editable in its own font");
        assert!(report.rect_new[2] > report.rect_new[0]);
        drop(session);

        let (reopened, _warning) = Session::open(&copy)?;
        let words = reopened.page_words(0)?;
        let joined = words
            .words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(joined.contains(replacement), "the new text is not in the page text");
        assert!(!joined.contains("Most prevalent"), "the old text is still in the page text");

        std::fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    /// The one place a text edit reaches the disk keeps a copy of the file first.
    ///
    /// `edit_page_text`, `edit_page_text_batch` and `delete_page_text` all hand their
    /// bytes to `write_document`, so this covers the three of them: a session that
    /// writes through it leaves the file as it was in the version store.
    #[test]
    fn a_text_edit_keeps_the_file_it_changes() -> TestResult {
        if env::var_os("PDFIUM_DLL").is_none() {
            let usual = Path::new("/tmp/pdfium/lib/libpdfium.so");
            if usual.exists() {
                env::set_var("PDFIUM_DLL", usual);
            }
        }
        let dir = TempDir::new("write_gate")?;
        let store = dir.path().join("versions");
        crate::safety::configure(&store);
        crate::safety::begin_session();

        let handout = dir.path().join("Cardio.pdf");
        let original = build_one_page_pdf();
        fs::write(&handout, &original)?;

        let (mut session, _warning) = Session::open(&handout)?;
        session.write_document(b"%PDF-1.5 rewritten by the test")?;
        assert_eq!(
            fs::read(&handout)?,
            b"%PDF-1.5 rewritten by the test".to_vec(),
            "the write went through"
        );

        let versions = crate::safety::versions_for(&handout)?;
        assert_eq!(versions.len(), 1, "the file as it was is kept");
        assert_eq!(fs::read(&versions[0].path)?, original);
        assert!(versions[0].id.ends_with("Cardio.pdf"), "{}", versions[0].id);

        // A second write in the same session does not add another copy.
        session.write_document(b"%PDF-1.5 rewritten twice")?;
        assert_eq!(crate::safety::versions_for(&handout)?.len(), 1);
        Ok(())
    }

    /// A one-page PDF with a text layer, for tests that need a document to open.
    fn build_one_page_pdf() -> Vec<u8> {
        use lopdf::{dictionary, Document, Object, Stream};

        let mut doc = Document::with_version("1.5");
        let font = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let pages_id = doc.new_object_id();
        let content = doc.add_object(Stream::new(
            dictionary! {},
            b"BT /F1 18 Tf 72 720 Td (Page 0) Tj ET".to_vec(),
        ));
        let page = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => Object::Reference(pages_id),
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! {
                "Font" => dictionary! { "F1" => Object::Reference(font) },
            },
            "Contents" => Object::Reference(content),
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page)],
                "Count" => 1,
            }),
        );
        let catalog = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        });
        doc.trailer.set("Root", Object::Reference(catalog));
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("fixture saves");
        bytes
    }

    /// Editing a title on a deck whose fonts are Type0 subsets must not take any
    /// other word with it, and the replacement has to be in the page afterwards.
    #[test]
    fn editing_a_title_keeps_every_other_word_on_the_page() -> Result<(), Box<dyn std::error::Error>> {
        let Some(source) = std::env::var_os("PDF_CHEST_TEST_FILE") else {
            eprintln!("skipping editing_a_title_keeps_every_other_word_on_the_page: PDF_CHEST_TEST_FILE is unset");
            return Ok(());
        };
        let dir = std::env::temp_dir().join(format!("rustynotes_chest_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let copy = dir.join("chest.pdf");
        std::fs::copy(&source, &copy)?;

        let (before_session, _warning) = Session::open(&copy)?;
        let before: Vec<String> = before_session
            .page_words(0)?
            .words
            .iter()
            .map(|w| w.text.clone())
            .collect();
        drop(before_session);

        let needle = "Chest Trauma";
        let replacement = "Chest Trauma TEST";
        let (mut session, _warning) = Session::open(&copy)?;
        let chars = session.page_chars(0)?;
        let text: String = chars.iter().map(|c| c.text.as_str()).collect();
        let at = text.find(needle).ok_or("needle not found in the page text")?;
        let start = text[..at].chars().count();
        let end = start + needle.chars().count();
        let report = session.edit_page_text(0, start, end, replacement)?;
        assert_eq!(report.old_text, needle, "the run must decode to what was selected");
        drop(session);

        let (reopened, _warning) = Session::open(&copy)?;
        let after: Vec<String> = reopened
            .page_words(0)?
            .words
            .iter()
            .map(|w| w.text.clone())
            .collect();
        let joined = after.join(" ");
        assert!(joined.contains(replacement), "the replacement is not in the page text");
        let missing: Vec<&String> = before
            .iter()
            .filter(|w| w.as_str() != "Chest" && w.as_str() != "Trauma")
            .filter(|w| !joined.contains(w.as_str()))
            .collect();
        assert!(missing.is_empty(), "the edit lost these words: {missing:?}");
        assert_eq!(
            after.len(),
            before.len() + 1,
            "one word should have been added and none removed"
        );

        std::fs::remove_dir_all(&dir).ok();
        Ok(())
    }
}

#[cfg(test)]
mod notes_text_tests {
    /* The notes text file: what the whole-document view saves.
     *
     * The formatter is a free function, so these run without a PDF and without
     * PDFium. The file's shape is what a person reads or prints, so it is checked
     * line by line rather than by looking for fragments.
     */

    use super::*;

    fn note_at(page: usize, kind: NoteKind, body: &str, tag: Option<&str>, word: &str) -> Note {
        Note {
            id: 1,
            kind,
            tag: tag.map(ToOwned::to_owned),
            body: body.to_owned(),
            anchor: Anchor {
                file_hash: "ab".repeat(32),
                page_index: page,
                word_index: 3,
                line_index: 1,
                bbox: BBox {
                    x0: 60.0,
                    y0: 700.0,
                    x1: 140.0,
                    y1: 714.0,
                },
                word_text: word.to_owned(),
                context_before: String::new(),
                context_after: String::new(),
            },
            created_at: 1_766_410_800,
            updated_at: 1_766_410_800,
        }
    }

    #[test]
    fn the_file_names_the_handout_and_holds_every_note() {
        let notes = vec![
            note_at(0, NoteKind::Note, "the definition", Some("exam"), "Neutrophilic"),
            note_at(2, NoteKind::Question, "why does the pain stop?", None, "Rovsing's"),
        ];
        let text = notes_text("handout.pdf", "/tmp/handout.pdf", 12, &notes, 0, 11);
        let lines: Vec<&str> = text.lines().collect();

        assert_eq!(lines[0], "Notes for handout.pdf");
        assert_eq!(lines[1], "/tmp/handout.pdf");
        assert_eq!(lines[2], "pages 1-12 of 12");
        assert_eq!(lines[3], "2 notes");
        assert_eq!(lines[4], "");
        assert_eq!(lines[5], "page 1  note  tag: exam");
        assert_eq!(lines[6], "  word: Neutrophilic");
        assert_eq!(lines[7], "  the definition");
        assert_eq!(lines[8], "");
        assert_eq!(lines[9], "page 3  question");
        assert_eq!(lines[10], "  word: Rovsing's");
        assert_eq!(lines[11], "  why does the pain stop?");
        assert_eq!(lines.len(), 12);
        assert!(text.ends_with("stop?\n"), "ends on the last line of the last note");
    }

    #[test]
    fn one_note_reads_as_one_note_and_an_empty_document_says_zero() {
        let one = notes_text(
            "a.pdf",
            "/tmp/a.pdf",
            1,
            &[note_at(0, NoteKind::Highlight, "the pearl", None, "Gangrenous")],
            0,
            0,
        );
        assert!(one.contains("\n1 note\n"));

        let none = notes_text("a.pdf", "/tmp/a.pdf", 4, &[], 0, 3);
        assert!(none.contains("\n0 notes\n"));
        assert!(none.ends_with("0 notes\n"));
    }

    #[test]
    fn a_multi_line_body_keeps_its_lines_under_the_note() {
        let text = notes_text(
            "a.pdf",
            "/tmp/a.pdf",
            2,
            &[note_at(1, NoteKind::Note, "first line\nsecond line", None, "word")],
            0,
            1,
        );
        assert!(text.contains("  first line\n  second line\n"), "{text}");
    }
}
