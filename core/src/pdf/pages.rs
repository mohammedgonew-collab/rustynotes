//! Page tools: rotate, delete, reorder, extract, split and insert pages.
//!
//! These are the structural operations of the app, and a wrong one ruins the
//! handout it touches, so every function here follows the same rule as
//! [`crate::pdf::compress`]: the new file is built in memory, written to a
//! temporary file beside the destination, reopened, and compared against what
//! the operation promised. Only a result that passes every check is renamed into
//! place. A result that does not is deleted and the caller gets the reason.
//!
//! What every check covers, on the written file, read back through `PDFium`:
//!
//! * the page count, and the displayed width and height of every page;
//! * the rotation a reader applies to every page;
//! * the text of every page, word by word, against the page it came from;
//! * the annotations on every page, and that each one still resolves.
//!
//! What the structural checks cover, on the same bytes re-parsed with `lopdf`:
//!
//! * the page tree: one `/Pages` node, a `/Count` that matches, and every page's
//!   `/Parent` pointing at it;
//! * no reference anywhere in the file still points at a page that was removed;
//! * every outline item and named destination resolves to a page that exists,
//!   and no destination still uses an old page number;
//! * every form field resolves, and its page still exists;
//! * `/OpenAction` either still points at a page or is gone.
//!
//! Rotation is written as the page's own `/Rotate` entry, which is the value a
//! reader and a printer apply to the page. It is not a display flag held
//! somewhere outside the file: after `rotate_pages` the page really is rotated,
//! its text layer is extracted in the rotated frame, and any other program that
//! opens the file sees the same page. Annotations and form fields are not
//! rewritten by a rotation, because the format keeps their geometry in the
//! unrotated page space and readers turn them with the page; the report says how
//! many such pages it rotated so the caller can surface that.
//!
//! Bookmarks and named destinations are handled deliberately: an item whose page
//! survives keeps pointing at that page, an item whose page was removed is
//! removed with its children and counted, and a destination that carried an old
//! page *number* is rewritten to the new number. Nothing is left pointing at a
//! page that no longer exists.
//!
//! Every operation writes a new file. The input is only ever read, and an output
//! path that resolves to the input file is refused.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::marks::{ImageMark, InkStroke, RectMark, TextBox};
use crate::model::{BBox, Note, NoteId, PdfPoint};
use crate::store::Store;
use crate::pdf::text::{extract_page_text, TextError};
use crate::pdf::{Document as EngineDocument, PdfError};

/// Guards against cycles in a malformed `/Pages`, `/Outlines` or `/Names` tree.
const MAX_TREE_DEPTH: usize = 64;

/// How far an indirect reference chain may run before it is treated as broken.
const MAX_REF_DEPTH: usize = 64;

/// How far a word box may sit from where the operation said it would be, in
/// points. Extraction of a rotated page rounds to the text matrix, so a
/// perfectly rotated page can still land a fraction of a point off.
const GEOMETRY_TOLERANCE: f32 = 2.0;

/// Keys a page can inherit from its `/Pages` ancestors. A page that loses its
/// ancestors (flattening, extraction) has to carry its own copy of each.
const INHERITED_KEYS: [&[u8]; 4] = [b"MediaBox", b"CropBox", b"Resources", b"Rotate"];

/// Which operation produced a [`PageOpReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PageOp {
    /// Pages turned by a multiple of 90 degrees.
    Rotate,
    /// Pages removed.
    Delete,
    /// Pages put in a new order.
    Reorder,
    /// A subset of pages written to their own file.
    Extract,
    /// One document written as two.
    Split,
    /// Pages copied in from another PDF.
    Insert,
}

impl PageOp {
    /// Short name, for reports and logs.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            PageOp::Rotate => "rotate",
            PageOp::Delete => "delete",
            PageOp::Reorder => "reorder",
            PageOp::Extract => "extract",
            PageOp::Split => "split",
            PageOp::Insert => "insert",
        }
    }
}

/// Everything that can go wrong with a page operation.
///
/// Every variant means the destination file was not created and the input file
/// was not touched.
#[derive(Debug, thiserror::Error)]
pub enum PageOpError {
    /// Reading the input or writing the result failed.
    #[error("could not read or write a file: {0}")]
    Io(#[from] std::io::Error),
    /// The input is not a PDF this module can parse, or its page tree is broken.
    #[error("could not read the PDF: {0}")]
    Parse(String),
    /// The document is encrypted, so its objects cannot be rearranged safely.
    #[error("this PDF is password protected, so its pages cannot be changed here")]
    Encrypted,
    /// No pages were named.
    #[error("no pages were selected")]
    EmptySelection,
    /// A named page does not exist.
    #[error("page {page} is out of range: the document has {count} page(s), numbered from 0")]
    PageOutOfRange {
        /// The page index that was asked for.
        page: usize,
        /// How many pages the document has.
        count: usize,
    },
    /// A reorder did not list every page exactly once.
    #[error(
        "the new page order must list each of the {count} page(s) exactly once; it listed {given} \
         page(s)"
    )]
    NotAPermutation {
        /// Pages in the document.
        count: usize,
        /// Entries in the requested order.
        given: usize,
    },
    /// The operation would leave a document with no pages.
    #[error("a PDF needs at least one page, and this would remove all {count} of them")]
    NoPagesLeft {
        /// Pages the document had.
        count: usize,
    },
    /// The split point does not leave two non-empty documents.
    #[error("split point {at} is outside 1..{count}: both files need at least one page")]
    SplitPoint {
        /// The split point that was asked for.
        at: usize,
        /// Pages in the document.
        count: usize,
    },
    /// A rotation was not a multiple of 90 degrees, or was a whole turn.
    #[error("{0} is not a usable rotation: use a non-zero multiple of 90 degrees")]
    BadRotation(i32),
    /// An output path resolves to a file the operation reads.
    #[error(
        "the output path is the same file as an input; pages are only ever written to a new file"
    )]
    SamePath,
    /// The written file did not match what the operation promised, so it was removed.
    #[error("the result did not match what was asked for ({0}), so nothing was written")]
    Verification(String),
    /// A copy of the file at the output path could not be kept, so nothing was written.
    #[error("{0}")]
    Backup(#[from] crate::safety::BackupError),
    /// `PDFium` could not open the file or read a page.
    #[error("pdfium error: {0}")]
    Pdfium(String),
    /// The note sidecar could not be read or written.
    #[error("note store error: {0}")]
    Store(String),
}

impl From<PdfError> for PageOpError {
    fn from(err: PdfError) -> Self {
        match err {
            PdfError::Io(err) => PageOpError::Io(err),
            other => PageOpError::Pdfium(other.to_string()),
        }
    }
}

impl From<TextError> for PageOpError {
    fn from(err: TextError) -> Self {
        PageOpError::Pdfium(err.to_string())
    }
}

/// One page whose rotation changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct RotationChange {
    /// Page index in the input document.
    pub page: usize,
    /// Rotation before, in degrees clockwise.
    pub before: i32,
    /// Rotation after, in degrees clockwise.
    pub after: i32,
}

/// What one page operation did.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PageOpReport {
    /// Which operation ran.
    pub operation: PageOp,
    /// Pages in the input.
    pub pages_before: usize,
    /// Pages in the written file.
    pub pages_after: usize,
    /// Size of the written file in bytes.
    pub output_bytes: u64,
    /// Where each input page ended up: index in the written file, or `None` when
    /// the page is not in it. For [`PageOp::Insert`] the entries past the input
    /// document's pages are the inserted pages, in their new order.
    pub page_map: Vec<Option<usize>>,
    /// Pages whose rotation changed, with both values.
    pub rotations: Vec<RotationChange>,
    /// Annotations on pages that survived.
    pub annotations_kept: usize,
    /// Annotations that went with removed pages, or that linked to a removed page.
    pub annotations_dropped: usize,
    /// Link annotations still pointing at a page in the written file.
    pub links_kept: usize,
    /// Link annotations removed because their target page was removed.
    pub links_dropped: usize,
    /// Form fields on pages that survived.
    pub form_fields_kept: usize,
    /// Form fields dropped because their page was removed.
    pub form_fields_dropped: usize,
    /// Bookmarks still in the written file.
    pub bookmarks_kept: usize,
    /// Bookmarks removed because their page was removed (children included).
    pub bookmarks_removed: usize,
    /// Bookmarks whose page number was rewritten to the new position.
    pub bookmarks_retargeted: usize,
    /// Objects no longer reachable from the document, dropped from the file.
    pub objects_dropped: usize,
    /// Notes carried over from the input file's sidecar.
    pub notes_carried: usize,
    /// Notes left behind because their page was removed.
    pub notes_dropped: usize,
    /// Notes whose word moved with the page and were re-anchored to it.
    pub notes_moved: usize,
    /// Notes placed by position only, because the word under them was not found.
    pub notes_approximate: usize,
    /// The checks the written file passed, in the order they ran.
    pub checks: Vec<String>,
    /// Things the caller should know about this file, in plain words.
    pub warnings: Vec<String>,
}

/// The two files a split wrote.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SplitReport {
    /// The file holding the pages before the split point.
    pub first: PageOpReport,
    /// The file holding the pages from the split point on.
    pub second: PageOpReport,
}

// ---------------------------------------------------------------------------
// Reading the input
// ---------------------------------------------------------------------------

/// What one page looks like to a reader, as measured through `PDFium`.
#[derive(Debug, Clone)]
struct PageFacts {
    /// Displayed width in points, rotation applied.
    width: f32,
    /// Displayed height in points, rotation applied.
    height: f32,
    /// Rotation in degrees clockwise: 0, 90, 180 or 270.
    rotation: i32,
    /// Every word of the text layer, in reading order.
    words: Vec<String>,
    /// The box of each word, in displayed space.
    boxes: Vec<BBox>,
    /// Every character of the page's text, whitespace left out.
    ///
    /// Rotation does not change what is on the page, but it can change the order
    /// in which an extractor walks the glyphs, so this is what a turned page is
    /// compared on: the same characters, in whatever order they are read now.
    chars: String,
    /// Annotations on the page.
    annots: usize,
    /// Link annotations on the page.
    links: usize,
}

/// A document opened for a page operation, with its pages measured.
struct Source {
    doc: Document,
    page_ids: Vec<ObjectId>,
    facts: Vec<PageFacts>,
}

impl Source {
    fn open(path: &Path) -> Result<Self, PageOpError> {
        let bytes = std::fs::read(path)?;
        let doc = Document::load_mem(&bytes).map_err(|err| PageOpError::Parse(err.to_string()))?;
        if doc.trailer.has(b"Encrypt") {
            return Err(PageOpError::Encrypted);
        }
        let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
        if page_ids.is_empty() {
            return Err(PageOpError::Parse(
                "the document has no pages, so there is nothing to work on".to_string(),
            ));
        }
        let facts = measure(path, &doc, &page_ids)?;
        Ok(Self {
            doc,
            page_ids,
            facts,
        })
    }

    fn page_count(&self) -> usize {
        self.page_ids.len()
    }

    /// Fails when `page` is not a page of this document.
    fn check_page(&self, page: usize) -> Result<(), PageOpError> {
        if page >= self.page_count() {
            return Err(PageOpError::PageOutOfRange {
                page,
                count: self.page_count(),
            });
        }
        Ok(())
    }
}

/// Measures every page of `doc` by reopening the file at `path` through `PDFium`.
fn measure(
    path: &Path,
    doc: &Document,
    page_ids: &[ObjectId],
) -> Result<Vec<PageFacts>, PageOpError> {
    let engine = EngineDocument::open(path)?;
    if engine.page_count() != page_ids.len() {
        return Err(PageOpError::Parse(format!(
            "the file has {} pages but its page tree lists {}",
            engine.page_count(),
            page_ids.len()
        )));
    }
    let pdfium = engine.pdfium_document();
    let mut facts = Vec::with_capacity(page_ids.len());
    for (index, page_id) in page_ids.iter().enumerate() {
        let (width, height) = engine.page_size(index)?;
        let rotation = page_rotation(engine.pdfium_document(), index)?;
        let text = extract_page_text(pdfium, index)?;
        let (annots, links) = annot_counts(doc, *page_id);
        facts.push(PageFacts {
            width,
            height,
            rotation,
            words: text.words.iter().map(|word| word.text.clone()).collect(),
            boxes: text.words.iter().map(|word| word.bbox).collect(),
            chars: text
                .words
                .iter()
                .flat_map(|word| word.text.chars())
                .filter(|ch| !ch.is_whitespace())
                .collect(),
            annots,
            links,
        });
    }
    Ok(facts)
}

/// The rotation a reader applies to `page_index`, in degrees clockwise.
fn page_rotation(
    pdfium: &pdfium_render::prelude::PdfDocument<'_>,
    page_index: usize,
) -> Result<i32, PageOpError> {
    let index = u16::try_from(page_index)
        .map_err(|_| PageOpError::Pdfium(format!("page index {page_index} is too large")))?;
    let page = pdfium
        .pages()
        .get(index)
        .map_err(|err| PageOpError::Pdfium(err.to_string()))?;
    let rotation = page
        .rotation()
        .map_err(|err| PageOpError::Pdfium(err.to_string()))?;
    Ok(rotation.as_degrees() as i32)
}

/// How many annotations, and how many of them links, a page carries.
fn annot_counts(doc: &Document, page_id: ObjectId) -> (usize, usize) {
    let Ok(dict) = doc.get_dictionary(page_id) else {
        return (0, 0);
    };
    let Some(items) = dict
        .get(b"Annots")
        .ok()
        .and_then(|object| resolve(doc, object).ok())
        .and_then(|object| object.as_array().ok())
    else {
        return (0, 0);
    };
    let mut links = 0;
    for item in items {
        let Ok(dict) = resolve(doc, item).and_then(|object| {
            object
                .as_dict()
                .map_err(|err| PageOpError::Parse(err.to_string()))
        }) else {
            continue;
        };
        if matches!(dict.get(b"Subtype").and_then(Object::as_name), Ok(b"Link")) {
            links += 1;
        }
    }
    (items.len(), links)
}

/// Follows indirect references until a direct object is reached.
fn resolve<'a>(doc: &'a Document, object: &'a Object) -> Result<&'a Object, PageOpError> {
    let mut current = object;
    for _ in 0..MAX_REF_DEPTH {
        match current {
            Object::Reference(id) => {
                current = doc
                    .get_object(*id)
                    .map_err(|err| PageOpError::Parse(err.to_string()))?;
            }
            other => return Ok(other),
        }
    }
    Err(PageOpError::Parse(
        "an indirect reference chain is longer than this module follows".to_string(),
    ))
}

/// The page object a destination points at, if it points at one.
///
/// A destination is `[page /XYZ ...]`, where the first entry is either a page
/// object reference or, in files written by careless producers, a page number.
fn destination_page(doc: &Document, dest: &Object) -> Option<DestTarget> {
    let dest = resolve(doc, dest).ok()?;
    let items = dest.as_array().ok()?;
    let first = items.first()?;
    match first {
        Object::Reference(id) => Some(DestTarget::Page(*id)),
        Object::Integer(number) => Some(DestTarget::Number(*number)),
        _ => None,
    }
}

/// What the first entry of a destination names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DestTarget {
    /// The page object itself.
    Page(ObjectId),
    /// A page number as the file wrote it; 1-based in practice, 0-based in some.
    Number(i64),
}

// ---------------------------------------------------------------------------
// The page tree
// ---------------------------------------------------------------------------

/// The object id of the document's single `/Pages` root.
fn pages_root(doc: &Document) -> Result<ObjectId, PageOpError> {
    doc.catalog()
        .map_err(|err| PageOpError::Parse(err.to_string()))?
        .get(b"Pages")
        .and_then(Object::as_reference)
        .map_err(|_| PageOpError::Parse("the document has no /Pages tree".to_string()))
}

/// The value of `key` on the page, or on the nearest `/Pages` ancestor that sets it.
fn inherited_value(
    doc: &Document,
    page_id: ObjectId,
    key: &[u8],
) -> Result<Option<Object>, PageOpError> {
    let mut current = doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|dict| dict.get(b"Parent").ok().and_then(|p| p.as_reference().ok()));
    let mut seen = HashSet::new();
    for _ in 0..MAX_TREE_DEPTH {
        let Some(id) = current else {
            return Ok(None);
        };
        if !seen.insert(id) {
            return Err(PageOpError::Parse("a cycle in the /Pages tree".to_string()));
        }
        let dict = doc
            .get_dictionary(id)
            .map_err(|err| PageOpError::Parse(err.to_string()))?;
        if let Ok(value) = dict.get(key) {
            return Ok(Some(value.clone()));
        }
        current = dict.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
    }
    Err(PageOpError::Parse(
        "the /Pages tree is deeper than this module follows".to_string(),
    ))
}

/// Gives the page its own copy of everything it used to inherit.
///
/// Flattening the tree or lifting a page out of it would otherwise lose a
/// `/MediaBox`, `/Resources` or `/Rotate` that lived on an ancestor node.
fn materialize_inherited(doc: &mut Document, page_id: ObjectId) -> Result<(), PageOpError> {
    let mut additions: Vec<(Vec<u8>, Object)> = Vec::new();
    for key in INHERITED_KEYS {
        let has_own = doc
            .get_dictionary(page_id)
            .map(|dict| dict.has(key))
            .unwrap_or(false);
        if has_own {
            continue;
        }
        if let Some(value) = inherited_value(doc, page_id, key)? {
            additions.push((key.to_vec(), value));
        }
    }
    if additions.is_empty() {
        return Ok(());
    }
    let dict = doc
        .get_dictionary_mut(page_id)
        .map_err(|err| PageOpError::Parse(err.to_string()))?;
    for (key, value) in additions {
        dict.set(key, value);
    }
    Ok(())
}

/// Rewrites the document's page tree as one flat `/Pages` node holding `order`.
///
/// The root keeps its object id, so the catalog and anything else that points at
/// it stay valid. Every page gets its own copy of what it inherited, and the root
/// stops carrying inheritable entries, so no page can pick up a stale `/Rotate`
/// or `/MediaBox` from a node that no longer describes it.
fn flatten_pages(doc: &mut Document, order: &[ObjectId]) -> Result<(), PageOpError> {
    let root = pages_root(doc)?;
    for page_id in order {
        if *page_id == root {
            return Err(PageOpError::Parse(
                "the /Pages root is listed as one of its own pages".to_string(),
            ));
        }
        materialize_inherited(doc, *page_id)?;
        let dict = doc
            .get_dictionary_mut(*page_id)
            .map_err(|err| PageOpError::Parse(err.to_string()))?;
        dict.set("Type", Object::Name(b"Page".to_vec()));
        dict.set("Parent", Object::Reference(root));
    }
    let root_dict = doc
        .get_dictionary_mut(root)
        .map_err(|err| PageOpError::Parse(err.to_string()))?;
    root_dict.set("Type", Object::Name(b"Pages".to_vec()));
    root_dict.set(
        "Kids",
        Object::Array(order.iter().map(|id| Object::Reference(*id)).collect()),
    );
    root_dict.set("Count", Object::Integer(order.len() as i64));
    for key in INHERITED_KEYS {
        root_dict.remove(key);
    }
    Ok(())
}

/// Every object id reachable from the document's trailer.
fn reachable(doc: &Document) -> HashSet<ObjectId> {
    let mut keep = HashSet::new();
    let mut stack: Vec<ObjectId> = Vec::new();
    for key in [b"Root".as_slice(), b"Info", b"Encrypt"] {
        if let Ok(id) = doc.trailer.get(key).and_then(Object::as_reference) {
            stack.push(id);
        }
    }
    while let Some(id) = stack.pop() {
        if !keep.insert(id) {
            continue;
        }
        let Some(object) = doc.objects.get(&id) else {
            continue;
        };
        collect_refs(object, &mut stack);
    }
    keep
}

/// Pushes every reference inside `object` onto `out`.
fn collect_refs(object: &Object, out: &mut Vec<ObjectId>) {
    match object {
        Object::Reference(id) => out.push(*id),
        Object::Array(items) => {
            for item in items {
                collect_refs(item, out);
            }
        }
        Object::Dictionary(dict) => {
            for (_, value) in dict.iter() {
                collect_refs(value, out);
            }
        }
        Object::Stream(stream) => {
            for (_, value) in stream.dict.iter() {
                collect_refs(value, out);
            }
        }
        _ => {}
    }
}

/// Drops every object nothing in the document can reach, and returns how many.
///
/// After pages are removed their content streams, resources and annotations are
/// unreachable; this is what keeps a deleted page out of the file instead of
/// merely off the page list.
fn prune_unreachable(doc: &mut Document) -> usize {
    let keep = reachable(doc);
    let before = doc.objects.len();
    doc.objects.retain(|id, _| keep.contains(id));
    before - doc.objects.len()
}

/// The new index of every page object, for destination rewriting.
fn page_positions(order: &[ObjectId]) -> BTreeMap<ObjectId, usize> {
    order
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect()
}

// ---------------------------------------------------------------------------
// Bookmarks, named destinations, form fields, open action
// ---------------------------------------------------------------------------

/// One outline item, read out of the document so the tree can be rebuilt.
struct OutlineNode {
    /// The item's own entries, with the tree links left out.
    dict: Dictionary,
    /// Its children, in order.
    children: Vec<OutlineNode>,
    /// The page its `/Dest` or its `/A` action points at.
    dest: Option<DestTarget>,
    /// The destination as it should be written back, already rewritten when it
    /// carried a page number.
    dest_object: Option<Object>,
    /// The action as it should be written back.
    action_object: Option<Object>,
}

/// What the outline pass did.
#[derive(Debug, Default, Clone, Copy)]
struct OutlineFix {
    kept: usize,
    removed: usize,
    retargeted: usize,
}

/// Reads, filters and rebuilds the bookmark tree.
///
/// An item whose page survives is kept and keeps pointing at that page. An item
/// whose page is gone is removed together with its children, and counted. A
/// destination that named a page by number is rewritten to the page's new
/// position. The rebuilt items are fresh objects, so no stale `/First`, `/Next`
/// or `/Parent` link can survive the pass.
fn fix_outlines(
    doc: &mut Document,
    positions: &BTreeMap<ObjectId, usize>,
    page_numbers: &[ObjectId],
) -> Result<OutlineFix, PageOpError> {
    let mut fix = OutlineFix::default();
    let Ok(catalog) = doc.catalog() else {
        return Ok(fix);
    };
    let Some(outlines_id) = catalog
        .get(b"Outlines")
        .ok()
        .and_then(|object| object.as_reference().ok())
    else {
        // Either no bookmarks at all, or a direct /Outlines dictionary that has
        // no id of its own; the second is malformed and left alone.
        return Ok(fix);
    };
    let Ok(outlines) = doc.get_dictionary(outlines_id) else {
        return Ok(fix);
    };
    let Some(first) = outlines.get(b"First").ok().cloned() else {
        return Ok(fix);
    };

    let before = outline_item_count(doc);
    let nodes = read_outline_level(doc, &first, 0)?;
    let (kept_first, kept_last, total) =
        rebuild_outline_level(doc, nodes, outlines_id, positions, page_numbers, &mut fix)?;

    {
        let root = doc
            .get_dictionary_mut(outlines_id)
            .map_err(|err| PageOpError::Parse(err.to_string()))?;
        match (kept_first, kept_last) {
            (Some(first), Some(last)) => {
                root.set("First", Object::Reference(first));
                root.set("Last", Object::Reference(last));
                root.set("Count", Object::Integer(total));
            }
            _ => {
                root.remove(b"First");
                root.remove(b"Last");
                root.remove(b"Count");
            }
        }
    }

    // Nothing may go missing except the items whose page was removed.
    let after = outline_item_count(doc);
    if after + fix.removed != before {
        return Err(PageOpError::Verification(format!(
            "{before} bookmark(s) went in, {} pointed at removed pages, and {after} came out: the \
             rest would be lost",
            fix.removed
        )));
    }
    Ok(fix)
}

/// Reads one level of the outline tree, following `/Next` between siblings.
fn read_outline_level(
    doc: &Document,
    first: &Object,
    depth: usize,
) -> Result<Vec<OutlineNode>, PageOpError> {
    if depth > MAX_TREE_DEPTH {
        return Err(PageOpError::Parse(
            "the bookmark tree is deeper than this module follows".to_string(),
        ));
    }
    let mut nodes = Vec::new();
    let mut current = Some(first.clone());
    while let Some(item) = current {
        let dict = resolve(doc, &item).and_then(|object| {
            object
                .as_dict()
                .cloned()
                .map_err(|err| PageOpError::Parse(err.to_string()))
        })?;
        current = dict.get(b"Next").ok().cloned();

        // Destinations are copied as direct values: a shared array object must
        // not be rewritten under the items that still point at it.
        let dest_object = dict.get(b"Dest").ok().map(|object| {
            resolve(doc, object)
                .cloned()
                .unwrap_or_else(|_| object.clone())
        });
        let action_object = dict.get(b"A").ok().map(|object| {
            resolve(doc, object)
                .cloned()
                .unwrap_or_else(|_| object.clone())
        });
        let action_dest = action_object.as_ref().and_then(|action| {
            let dict = resolve(doc, action).ok()?.as_dict().ok()?;
            if !matches!(dict.get(b"S").and_then(Object::as_name), Ok(b"GoTo")) {
                return None;
            }
            dict.get(b"D").ok().cloned()
        });
        let dest = dest_object
            .as_ref()
            .and_then(|object| lookup_destination(doc, object))
            .or_else(|| {
                action_dest
                    .as_ref()
                    .and_then(|object| lookup_destination(doc, object))
            });

        let children = match dict.get(b"First") {
            Ok(first) => read_outline_level(doc, first, depth + 1)?,
            Err(_) => Vec::new(),
        };
        nodes.push(OutlineNode {
            dict,
            children,
            dest,
            dest_object,
            action_object,
        });
    }
    Ok(nodes)
}

/// The page a destination points at, following named destinations.
fn lookup_destination(doc: &Document, dest: &Object) -> Option<DestTarget> {
    if let Some(target) = destination_page(doc, dest) {
        return Some(target);
    }
    let resolved = resolve(doc, dest).ok()?;
    let name = match resolved {
        Object::Name(name) => name.clone(),
        Object::String(bytes, _) => bytes.clone(),
        _ => return None,
    };
    let target = named_destination(doc, &name)?;
    destination_page(doc, &target)
}

/// Looks a named destination up in `/Names /Dests`, then in the older `/Dests`.
fn named_destination(doc: &Document, name: &[u8]) -> Option<Object> {
    let catalog = doc.catalog().ok()?;
    if let Ok(names) = catalog.get(b"Names") {
        if let Ok(names) = resolve(doc, names) {
            if let Ok(dests) = names.as_dict().and_then(|dict| dict.get(b"Dests")) {
                if let Some(found) = search_name_tree(doc, dests, name, 0) {
                    return Some(found);
                }
            }
        }
    }
    let dests = catalog.get(b"Dests").ok()?;
    let dests = resolve(doc, dests).ok()?.as_dict().ok()?;
    let key = String::from_utf8_lossy(name).to_string();
    for (entry, value) in dests.iter() {
        if entry.as_slice() == name || String::from_utf8_lossy(entry) == key {
            return Some(value.clone());
        }
    }
    None
}

/// Searches a name tree for `name`, returning the value it carries.
fn search_name_tree(doc: &Document, node: &Object, name: &[u8], depth: usize) -> Option<Object> {
    if depth > MAX_TREE_DEPTH {
        return None;
    }
    let node = resolve(doc, node).ok()?.as_dict().ok()?;
    if let Ok(entries) = node.get(b"Names") {
        if let Ok(entries) = resolve(doc, entries) {
            if let Ok(entries) = entries.as_array() {
                let mut index = 0;
                while index + 1 < entries.len() {
                    let key = resolve(doc, &entries[index]).ok()?;
                    let matches = match key {
                        Object::Name(bytes) => bytes.as_slice() == name,
                        Object::String(bytes, _) => bytes.as_slice() == name,
                        _ => false,
                    };
                    if matches {
                        return entries.get(index + 1).cloned();
                    }
                    index += 2;
                }
            }
        }
    }
    if let Ok(kids) = node.get(b"Kids") {
        if let Ok(kids) = resolve(doc, kids) {
            if let Ok(kids) = kids.as_array() {
                for kid in kids {
                    if let Some(found) = search_name_tree(doc, kid, name, depth + 1) {
                        return Some(found);
                    }
                }
            }
        }
    }
    None
}

/// Whether an outline item's page is still in the document.
fn node_survives(
    target: Option<DestTarget>,
    positions: &BTreeMap<ObjectId, usize>,
    page_numbers: &[ObjectId],
) -> bool {
    match target {
        None => true,
        Some(DestTarget::Page(id)) => positions.contains_key(&id),
        Some(DestTarget::Number(number)) => number_index(number, page_numbers)
            .and_then(|index| page_numbers.get(index))
            .is_some_and(|id| positions.contains_key(id)),
    }
}

/// The old page index a destination's page number names, if it names one.
///
/// The format says a destination holds a page object, not a number, but some
/// producers write a number. A positive number is read as the 1-based page
/// number readers use; zero is read as the first page.
fn number_index(number: i64, page_numbers: &[ObjectId]) -> Option<usize> {
    if number >= 1 {
        usize::try_from(number - 1)
            .ok()
            .filter(|index| *index < page_numbers.len())
    } else if number == 0 && !page_numbers.is_empty() {
        Some(0)
    } else {
        None
    }
}

/// How many items hang under one outline item.
fn count_outline_descendants(node: &OutlineNode) -> usize {
    node.children
        .iter()
        .map(|child| 1 + count_outline_descendants(child))
        .sum()
}

/// Rewrites a destination that named a page by number to its new number.
///
/// Returns whether anything changed.
fn retarget_destination(
    dest: &mut Object,
    target: Option<DestTarget>,
    positions: &BTreeMap<ObjectId, usize>,
    page_numbers: &[ObjectId],
) -> bool {
    let Some(DestTarget::Number(number)) = target else {
        return false;
    };
    let Some(index) = number_index(number, page_numbers) else {
        return false;
    };
    let Some(new_index) = positions.get(&page_numbers[index]) else {
        return false;
    };
    let Ok(items) = dest.as_array_mut() else {
        return false;
    };
    let Some(first) = items.first_mut() else {
        return false;
    };
    *first = Object::Integer(*new_index as i64 + 1);
    true
}

/// Builds one level of the rebuilt outline tree.
///
/// Returns the first and last item kept at this level and how many items the
/// level holds in total, children included.
fn rebuild_outline_level(
    doc: &mut Document,
    nodes: Vec<OutlineNode>,
    parent: ObjectId,
    positions: &BTreeMap<ObjectId, usize>,
    page_numbers: &[ObjectId],
    fix: &mut OutlineFix,
) -> Result<(Option<ObjectId>, Option<ObjectId>, i64), PageOpError> {
    let mut kept: Vec<ObjectId> = Vec::new();
    let mut total = 0i64;

    for node in nodes {
        if !node_survives(node.dest, positions, page_numbers) {
            fix.removed += 1 + count_outline_descendants(&node);
            continue;
        }
        fix.kept += 1;
        let id = doc.new_object_id();
        let (first_child, last_child, child_total) =
            rebuild_outline_level(doc, node.children, id, positions, page_numbers, fix)?;

        let mut dict = Dictionary::new();
        for (key, value) in node.dict.iter() {
            match key.as_slice() {
                b"First" | b"Last" | b"Next" | b"Prev" | b"Parent" | b"Count" | b"Dest" | b"A" => {}
                _ => dict.set(key.clone(), value.clone()),
            }
        }
        dict.set("Parent", Object::Reference(parent));
        if let Some(mut dest) = node.dest_object {
            if retarget_destination(&mut dest, node.dest, positions, page_numbers) {
                fix.retargeted += 1;
            }
            dict.set("Dest", dest);
        }
        if let Some(mut action) = node.action_object {
            if let Ok(action_dict) = action.as_dict_mut() {
                if let Ok(dest) = action_dict.get_mut(b"D") {
                    if retarget_destination(dest, node.dest, positions, page_numbers) {
                        fix.retargeted += 1;
                    }
                }
            }
            dict.set("A", action);
        }
        if let Some(first_child) = first_child {
            dict.set("First", Object::Reference(first_child));
            if let Some(last_child) = last_child {
                dict.set("Last", Object::Reference(last_child));
            }
            dict.set("Count", Object::Integer(child_total.max(0)));
        }
        doc.objects.insert(id, Object::Dictionary(dict));
        kept.push(id);
        total += 1 + child_total.max(0);
    }

    for (index, id) in kept.iter().enumerate() {
        let next = kept.get(index + 1).copied();
        let prev = index
            .checked_sub(1)
            .and_then(|before| kept.get(before))
            .copied();
        let Ok(dict) = doc.get_dictionary_mut(*id) else {
            continue;
        };
        match next {
            Some(next) => dict.set("Next", Object::Reference(next)),
            None => {
                dict.remove(b"Next");
            }
        }
        match prev {
            Some(prev) => dict.set("Prev", Object::Reference(prev)),
            None => {
                dict.remove(b"Prev");
            }
        }
    }

    Ok((kept.first().copied(), kept.last().copied(), total))
}

/// How many entries the document's named-destination trees hold.
///
/// Counts both the modern `/Names /Dests` tree and the older catalog `/Dests`
/// dictionary, so the count can be compared before and after a rewrite.
fn named_entry_count(doc: &Document) -> usize {
    let Ok(catalog) = doc.catalog() else {
        return 0;
    };
    let mut total = 0;
    if let Some(legacy) = catalog.get(b"Dests").ok() {
        if let Ok(legacy) = resolve(doc, legacy) {
            if let Ok(dict) = legacy.as_dict() {
                if !dict.has(b"Names") && !dict.has(b"Kids") {
                    total += dict.len();
                }
            }
        }
    }
    if let Some(names) = catalog.get(b"Names").ok() {
        if let Ok(names) = resolve(doc, names) {
            if let Ok(dict) = names.as_dict() {
                if let Some(dests) = dict.get(b"Dests").ok() {
                    total += name_tree_entry_count(doc, dests, 0);
                }
            }
        }
    }
    total
}

/// Entries in one name-tree node and its children.
fn name_tree_entry_count(doc: &Document, node: &Object, depth: usize) -> usize {
    if depth > MAX_TREE_DEPTH {
        return 0;
    }
    let Ok(node) = resolve(doc, node) else {
        return 0;
    };
    let Ok(dict) = node.as_dict() else {
        return 0;
    };
    let mut total = 0;
    if let Some(entries) = dict.get(b"Names").ok().and_then(|object| resolve(doc, object).ok()) {
        if let Ok(entries) = entries.as_array() {
            total += entries.len() / 2;
        }
    }
    if let Some(kids) = dict.get(b"Kids").ok().and_then(|object| resolve(doc, object).ok()) {
        if let Ok(kids) = kids.as_array() {
            for kid in kids {
                total += name_tree_entry_count(doc, kid, depth + 1);
            }
        }
    }
    total
}

/// How many items the document's bookmark tree holds.
fn outline_item_count(doc: &Document) -> usize {
    let Ok(catalog) = doc.catalog() else {
        return 0;
    };
    let Some(outlines) = catalog
        .get(b"Outlines")
        .ok()
        .and_then(|object| object.as_reference().ok())
    else {
        return 0;
    };
    let Ok(root) = doc.get_dictionary(outlines) else {
        return 0;
    };
    let Some(first) = root.get(b"First").ok().cloned() else {
        return 0;
    };
    fn count_level(doc: &Document, first: &Object, depth: usize) -> usize {
        if depth > MAX_TREE_DEPTH {
            return 0;
        }
        let mut total = 0;
        let mut current = Some(first.clone());
        while let Some(item) = current {
            let Ok(dict) = resolve(doc, &item).and_then(|object| {
                object
                    .as_dict()
                    .map_err(|err| PageOpError::Parse(err.to_string()))
            }) else {
                break;
            };
            total += 1;
            if let Ok(child) = dict.get(b"First") {
                total += count_level(doc, child, depth + 1);
            }
            current = dict.get(b"Next").ok().cloned();
        }
        total
    }
    count_level(doc, &first, 0)
}

/// Removes or rewrites named destinations that pointed at removed pages.
///
/// Handles both the modern `/Names /Dests` name tree and the older catalog
/// `/Dests` dictionary, and both indirect and direct dictionaries: producers
/// write all four combinations.
///
/// Returns how many entries were removed.
fn fix_named_destinations(
    doc: &mut Document,
    positions: &BTreeMap<ObjectId, usize>,
    page_numbers: &[ObjectId],
) -> Result<usize, PageOpError> {
    let mut removed = 0;
    let before = named_entry_count(doc);
    let Ok(catalog) = doc.catalog() else {
        return Ok(0);
    };
    let legacy = catalog.get(b"Dests").ok().cloned();
    let names = catalog.get(b"Names").ok().cloned();

    if let Some(legacy) = legacy {
        let rewritten = fix_name_tree_object(doc, legacy, positions, page_numbers, &mut removed)?;
        let catalog = doc
            .catalog_mut()
            .map_err(|err| PageOpError::Parse(err.to_string()))?;
        catalog.set("Dests", rewritten);
    }

    if let Some(names) = names {
        let (id, mut dict) = match names {
            Object::Reference(id) => match doc.get_dictionary(id) {
                Ok(dict) => (Some(id), dict.clone()),
                Err(_) => return Ok(removed),
            },
            Object::Dictionary(dict) => (None, dict),
            _ => return Ok(removed),
        };
        if let Some(dests) = dict.get(b"Dests").ok().cloned() {
            let rewritten =
                fix_name_tree_object(doc, dests, positions, page_numbers, &mut removed)?;
            dict.set("Dests", rewritten);
        }
        match id {
            Some(id) => {
                doc.objects.insert(id, Object::Dictionary(dict));
            }
            None => {
                let catalog = doc
                    .catalog_mut()
                    .map_err(|err| PageOpError::Parse(err.to_string()))?;
                catalog.set("Names", Object::Dictionary(dict));
            }
        }
    }

    // Nothing may go missing except the entries whose page was removed.
    let after = named_entry_count(doc);
    if after + removed != before {
        return Err(PageOpError::Verification(format!(
            "{} named destination(s) went in, {removed} pointed at removed pages, and {after} came \
             out: the rest would be lost",
            before
        )));
    }
    Ok(removed)
}

/// Rewrites one name-tree node, and its children, dropping dead destinations.
fn fix_name_tree_object(
    doc: &mut Document,
    node: Object,
    positions: &BTreeMap<ObjectId, usize>,
    page_numbers: &[ObjectId],
    removed: &mut usize,
) -> Result<Object, PageOpError> {
    let (id, mut dict) = match node {
        Object::Reference(id) => match doc.get_dictionary(id) {
            Ok(dict) => (Some(id), dict.clone()),
            Err(_) => return Ok(Object::Reference(id)),
        },
        Object::Dictionary(dict) => (None, dict),
        other => return Ok(other),
    };

    let entries = dict
        .get(b"Names")
        .ok()
        .and_then(|object| resolve(doc, object).ok())
        .and_then(|object| object.as_array().ok())
        .cloned();
    if let Some(entries) = entries {
        let mut out: Vec<Object> = Vec::with_capacity(entries.len());
        let mut index = 0;
        while index + 1 < entries.len() {
            let mut value = entries[index + 1].clone();
            let target = destination_page(doc, &value);
            if !node_survives(target, positions, page_numbers) {
                *removed += 1;
                index += 2;
                continue;
            }
            retarget_destination(&mut value, target, positions, page_numbers);
            out.push(entries[index].clone());
            out.push(value);
            index += 2;
        }
        dict.set("Names", Object::Array(out));
    }

    let kids = dict
        .get(b"Kids")
        .ok()
        .and_then(|object| resolve(doc, object).ok())
        .and_then(|object| object.as_array().ok())
        .cloned();
    if let Some(kids) = kids {
        let mut out = Vec::with_capacity(kids.len());
        for kid in kids {
            out.push(fix_name_tree_object(
                doc,
                kid,
                positions,
                page_numbers,
                removed,
            )?);
        }
        dict.set("Kids", Object::Array(out));
    }

    // Some producers wrap the tree one level deeper than the format describes.
    if !dict.has(b"Names") && !dict.has(b"Kids") {
        if let Some(inner) = dict.get(b"Dests").ok().cloned() {
            let rewritten = fix_name_tree_object(doc, inner, positions, page_numbers, removed)?;
            dict.set("Dests", rewritten);
        }
    }

    match id {
        Some(id) => {
            doc.objects.insert(id, Object::Dictionary(dict));
            Ok(Object::Reference(id))
        }
        None => Ok(Object::Dictionary(dict)),
    }
}

/// Drops form fields whose page was removed, and counts what is left.
///
/// Returns `(fields kept, fields dropped)`.
fn fix_acroform(
    doc: &mut Document,
    removed_pages: &BTreeSet<ObjectId>,
) -> Result<(usize, usize), PageOpError> {
    let Ok(catalog) = doc.catalog() else {
        return Ok((0, 0));
    };
    let Some(form_id) = catalog
        .get(b"AcroForm")
        .ok()
        .and_then(|object| object.as_reference().ok())
    else {
        return Ok((0, 0));
    };
    let Ok(form) = doc.get_dictionary(form_id) else {
        return Ok((0, 0));
    };
    let fields = match form.get(b"Fields") {
        Ok(object) => resolve(doc, object).and_then(|object| {
            object
                .as_array()
                .cloned()
                .map_err(|err| PageOpError::Parse(err.to_string()))
        })?,
        Err(_) => return Ok((0, 0)),
    };

    let mut kept = 0;
    let mut dropped = 0;
    let rebuilt = filter_fields(doc, &fields, removed_pages, &mut kept, &mut dropped)?;
    let form = doc
        .get_dictionary_mut(form_id)
        .map_err(|err| PageOpError::Parse(err.to_string()))?;
    form.set("Fields", Object::Array(rebuilt));
    Ok((kept, dropped))
}

/// Filters one level of the form field tree.
fn filter_fields(
    doc: &mut Document,
    fields: &[Object],
    removed_pages: &BTreeSet<ObjectId>,
    kept: &mut usize,
    dropped: &mut usize,
) -> Result<Vec<Object>, PageOpError> {
    let mut out = Vec::with_capacity(fields.len());
    for field in fields {
        let (id, mut dict) = match field {
            Object::Reference(id) => match doc.get_dictionary(*id) {
                Ok(dict) => (Some(*id), dict.clone()),
                Err(_) => {
                    *dropped += 1;
                    continue;
                }
            },
            Object::Dictionary(dict) => (None, dict.clone()),
            _ => {
                *dropped += 1;
                continue;
            }
        };
        let page = dict
            .get(b"P")
            .ok()
            .and_then(|object| object.as_reference().ok());
        if page.is_some_and(|page| removed_pages.contains(&page)) {
            *dropped += 1 + count_field_descendants(doc, &dict);
            continue;
        }
        let kids = dict
            .get(b"Kids")
            .ok()
            .and_then(|object| resolve(doc, object).ok())
            .and_then(|object| object.as_array().ok())
            .cloned();
        if let Some(kids) = kids {
            let rebuilt = filter_fields(doc, &kids, removed_pages, kept, dropped)?;
            if rebuilt.is_empty() {
                dict.remove(b"Kids");
            } else {
                dict.set("Kids", Object::Array(rebuilt));
            }
        }
        *kept += 1;
        match id {
            Some(id) => {
                doc.objects.insert(id, Object::Dictionary(dict));
                out.push(Object::Reference(id));
            }
            None => out.push(Object::Dictionary(dict)),
        }
    }
    Ok(out)
}

/// How many child fields sit under one field.
fn count_field_descendants(doc: &Document, dict: &Dictionary) -> usize {
    let Some(kids) = dict
        .get(b"Kids")
        .ok()
        .and_then(|object| resolve(doc, object).ok())
        .and_then(|object| object.as_array().ok())
    else {
        return 0;
    };
    kids.iter()
        .filter_map(|kid| {
            resolve(doc, kid)
                .ok()
                .and_then(|object| object.as_dict().ok())
        })
        .map(|kid| 1 + count_field_descendants(doc, kid))
        .sum()
}

/// Points `/OpenAction` at a page that still exists, or removes it.
///
/// The handouts this app edits open on their first page through `/OpenAction`,
/// so a deleted first page would otherwise leave the catalog pointing at an
/// object that is no longer there.
fn fix_open_action(
    doc: &mut Document,
    positions: &BTreeMap<ObjectId, usize>,
    page_numbers: &[ObjectId],
) -> Result<bool, PageOpError> {
    let Ok(catalog) = doc.catalog() else {
        return Ok(false);
    };
    let Some(mut action) = catalog.get(b"OpenAction").ok().cloned() else {
        return Ok(false);
    };
    let target = destination_page(doc, &action).or_else(|| {
        let dict = resolve(doc, &action).ok()?.as_dict().ok()?;
        if !matches!(dict.get(b"S").and_then(Object::as_name), Ok(b"GoTo")) {
            return None;
        }
        let dest = dict.get(b"D").ok()?;
        destination_page(doc, dest)
    });
    if target.is_none() {
        // A named destination, a URI action or something else entirely: leave it.
        return Ok(true);
    }
    if !node_survives(target, positions, page_numbers) {
        let catalog = doc
            .catalog_mut()
            .map_err(|err| PageOpError::Parse(err.to_string()))?;
        catalog.remove(b"OpenAction");
        return Ok(false);
    }
    let changed = match action.as_array_mut() {
        Ok(_) => retarget_destination(&mut action, target, positions, page_numbers),
        Err(_) => {
            let mut changed = false;
            if let Ok(dict) = action.as_dict_mut() {
                if let Ok(dest) = dict.get_mut(b"D") {
                    changed = retarget_destination(dest, target, positions, page_numbers);
                }
            }
            changed
        }
    };
    if changed {
        let catalog = doc
            .catalog_mut()
            .map_err(|err| PageOpError::Parse(err.to_string()))?;
        catalog.set("OpenAction", action);
    }
    Ok(true)
}

/// Drops `/PageLabels`, which describe pages by position, when positions change.
///
/// Returns whether a label tree was removed.
fn drop_page_labels(doc: &mut Document) -> bool {
    let Ok(catalog) = doc.catalog_mut() else {
        return false;
    };
    catalog.remove(b"PageLabels").is_some()
}

// ---------------------------------------------------------------------------
// Writing the result, and checking it
// ---------------------------------------------------------------------------

/// One page the written file must contain, and what it must look like.
struct ExpectedPage {
    /// How to name this page in a failure message, e.g. `page 3 of the input`.
    label: String,
    /// What the page must measure and read as.
    facts: PageFacts,
    /// Whether this page's rotation changed. A turned page is compared on its
    /// characters rather than on word order, because an extractor may walk a
    /// turned page differently.
    rotation_changed: bool,
}

/// What the structural checks need to know about the result.
struct Structure {
    /// Page objects that must not be referenced anywhere in the written file.
    removed: BTreeSet<ObjectId>,
    /// The page objects of the written file, in order.
    order: Vec<ObjectId>,
}

/// A file that exists only until it is either committed or dropped.
struct TempFile {
    path: PathBuf,
    committed: bool,
}

impl TempFile {
    /// Puts the checked result at `output`, through the version store's gate.
    ///
    /// This is the one place all six page tools reach the disk. A file already at
    /// `output` is copied aside before this result takes its place, once per editing
    /// session, and a copy that cannot be made fails the operation with the original
    /// still in place and the temp file dropped.
    fn commit(mut self, output: &Path) -> Result<(), PageOpError> {
        crate::safety::commit_temp(&self.path, output)?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Saves `doc`, checks the written bytes, and leaves the result in a temp file.
fn render_and_check(
    doc: &mut Document,
    output: &Path,
    expected: &[ExpectedPage],
    structure: &Structure,
    mut report: PageOpReport,
) -> Result<(TempFile, PageOpReport), PageOpError> {
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)
        .map_err(|err| PageOpError::Parse(err.to_string()))?;

    let temp = temp_path(output);
    std::fs::write(&temp, &bytes)?;
    let guard = TempFile {
        path: temp.clone(),
        committed: false,
    };

    let mut checks = Vec::new();
    let mut warnings = Vec::new();
    if let Err(err) = check_written(&temp, expected, structure, &mut checks, &mut warnings) {
        return Err(err);
    }
    report.warnings.append(&mut warnings);
    report.output_bytes = bytes.len() as u64;
    report.checks = checks;
    Ok((guard, report))
}

/// A temporary path beside `output`, so the final rename stays on one filesystem.
fn temp_path(output: &Path) -> PathBuf {
    let name = output
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "output.pdf".to_string());
    let unique = format!(
        ".{}.rn-{}-{}.tmp",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    output.with_file_name(unique)
}

/// Reopens the written file and compares it with what the operation promised.
fn check_written(
    path: &Path,
    expected: &[ExpectedPage],
    structure: &Structure,
    checks: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> Result<(), PageOpError> {
    let bytes = std::fs::read(path)?;
    let doc = Document::load_mem(&bytes).map_err(|err| PageOpError::Parse(err.to_string()))?;

    check_page_tree(&doc, structure, checks)?;
    check_no_references_to_removed(&doc, &structure.removed, checks)?;
    check_annotations(&doc, checks)?;
    check_destinations(&doc, checks)?;
    check_form_fields(&doc, checks)?;
    check_open_action(&doc, checks)?;

    let facts = measure(path, &doc, &structure.order)?;
    compare_facts(&facts, expected, checks, warnings)?;
    Ok(())
}

/// The page tree must be one node holding exactly the pages it claims.
fn check_page_tree(
    doc: &Document,
    structure: &Structure,
    checks: &mut Vec<String>,
) -> Result<(), PageOpError> {
    let root = pages_root(doc)?;
    let root_dict = doc
        .get_dictionary(root)
        .map_err(|err| PageOpError::Parse(err.to_string()))?;
    let count = root_dict
        .get(b"Count")
        .and_then(Object::as_i64)
        .map_err(|_| PageOpError::Verification("the page tree has no /Count".to_string()))?;
    let kids = root_dict
        .get(b"Kids")
        .and_then(Object::as_array)
        .map_err(|_| PageOpError::Verification("the page tree has no /Kids".to_string()))?;
    if count != kids.len() as i64 {
        return Err(PageOpError::Verification(format!(
            "the page tree says {count} page(s) but lists {}",
            kids.len()
        )));
    }
    let mut seen = BTreeSet::new();
    let mut order: Vec<ObjectId> = Vec::with_capacity(kids.len());
    for kid in kids {
        let id = kid.as_reference().map_err(|_| {
            PageOpError::Verification("a /Kids entry is not a page reference".to_string())
        })?;
        if !seen.insert(id) {
            return Err(PageOpError::Verification(
                "the same page object is listed twice in the page tree".to_string(),
            ));
        }
        order.push(id);
        let dict = doc.get_dictionary(id).map_err(|_| {
            PageOpError::Verification("a page listed in /Kids is missing".to_string())
        })?;
        match dict.get(b"Parent").and_then(Object::as_reference) {
            Ok(parent) if parent == root => {}
            _ => {
                return Err(PageOpError::Verification(
                    "a page does not point at the page tree as its parent".to_string(),
                ))
            }
        }
        if dict.has(b"Kids") {
            return Err(PageOpError::Verification(
                "a page still carries /Kids, so the tree is not flat".to_string(),
            ));
        }
    }
    if order != structure.order {
        return Err(PageOpError::Verification(
            "the pages in the file are not the pages that were asked for".to_string(),
        ));
    }
    checks.push(format!("page tree: {} pages, one /Pages node", order.len()));
    Ok(())
}

/// Nothing in the file may still point at a page that was removed.
fn check_no_references_to_removed(
    doc: &Document,
    removed: &BTreeSet<ObjectId>,
    checks: &mut Vec<String>,
) -> Result<(), PageOpError> {
    if removed.is_empty() {
        return Ok(());
    }
    for (id, object) in &doc.objects {
        let mut refs = Vec::new();
        collect_refs(object, &mut refs);
        for target in refs {
            if removed.contains(&target) {
                return Err(PageOpError::Verification(format!(
                    "object {id:?} still points at the removed page {target:?}"
                )));
            }
        }
    }
    checks.push(format!(
        "no dangling reference to the {} removed page(s)",
        removed.len()
    ));
    Ok(())
}

/// Every annotation resolves, and every one that names a page names a real one.
fn check_annotations(doc: &Document, checks: &mut Vec<String>) -> Result<(), PageOpError> {
    let pages = doc.get_pages();
    let page_ids: BTreeSet<ObjectId> = pages.values().copied().collect();
    let mut total = 0;
    for (number, page_id) in &pages {
        let Ok(dict) = doc.get_dictionary(*page_id) else {
            continue;
        };
        let Some(items) = dict
            .get(b"Annots")
            .ok()
            .and_then(|object| resolve(doc, object).ok())
            .and_then(|object| object.as_array().ok())
        else {
            continue;
        };
        for item in items {
            total += 1;
            let Ok(annot) = resolve(doc, item).and_then(|object| {
                object
                    .as_dict()
                    .map_err(|err| PageOpError::Parse(err.to_string()))
            }) else {
                return Err(PageOpError::Verification(format!(
                    "an annotation on page {number} does not resolve"
                )));
            };
            if let Ok(page) = annot.get(b"P").and_then(Object::as_reference) {
                if !page_ids.contains(&page) {
                    return Err(PageOpError::Verification(format!(
                        "an annotation on page {number} points at a page that is not in the file"
                    )));
                }
            }
        }
    }
    checks.push(format!("{total} annotation(s) resolve"));
    Ok(())
}

/// Every outline item and named destination resolves to a page in the file.
fn check_destinations(doc: &Document, checks: &mut Vec<String>) -> Result<(), PageOpError> {
    let pages = doc.get_pages();
    let page_ids: Vec<ObjectId> = pages.values().copied().collect();
    let index: BTreeMap<ObjectId, usize> = page_ids
        .iter()
        .enumerate()
        .map(|(position, id)| (*id, position))
        .collect();

    let Ok(catalog) = doc.catalog() else {
        return Ok(());
    };
    let mut items = 0;
    let mut named = 0;
    if let Some(outlines) = catalog
        .get(b"Outlines")
        .ok()
        .and_then(|object| object.as_reference().ok())
    {
        let mut stack: Vec<Object> = Vec::new();
        if let Ok(root) = doc.get_dictionary(outlines) {
            if let Ok(first) = root.get(b"First") {
                stack.push(first.clone());
            }
        }
        let mut guard = 0;
        while let Some(item) = stack.pop() {
            guard += 1;
            if guard > 100_000 {
                return Err(PageOpError::Verification(
                    "the bookmark tree has a cycle".to_string(),
                ));
            }
            let Ok(dict) = resolve(doc, &item).and_then(|object| {
                object
                    .as_dict()
                    .map_err(|err| PageOpError::Parse(err.to_string()))
            }) else {
                return Err(PageOpError::Verification(
                    "a bookmark does not resolve".to_string(),
                ));
            };
            items += 1;
            let dest = dict.get(b"Dest").ok().cloned().or_else(|| {
                let action = dict.get(b"A").ok()?;
                let action = resolve(doc, action).ok()?.as_dict().ok()?;
                if !matches!(action.get(b"S").and_then(Object::as_name), Ok(b"GoTo")) {
                    return None;
                }
                action.get(b"D").ok().cloned()
            });
            if let Some(dest) = dest {
                match lookup_destination(doc, &dest) {
                    Some(DestTarget::Page(id)) => {
                        if !index.contains_key(&id) {
                            return Err(PageOpError::Verification(
                                "a bookmark points at a page that is not in the file".to_string(),
                            ));
                        }
                    }
                    Some(DestTarget::Number(number)) => {
                        if number_index(number, &page_ids).is_none() {
                            return Err(PageOpError::Verification(format!(
                                "a bookmark points at page number {number}, which is not in the file"
                            )));
                        }
                    }
                    None => {
                        return Err(PageOpError::Verification(
                            "a bookmark destination does not resolve to a page".to_string(),
                        ))
                    }
                }
            }
            if let Ok(next) = dict.get(b"Next") {
                stack.push(next.clone());
            }
            if let Ok(first) = dict.get(b"First") {
                stack.push(first.clone());
            }
        }
    }

    if let Ok(names) = catalog.get(b"Names") {
        if let Ok(names) = resolve(doc, names) {
            if let Ok(dests) = names.as_dict().and_then(|dict| dict.get(b"Dests")) {
                named += count_name_tree(doc, dests, &index, &page_ids, 0)?;
            }
        }
    }
    checks.push(format!(
        "{items} bookmark(s) and {named} named destination(s) point at pages in the file"
    ));
    Ok(())
}

/// Checks every destination in a name tree, returning how many it held.
fn count_name_tree(
    doc: &Document,
    node: &Object,
    index: &BTreeMap<ObjectId, usize>,
    page_ids: &[ObjectId],
    depth: usize,
) -> Result<usize, PageOpError> {
    if depth > MAX_TREE_DEPTH {
        return Err(PageOpError::Verification(
            "the destination name tree is deeper than this module follows".to_string(),
        ));
    }
    let Ok(node) = resolve(doc, node).and_then(|object| {
        object
            .as_dict()
            .map_err(|err| PageOpError::Parse(err.to_string()))
    }) else {
        return Ok(0);
    };
    let mut count = 0;
    if let Some(entries) = node
        .get(b"Names")
        .ok()
        .and_then(|object| resolve(doc, object).ok())
    {
        if let Ok(entries) = entries.as_array() {
            let mut position = 0;
            while position + 1 < entries.len() {
                count += 1;
                match destination_page(doc, &entries[position + 1]) {
                    Some(DestTarget::Page(id)) => {
                        if !index.contains_key(&id) {
                            return Err(PageOpError::Verification(
                                "a named destination points at a page that is not in the file"
                                    .to_string(),
                            ));
                        }
                    }
                    Some(DestTarget::Number(number)) => {
                        if number_index(number, page_ids).is_none() {
                            return Err(PageOpError::Verification(format!(
                                "a named destination points at page number {number}, which is not \
                                 in the file"
                            )));
                        }
                    }
                    None => {
                        return Err(PageOpError::Verification(
                            "a named destination does not resolve to a page".to_string(),
                        ))
                    }
                }
                position += 2;
            }
        }
    }
    if let Some(kids) = node
        .get(b"Kids")
        .ok()
        .and_then(|object| resolve(doc, object).ok())
    {
        if let Ok(kids) = kids.as_array() {
            for kid in kids {
                count += count_name_tree(doc, kid, index, page_ids, depth + 1)?;
            }
        }
    }
    Ok(count)
}

/// Every form field resolves and sits on a page that exists.
fn check_form_fields(doc: &Document, checks: &mut Vec<String>) -> Result<(), PageOpError> {
    let page_ids: BTreeSet<ObjectId> = doc.get_pages().values().copied().collect();
    let Ok(catalog) = doc.catalog() else {
        return Ok(());
    };
    let Some(form) = catalog
        .get(b"AcroForm")
        .ok()
        .and_then(|object| object.as_reference().ok())
    else {
        return Ok(());
    };
    let Ok(form) = doc.get_dictionary(form) else {
        return Ok(());
    };
    let mut count = 0;
    let mut stack: Vec<Object> = Vec::new();
    if let Some(fields) = form
        .get(b"Fields")
        .ok()
        .and_then(|object| resolve(doc, object).ok())
    {
        if let Ok(fields) = fields.as_array() {
            stack.extend(fields.iter().cloned());
        }
    }
    while let Some(field) = stack.pop() {
        count += 1;
        let dict = resolve(doc, &field)
            .and_then(|object| {
                object
                    .as_dict()
                    .map_err(|err| PageOpError::Parse(err.to_string()))
            })
            .map_err(|_| PageOpError::Verification("a form field does not resolve".to_string()))?;
        if let Ok(page) = dict.get(b"P").and_then(Object::as_reference) {
            if !page_ids.contains(&page) {
                return Err(PageOpError::Verification(
                    "a form field sits on a page that is not in the file".to_string(),
                ));
            }
        }
        if let Some(kids) = dict
            .get(b"Kids")
            .ok()
            .and_then(|object| resolve(doc, object).ok())
        {
            if let Ok(kids) = kids.as_array() {
                stack.extend(kids.iter().cloned());
            }
        }
    }
    if count > 0 {
        checks.push(format!("{count} form field(s) resolve"));
    }
    Ok(())
}

/// `/OpenAction` may only stay if it points at a page that exists.
fn check_open_action(doc: &Document, checks: &mut Vec<String>) -> Result<(), PageOpError> {
    let Ok(catalog) = doc.catalog() else {
        return Ok(());
    };
    let Some(action) = catalog.get(b"OpenAction").ok() else {
        return Ok(());
    };
    let page_ids: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    let target = destination_page(doc, action).or_else(|| {
        let dict = resolve(doc, action).ok()?.as_dict().ok()?;
        if !matches!(dict.get(b"S").and_then(Object::as_name), Ok(b"GoTo")) {
            return None;
        }
        destination_page(doc, dict.get(b"D").ok()?)
    });
    match target {
        Some(DestTarget::Page(id)) if !page_ids.contains(&id) => Err(PageOpError::Verification(
            "/OpenAction points at a page that is not in the file".to_string(),
        )),
        Some(DestTarget::Number(number)) if number_index(number, &page_ids).is_none() => {
            Err(PageOpError::Verification(format!(
                "/OpenAction points at page number {number}, which is not in the file"
            )))
        }
        _ => {
            checks.push("/OpenAction points at a page in the file".to_string());
            Ok(())
        }
    }
}

/// Whether two pages carry the same characters, whatever order they read in.
fn same_characters(left: &str, right: &str) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut left: Vec<char> = left.chars().collect();
    let mut right: Vec<char> = right.chars().collect();
    left.sort_unstable();
    right.sort_unstable();
    left == right
}

/// Compares what the written file measures and reads as against the promise.
fn compare_facts(
    actual: &[PageFacts],
    expected: &[ExpectedPage],
    checks: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> Result<(), PageOpError> {
    if actual.len() != expected.len() {
        return Err(PageOpError::Verification(format!(
            "the file has {} page(s), not {}",
            actual.len(),
            expected.len()
        )));
    }
    let mut words = 0usize;
    for (page, want) in actual.iter().zip(expected.iter()) {
        if (page.width - want.facts.width).abs() > 0.5
            || (page.height - want.facts.height).abs() > 0.5
        {
            return Err(PageOpError::Verification(format!(
                "{} is {}x{} points, not the {}x{} it should be",
                want.label, page.width, page.height, want.facts.width, want.facts.height
            )));
        }
        if page.rotation != want.facts.rotation {
            return Err(PageOpError::Verification(format!(
                "{} is rotated {} degrees, not {}",
                want.label, page.rotation, want.facts.rotation
            )));
        }
        if page.words != want.facts.words {
            if !same_characters(&page.chars, &want.facts.chars) {
                return Err(PageOpError::Verification(format!(
                    "the text of {} is not the text it should be ({} words instead of {})",
                    want.label,
                    page.words.len(),
                    want.facts.words.len()
                )));
            }
            if !want.rotation_changed {
                return Err(PageOpError::Verification(format!(
                    "{} reads differently after the change ({} words instead of {}), although its \
                     rotation did not change",
                    want.label,
                    page.words.len(),
                    want.facts.words.len()
                )));
            }
            warnings.push(format!(
                "{} is read as {} word(s) instead of {} after being turned; the same characters \
                 are on the page, but anything anchored to a word number on that page may shift",
                want.label,
                page.words.len(),
                want.facts.words.len()
            ));
        }
        if page.annots != want.facts.annots {
            return Err(PageOpError::Verification(format!(
                "{} has {} annotation(s), not {}",
                want.label, page.annots, want.facts.annots
            )));
        }
        if !want.rotation_changed && page.boxes.len() == want.facts.boxes.len() {
            for (word, (got, should)) in page.boxes.iter().zip(want.facts.boxes.iter()).enumerate()
            {
                let drift = (got.x0 - should.x0)
                    .abs()
                    .max((got.y0 - should.y0).abs())
                    .max((got.x1 - should.x1).abs())
                    .max((got.y1 - should.y1).abs());
                if drift > GEOMETRY_TOLERANCE {
                    return Err(PageOpError::Verification(format!(
                        "word {word} of {} sits {drift:.1} points away from where it should be",
                        want.label
                    )));
                }
            }
        }
        words += page.words.len();
    }
    checks.push(format!(
        "{} page(s), {} word(s): size, rotation and text all match",
        actual.len(),
        words
    ));
    Ok(())
}

// ---------------------------------------------------------------------------
// Operations
// ---------------------------------------------------------------------------

/// Turns pages by a multiple of 90 degrees.
///
/// `pages` are zero-based page indices, in any order; repeats are ignored.
/// `degrees` is added to each page's own rotation, so a page already turned 90
/// degrees and given another 90 shows at 180.
///
/// The rotation is written as the page's `/Rotate` entry, which is what a reader
/// and a printer apply. The text layer of the page is extracted in the turned
/// frame afterwards, so searching and selecting follow what the page now shows.
/// Annotations and form fields on a turned page keep their geometry in unrotated
/// page space, which is how the format stores them and how readers turn them with
/// the page; the report names those pages so the caller can say so.
///
/// # Errors
///
/// Returns [`PageOpError::BadRotation`] for anything that is not a non-zero
/// multiple of 90 degrees, [`PageOpError::PageOutOfRange`] for a page the
/// document does not have, [`PageOpError::SamePath`] when `output` is `input`,
/// and [`PageOpError::Verification`] when the written file does not measure up.
/// In every case nothing is written.
pub fn rotate_pages(
    input: &Path,
    output: &Path,
    pages: &[usize],
    degrees: i32,
) -> Result<PageOpReport, PageOpError> {
    if degrees % 90 != 0 || degrees.rem_euclid(360) == 0 {
        return Err(PageOpError::BadRotation(degrees));
    }
    let delta = degrees.rem_euclid(360);
    ensure_new_file(input, output)?;
    let mut source = Source::open(input)?;
    let selection = selection(&source, pages)?;

    let mut expected = Vec::with_capacity(source.page_count());
    let mut rotations = Vec::new();
    for (index, facts) in source.facts.iter().enumerate() {
        let turned = selection.binary_search(&index).is_ok();
        let mut want = facts.clone();
        if turned {
            want.rotation = (facts.rotation + delta).rem_euclid(360);
            if delta % 180 == 90 {
                want.width = facts.height;
                want.height = facts.width;
            }
            want.boxes = facts
                .boxes
                .iter()
                .map(|bbox| rotate_bbox(*bbox, delta, facts.width, facts.height, facts.rotation))
                .collect();
            rotations.push(RotationChange {
                page: index,
                before: facts.rotation,
                after: want.rotation,
            });
            let page_id = source.page_ids[index];
            let dict = source
                .doc
                .get_dictionary_mut(page_id)
                .map_err(|err| PageOpError::Parse(err.to_string()))?;
            dict.set("Rotate", Object::Integer(i64::from(want.rotation)));
        }
        expected.push(ExpectedPage {
            label: format!("page {index}"),
            facts: want,
            rotation_changed: turned,
        });
    }

    let order = source.page_ids.clone();
    flatten_pages(&mut source.doc, &order)?;
    prune_unreachable(&mut source.doc);

    let mut report = PageOpReport::new(PageOp::Rotate, source.page_count(), source.page_count());
    report.rotations = rotations;
    report.page_map = (0..order.len()).map(Some).collect();
    report.annotations_kept = order
        .iter()
        .map(|id| annot_counts(&source.doc, *id).0)
        .sum();
    report.links_kept = order
        .iter()
        .map(|id| annot_counts(&source.doc, *id).1)
        .sum();
    for change in &report.rotations {
        let facts = &source.facts[change.page];
        if facts.annots > 0 {
            report.warnings.push(format!(
                "page {} has {} annotation(s) or form field(s); they are stored in the page's \
                 unrotated space and readers turn them with the page, so they were kept as they \
                 are",
                change.page, facts.annots
            ));
        }
    }

    let structure = Structure {
        removed: BTreeSet::new(),
        order,
    };
    let (temp, report) = render_and_check(&mut source.doc, output, &expected, &structure, report)?;
    temp.commit(output)?;
    Ok(report)
}

/// Removes pages.
///
/// Everything that belonged to a removed page goes with it: its annotations, its
/// links, its content. Bookmarks that pointed at it are removed, named
/// destinations that pointed at it are removed, and form fields on it are
/// dropped. Links and destinations that pointed at a page that survives keep
/// pointing at it.
///
/// # Errors
///
/// Returns [`PageOpError::NoPagesLeft`] when every page is named,
/// [`PageOpError::PageOutOfRange`] for a page the document does not have,
/// [`PageOpError::SamePath`] when `output` is `input`, and
/// [`PageOpError::Verification`] when the written file does not measure up.
pub fn delete_pages(
    input: &Path,
    output: &Path,
    pages: &[usize],
) -> Result<PageOpReport, PageOpError> {
    ensure_new_file(input, output)?;
    let source = Source::open(input)?;
    let selection = selection(&source, pages)?;
    if selection.len() == source.page_count() {
        return Err(PageOpError::NoPagesLeft {
            count: source.page_count(),
        });
    }
    let keep: Vec<ObjectId> = source
        .page_ids
        .iter()
        .enumerate()
        .filter(|(index, _)| selection.binary_search(index).is_err())
        .map(|(_, id)| *id)
        .collect();
    let removed: BTreeSet<ObjectId> = selection
        .iter()
        .map(|index| source.page_ids[*index])
        .collect();
    let expected = expected_after_removal(&source, &keep, &removed);

    let mut report = PageOpReport::new(PageOp::Delete, source.page_count(), keep.len());
    report.page_map = (0..source.page_count())
        .map(|index| {
            if selection.binary_search(&index).is_ok() {
                None
            } else {
                Some(
                    keep.iter()
                        .position(|id| *id == source.page_ids[index])
                        .unwrap_or(0),
                )
            }
        })
        .collect();
    for index in &selection {
        report.annotations_dropped += source.facts[*index].annots;
        report.links_dropped += source.facts[*index].links;
    }

    let mut doc = source.doc.clone();
    apply_removal(&mut doc, &keep, &removed, &source.page_ids, &mut report)?;
    let structure = Structure {
        removed,
        order: keep,
    };
    let (temp, report) = render_and_check(&mut doc, output, &expected, &structure, report)?;
    temp.commit(output)?;
    Ok(report)
}

/// Puts the pages in a new order.
///
/// `order` must list every page of the document exactly once, by zero-based
/// index. Annotations, links, form fields and bookmarks travel with their pages;
/// a bookmark that named a page by number is rewritten to the page's new
/// position, so it still opens the page it always opened.
///
/// # Errors
///
/// Returns [`PageOpError::NotAPermutation`] when `order` is not a permutation of
/// the document's pages, [`PageOpError::SamePath`] when `output` is `input`, and
/// [`PageOpError::Verification`] when the written file does not measure up.
pub fn reorder_pages(
    input: &Path,
    output: &Path,
    order: &[usize],
) -> Result<PageOpReport, PageOpError> {
    ensure_new_file(input, output)?;
    let source = Source::open(input)?;
    let count = source.page_count();
    let unique: BTreeSet<usize> = order.iter().copied().collect();
    if order.len() != count || unique.len() != count || unique.iter().any(|page| *page >= count) {
        return Err(PageOpError::NotAPermutation {
            count,
            given: order.len(),
        });
    }

    let new_order: Vec<ObjectId> = order.iter().map(|page| source.page_ids[*page]).collect();
    let expected: Vec<ExpectedPage> = new_order
        .iter()
        .enumerate()
        .map(|(position, id)| {
            let from = source
                .page_ids
                .iter()
                .position(|candidate| candidate == id)
                .unwrap_or(0);
            ExpectedPage {
                label: format!("page {position} (from page {from})"),
                facts: source.facts[from].clone(),
                rotation_changed: false,
            }
        })
        .collect();

    let mut report = PageOpReport::new(PageOp::Reorder, count, count);
    report.page_map = (0..count)
        .map(|page| order.iter().position(|candidate| *candidate == page))
        .collect();
    report.annotations_kept = source.facts.iter().map(|facts| facts.annots).sum();
    report.links_kept = source.facts.iter().map(|facts| facts.links).sum();

    let mut doc = source.doc.clone();
    let positions = page_positions(&new_order);
    let outline = fix_outlines(&mut doc, &positions, &source.page_ids)?;
    report.bookmarks_kept = outline.kept;
    report.bookmarks_removed = outline.removed;
    report.bookmarks_retargeted = outline.retargeted;
    let named = fix_named_destinations(&mut doc, &positions, &source.page_ids)?;
    if named > 0 {
        report.warnings.push(format!(
            "{named} named destination(s) could not be kept and were removed"
        ));
    }
    fix_open_action(&mut doc, &positions, &source.page_ids)?;
    if drop_page_labels(&mut doc) {
        report
            .warnings
            .push("page labels described the old page order, so they were removed".to_string());
    }
    flatten_pages(&mut doc, &new_order)?;
    report.objects_dropped = prune_unreachable(&mut doc);

    let structure = Structure {
        removed: BTreeSet::new(),
        order: new_order,
    };
    let (temp, report) = render_and_check(&mut doc, output, &expected, &structure, report)?;
    temp.commit(output)?;
    Ok(report)
}

/// Writes the named pages to their own file, in the order they are named.
///
/// The pages keep their annotations, links, form fields and rotation. Bookmarks
/// and destinations that pointed at a page left behind are removed; the ones
/// that pointed at a page in the new file still do.
///
/// # Errors
///
/// Returns [`PageOpError::EmptySelection`] when no page is named,
/// [`PageOpError::PageOutOfRange`] for a page the document does not have,
/// [`PageOpError::SamePath`] when `output` is `input`, and
/// [`PageOpError::Verification`] when the written file does not measure up.
pub fn extract_pages(
    input: &Path,
    output: &Path,
    pages: &[usize],
) -> Result<PageOpReport, PageOpError> {
    ensure_new_file(input, output)?;
    let source = Source::open(input)?;
    let selection = selection_ordered(&source, pages)?;
    let keep: Vec<ObjectId> = selection
        .iter()
        .map(|page| source.page_ids[*page])
        .collect();
    let removed: BTreeSet<ObjectId> = source
        .page_ids
        .iter()
        .enumerate()
        .filter(|(index, _)| !selection.contains(index))
        .map(|(_, id)| *id)
        .collect();
    let expected = expected_after_removal(&source, &keep, &removed);

    let mut report = PageOpReport::new(PageOp::Extract, source.page_count(), keep.len());
    report.page_map = (0..source.page_count())
        .map(|page| {
            if selection.contains(&page) {
                Some(selection.iter().position(|kept| *kept == page).unwrap_or(0))
            } else {
                None
            }
        })
        .collect();
    for (index, facts) in source.facts.iter().enumerate() {
        if !selection.contains(&index) {
            report.annotations_dropped += facts.annots;
            report.links_dropped += facts.links;
        }
    }

    let mut doc = source.doc.clone();
    apply_removal(&mut doc, &keep, &removed, &source.page_ids, &mut report)?;
    let structure = Structure {
        removed,
        order: keep,
    };
    let (temp, report) = render_and_check(&mut doc, output, &expected, &structure, report)?;
    temp.commit(output)?;
    Ok(report)
}

/// Writes one document as two: pages before `at`, and pages from `at` on.
///
/// Both files are built and checked before either one is moved into place, so a
/// split that fails leaves no half-written pair behind.
///
/// # Errors
///
/// Returns [`PageOpError::SplitPoint`] when `at` does not leave two non-empty
/// files, [`PageOpError::SamePath`] when an output is the input, and
/// [`PageOpError::Verification`] when either written file does not measure up.
pub fn split_pdf(
    input: &Path,
    first_output: &Path,
    second_output: &Path,
    at: usize,
) -> Result<SplitReport, PageOpError> {
    ensure_new_file(input, first_output)?;
    ensure_new_file(input, second_output)?;
    if paths_are_same(first_output, second_output) {
        return Err(PageOpError::SamePath);
    }
    let source = Source::open(input)?;
    let count = source.page_count();
    if at == 0 || at >= count {
        return Err(PageOpError::SplitPoint { at, count });
    }

    let keep_first: Vec<ObjectId> = source.page_ids[..at].to_vec();
    let keep_second: Vec<ObjectId> = source.page_ids[at..].to_vec();
    let removed_first: BTreeSet<ObjectId> = keep_second.iter().copied().collect();
    let removed_second: BTreeSet<ObjectId> = keep_first.iter().copied().collect();

    let mut first_report = PageOpReport::new(PageOp::Split, count, keep_first.len());
    first_report.page_map = (0..count)
        .map(|page| if page < at { Some(page) } else { None })
        .collect();
    for page in at..count {
        first_report.annotations_dropped += source.facts[page].annots;
        first_report.links_dropped += source.facts[page].links;
    }

    let mut second_report = PageOpReport::new(PageOp::Split, count, keep_second.len());
    second_report.page_map = (0..count)
        .map(|page| if page >= at { Some(page - at) } else { None })
        .collect();
    for page in 0..at {
        second_report.annotations_dropped += source.facts[page].annots;
        second_report.links_dropped += source.facts[page].links;
    }

    let mut first_doc = source.doc.clone();
    apply_removal(
        &mut first_doc,
        &keep_first,
        &removed_first,
        &source.page_ids,
        &mut first_report,
    )?;
    let mut second_doc = source.doc.clone();
    apply_removal(
        &mut second_doc,
        &keep_second,
        &removed_second,
        &source.page_ids,
        &mut second_report,
    )?;

    let expected_first = expected_after_removal(&source, &keep_first, &removed_first);
    let expected_second = expected_after_removal(&source, &keep_second, &removed_second);
    let (first_temp, first_report) = render_and_check(
        &mut first_doc,
        first_output,
        &expected_first,
        &Structure {
            removed: removed_first,
            order: keep_first,
        },
        first_report,
    )?;
    let (second_temp, second_report) = render_and_check(
        &mut second_doc,
        second_output,
        &expected_second,
        &Structure {
            removed: removed_second,
            order: keep_second,
        },
        second_report,
    )?;
    first_temp.commit(first_output)?;
    second_temp.commit(second_output)?;
    Ok(SplitReport {
        first: first_report,
        second: second_report,
    })
}

/// Copies pages of another PDF into this one, at `at`.
///
/// The copied pages bring their content, resources and annotations. Their
/// annotations are repointed at the new page object, and a link annotation whose
/// target was a page of the other document is dropped, because that page is not
/// in this file. Widget annotations come with their fields, which are added to
/// this document's form so they stay usable. The other document's bookmarks are
/// not imported; the report says so.
///
/// # Errors
///
/// Returns [`PageOpError::PageOutOfRange`] for a source page the other document
/// does not have or an insertion point past the end of this one, and
/// [`PageOpError::Verification`] when the written file does not measure up.
pub fn insert_pages(
    target: &Path,
    source: &Path,
    pages: &[usize],
    at: usize,
    output: &Path,
) -> Result<PageOpReport, PageOpError> {
    ensure_new_file(target, output)?;
    ensure_new_file(source, output)?;
    let target_source = Source::open(target)?;
    let insert_source = Source::open(source)?;
    if at > target_source.page_count() {
        return Err(PageOpError::PageOutOfRange {
            page: at,
            count: target_source.page_count(),
        });
    }
    let selection = selection_ordered(&insert_source, pages)?;
    let insert_ids: Vec<ObjectId> = selection
        .iter()
        .map(|page| insert_source.page_ids[*page])
        .collect();

    let mut insert_doc = insert_source.doc.clone();
    for id in &insert_ids {
        materialize_inherited(&mut insert_doc, *id)?;
    }

    let mut doc = target_source.doc.clone();
    let (copied, imported_fields, dropped_links) =
        copy_pages_into(&mut doc, &insert_doc, &insert_ids)?;

    let mut new_order: Vec<ObjectId> =
        Vec::with_capacity(target_source.page_count() + copied.len());
    new_order.extend_from_slice(&target_source.page_ids[..at]);
    new_order.extend(copied.iter().copied());
    new_order.extend_from_slice(&target_source.page_ids[at..]);

    let mut expected: Vec<ExpectedPage> = Vec::with_capacity(new_order.len());
    for id in &new_order {
        if let Some(position) = target_source
            .page_ids
            .iter()
            .position(|candidate| candidate == id)
        {
            expected.push(ExpectedPage {
                label: format!("page {} (from the document)", expected.len()),
                facts: target_source.facts[position].clone(),
                rotation_changed: false,
            });
        } else {
            let position = copied
                .iter()
                .position(|candidate| candidate == id)
                .unwrap_or(0);
            let from = selection[position];
            let mut facts = insert_source.facts[from].clone();
            let dropped = dropped_links.get(position).copied().unwrap_or(0);
            facts.annots = facts.annots.saturating_sub(dropped);
            facts.links = facts.links.saturating_sub(dropped);
            expected.push(ExpectedPage {
                label: format!("inserted page (from page {from} of the other file)"),
                facts,
                rotation_changed: false,
            });
        }
    }

    let mut report = PageOpReport::new(PageOp::Insert, target_source.page_count(), new_order.len());
    report.page_map = (0..target_source.page_count())
        .map(|page| {
            let id = target_source.page_ids[page];
            new_order.iter().position(|candidate| *candidate == id)
        })
        .collect();
    for (position, page) in copied.iter().enumerate() {
        let _ = page;
        report.page_map.push(
            new_order
                .iter()
                .position(|candidate| candidate == &copied[position]),
        );
    }
    report.form_fields_kept = imported_fields;
    report.annotations_dropped += dropped_links.iter().sum::<usize>();
    report.links_dropped += dropped_links.iter().sum::<usize>();
    if insert_source.facts.iter().any(|facts| facts.annots > 0) {
        report.warnings.push(format!(
            "the other file's pages carry {} annotation(s); they were copied with their pages",
            insert_source
                .facts
                .iter()
                .map(|facts| facts.annots)
                .sum::<usize>()
        ));
    }
    if has_outlines(&insert_source.doc) {
        report.warnings.push(
            "the other file's bookmarks belong to that file and were not imported".to_string(),
        );
    }

    let positions = page_positions(&new_order);
    let outline = fix_outlines(&mut doc, &positions, &target_source.page_ids)?;
    report.bookmarks_kept = outline.kept;
    report.bookmarks_removed = outline.removed;
    report.bookmarks_retargeted = outline.retargeted;
    fix_named_destinations(&mut doc, &positions, &target_source.page_ids)?;
    fix_open_action(&mut doc, &positions, &target_source.page_ids)?;
    if drop_page_labels(&mut doc) {
        report
            .warnings
            .push("page labels described the old page order, so they were removed".to_string());
    }
    flatten_pages(&mut doc, &new_order)?;
    report.objects_dropped = prune_unreachable(&mut doc);
    report.annotations_kept = new_order.iter().map(|id| annot_counts(&doc, *id).0).sum();
    report.links_kept = new_order.iter().map(|id| annot_counts(&doc, *id).1).sum();

    let structure = Structure {
        removed: BTreeSet::new(),
        order: new_order,
    };
    let (temp, report) = render_and_check(&mut doc, output, &expected, &structure, report)?;
    temp.commit(output)?;
    Ok(report)
}

// ---------------------------------------------------------------------------
// Shared pieces
// ---------------------------------------------------------------------------

impl PageOpReport {
    fn new(operation: PageOp, pages_before: usize, pages_after: usize) -> Self {
        Self {
            operation,
            pages_before,
            pages_after,
            output_bytes: 0,
            page_map: Vec::new(),
            rotations: Vec::new(),
            annotations_kept: 0,
            annotations_dropped: 0,
            links_kept: 0,
            links_dropped: 0,
            form_fields_kept: 0,
            form_fields_dropped: 0,
            bookmarks_kept: 0,
            bookmarks_removed: 0,
            bookmarks_retargeted: 0,
            objects_dropped: 0,
            notes_carried: 0,
            notes_dropped: 0,
            notes_moved: 0,
            notes_approximate: 0,
            checks: Vec::new(),
            warnings: Vec::new(),
        }
    }
}

/// Refuses an output path that is the file being read.
fn ensure_new_file(input: &Path, output: &Path) -> Result<(), PageOpError> {
    if paths_are_same(input, output) {
        return Err(PageOpError::SamePath);
    }
    Ok(())
}

/// Whether two paths name the same file, whether or not it exists yet.
fn paths_are_same(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => {
            let absolute = |path: &Path| -> Option<PathBuf> {
                if path.is_absolute() {
                    Some(path.to_path_buf())
                } else {
                    std::env::current_dir().ok().map(|dir| dir.join(path))
                }
            };
            match (absolute(left), absolute(right)) {
                (Some(left), Some(right)) => left == right,
                _ => false,
            }
        }
    }
}

/// The named pages, sorted and deduplicated, every one of them in range.
fn selection(source: &Source, pages: &[usize]) -> Result<Vec<usize>, PageOpError> {
    if pages.is_empty() {
        return Err(PageOpError::EmptySelection);
    }
    let mut out: Vec<usize> = Vec::with_capacity(pages.len());
    for page in pages {
        source.check_page(*page)?;
        if !out.contains(page) {
            out.push(*page);
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// The named pages in the order they were named, deduplicated, all in range.
fn selection_ordered(source: &Source, pages: &[usize]) -> Result<Vec<usize>, PageOpError> {
    if pages.is_empty() {
        return Err(PageOpError::EmptySelection);
    }
    let mut out: Vec<usize> = Vec::with_capacity(pages.len());
    for page in pages {
        source.check_page(*page)?;
        if !out.contains(page) {
            out.push(*page);
        }
    }
    Ok(out)
}

/// Links on a page that will not survive, because their target page is removed.
fn planned_link_drops(source: &Source, page_index: usize, removed: &BTreeSet<ObjectId>) -> usize {
    let page_id = source.page_ids[page_index];
    let Some(items) = source
        .doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|dict| dict.get(b"Annots").ok().cloned())
        .and_then(|object| object.as_array().ok().cloned())
    else {
        return 0;
    };
    items
        .iter()
        .filter(|item| match annot_destination(&source.doc, item) {
            Some(DestTarget::Page(id)) => removed.contains(&id),
            Some(DestTarget::Number(number)) => number_index(number, &source.page_ids)
                .map(|index| removed.contains(&source.page_ids[index]))
                .unwrap_or(true),
            None => false,
        })
        .count()
}

/// The facts of `keep`, taken from the source document, with the links that
/// point at a removed page already taken off.
fn expected_after_removal(
    source: &Source,
    keep: &[ObjectId],
    removed: &BTreeSet<ObjectId>,
) -> Vec<ExpectedPage> {
    keep.iter()
        .enumerate()
        .map(|(position, id)| {
            let from = source
                .page_ids
                .iter()
                .position(|candidate| candidate == id)
                .unwrap_or(0);
            let mut facts = source.facts[from].clone();
            let dropped = planned_link_drops(source, from, removed);
            facts.annots = facts.annots.saturating_sub(dropped);
            facts.links = facts.links.saturating_sub(dropped);
            ExpectedPage {
                label: format!("page {position} (from page {from})"),
                facts,
                rotation_changed: false,
            }
        })
        .collect()
}

/// The facts of `keep`, taken from the source document.
fn expected_from(source: &Source, keep: &[ObjectId]) -> Vec<ExpectedPage> {
    keep.iter()
        .enumerate()
        .map(|(position, id)| {
            let from = source
                .page_ids
                .iter()
                .position(|candidate| candidate == id)
                .unwrap_or(0);
            ExpectedPage {
                label: format!("page {position} (from page {from})"),
                facts: source.facts[from].clone(),
                rotation_changed: false,
            }
        })
        .collect()
}

/// Turns a word box by `delta` degrees clockwise, the way a reader turns the page.
///
/// `width` and `height` are the page as displayed *before* the turn, and
/// `rotation` is its rotation before the turn. The box goes back through
/// unrotated page space and out again in the new frame, which is the same
/// transform [`crate::pdf::text`] applies when it extracts the turned page.
fn rotate_bbox(bbox: BBox, delta: i32, width: f32, height: f32, rotation: i32) -> BBox {
    let corners = [
        (bbox.x0, bbox.y0),
        (bbox.x1, bbox.y0),
        (bbox.x0, bbox.y1),
        (bbox.x1, bbox.y1),
    ];
    let mut x0 = f32::MAX;
    let mut y0 = f32::MAX;
    let mut x1 = f32::MIN;
    let mut y1 = f32::MIN;
    for (x, y) in corners {
        let (x, y) = turn_point(x, y, delta, width, height, rotation);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    BBox { x0, y0, x1, y1 }
}

/// Turns one point by `delta` degrees clockwise, the way [`rotate_bbox`] turns a box.
///
/// The same transform, so a stroke's points and a box's corners cannot disagree
/// about where the page's turn puts them.
fn turn_point(x: f32, y: f32, delta: i32, width: f32, height: f32, rotation: i32) -> (f32, f32) {
    let (raw_width, raw_height) = if matches!(rotation, 90 | 270) {
        (height, width)
    } else {
        (width, height)
    };
    let (x, y) = match rotation {
        90 => (raw_width - y, x),
        180 => (raw_width - x, raw_height - y),
        270 => (y, raw_height - x),
        _ => (x, y),
    };
    match (rotation + delta).rem_euclid(360) {
        90 => (y, raw_width - x),
        180 => (raw_width - x, raw_height - y),
        270 => (raw_height - y, x),
        _ => (x, y),
    }
}

/// Whether the document has a bookmark tree with at least one item.
fn has_outlines(doc: &Document) -> bool {
    doc.catalog()
        .ok()
        .and_then(|catalog| catalog.get(b"Outlines").ok())
        .and_then(|object| object.as_reference().ok())
        .and_then(|id| doc.get_dictionary(id).ok())
        .map(|dict| dict.has(b"First"))
        .unwrap_or(false)
}

/// Removes pages, repairs everything that pointed at them, and flattens the tree.
fn apply_removal(
    doc: &mut Document,
    keep: &[ObjectId],
    removed: &BTreeSet<ObjectId>,
    page_numbers: &[ObjectId],
    report: &mut PageOpReport,
) -> Result<(), PageOpError> {
    let positions = page_positions(keep);
    let outline = fix_outlines(doc, &positions, page_numbers)?;
    report.bookmarks_kept = outline.kept;
    report.bookmarks_removed = outline.removed;
    report.bookmarks_retargeted = outline.retargeted;

    let named = fix_named_destinations(doc, &positions, page_numbers)?;
    if named > 0 {
        report.warnings.push(format!(
            "{named} named destination(s) pointed at a removed page and were removed"
        ));
    }
    let (fields_kept, fields_dropped) = fix_acroform(doc, removed)?;
    report.form_fields_kept = fields_kept;
    report.form_fields_dropped = fields_dropped;
    fix_open_action(doc, &positions, page_numbers)?;
    if drop_page_labels(doc) {
        report
            .warnings
            .push("page labels described the old page order, so they were removed".to_string());
    }
    let dropped_links = fix_link_annots(doc, keep, removed, &positions, page_numbers)?;
    report.annotations_dropped += dropped_links;
    report.links_dropped += dropped_links;

    flatten_pages(doc, keep)?;
    report.objects_dropped = prune_unreachable(doc);
    report.annotations_kept = keep.iter().map(|id| annot_counts(doc, *id).0).sum();
    report.links_kept = keep.iter().map(|id| annot_counts(doc, *id).1).sum();
    Ok(())
}

/// Drops link annotations on surviving pages whose target page was removed.
fn fix_link_annots(
    doc: &mut Document,
    keep: &[ObjectId],
    removed: &BTreeSet<ObjectId>,
    positions: &BTreeMap<ObjectId, usize>,
    page_numbers: &[ObjectId],
) -> Result<usize, PageOpError> {
    let mut dropped = 0;
    for page_id in keep {
        let Ok(dict) = doc.get_dictionary(*page_id) else {
            continue;
        };
        let Some(items) = dict
            .get(b"Annots")
            .ok()
            .and_then(|object| resolve(doc, object).ok())
            .and_then(|object| object.as_array().ok())
            .cloned()
        else {
            continue;
        };
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let target = annot_destination(doc, &item);
            let lost = match target {
                Some(DestTarget::Page(id)) => removed.contains(&id),
                Some(DestTarget::Number(_)) => !node_survives(target, positions, page_numbers),
                None => false,
            };
            if lost {
                dropped += 1;
            } else {
                out.push(item);
            }
        }
        let dict = doc
            .get_dictionary_mut(*page_id)
            .map_err(|err| PageOpError::Parse(err.to_string()))?;
        if out.is_empty() {
            dict.remove(b"Annots");
        } else {
            dict.set("Annots", Object::Array(out));
        }
    }
    Ok(dropped)
}

/// The page an annotation's link points at, if it is a link that points at one.
fn annot_destination(doc: &Document, annot: &Object) -> Option<DestTarget> {
    let dict = resolve(doc, annot).ok()?.as_dict().ok()?;
    if let Ok(dest) = dict.get(b"Dest") {
        return lookup_destination(doc, dest);
    }
    let action = dict.get(b"A").ok()?;
    let action = resolve(doc, action).ok()?.as_dict().ok()?;
    if !matches!(action.get(b"S").and_then(Object::as_name), Ok(b"GoTo")) {
        return None;
    }
    lookup_destination(doc, action.get(b"D").ok()?)
}

/// Copies one object graph from `source` into `target`, renumbering references.
fn copy_object(
    source: &Document,
    target: &mut Document,
    object: &Object,
    map: &mut BTreeMap<ObjectId, ObjectId>,
) -> Object {
    match object {
        Object::Reference(id) => {
            if let Some(new_id) = map.get(id) {
                return Object::Reference(*new_id);
            }
            let new_id = target.new_object_id();
            map.insert(*id, new_id);
            let Some(original) = source.objects.get(id) else {
                return Object::Null;
            };
            let copied = copy_object(source, target, original, map);
            target.objects.insert(new_id, copied);
            Object::Reference(new_id)
        }
        Object::Array(items) => Object::Array(
            items
                .iter()
                .map(|item| copy_object(source, target, item, map))
                .collect(),
        ),
        Object::Dictionary(dict) => Object::Dictionary(copy_dictionary(source, target, dict, map)),
        Object::Stream(stream) => {
            let mut copy = Stream::new(
                copy_dictionary(source, target, &stream.dict, map),
                stream.content.clone(),
            );
            copy.dict
                .set("Length", Object::Integer(copy.content.len() as i64));
            Object::Stream(copy)
        }
        other => other.clone(),
    }
}

/// The same dictionary with every reference copied into `target`.
fn copy_dictionary(
    source: &Document,
    target: &mut Document,
    dict: &Dictionary,
    map: &mut BTreeMap<ObjectId, ObjectId>,
) -> Dictionary {
    let mut out = Dictionary::new();
    for (key, value) in dict.iter() {
        out.set(key.clone(), copy_object(source, target, value, map));
    }
    out
}

/// Copies `insert_ids` from `insert` into `target`.
///
/// Returns the new page ids, how many form fields came with them, and how many
/// link annotations were dropped from each copied page because they pointed at a
/// page that is not in this document.
fn copy_pages_into(
    target: &mut Document,
    insert: &Document,
    insert_ids: &[ObjectId],
) -> Result<(Vec<ObjectId>, usize, Vec<usize>), PageOpError> {
    let mut new_ids = Vec::with_capacity(insert_ids.len());
    for source_id in insert_ids {
        let dict = insert
            .get_dictionary(*source_id)
            .map_err(|err| PageOpError::Parse(err.to_string()))?
            .clone();
        let new_id = target.new_object_id();
        let mut map: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        map.insert(*source_id, new_id);
        let mut page = Dictionary::new();
        for (key, value) in dict.iter() {
            if key.as_slice() == b"Parent" {
                continue;
            }
            page.set(key.clone(), copy_object(insert, target, value, &mut map));
        }
        page.set("Type", Object::Name(b"Page".to_vec()));
        target.objects.insert(new_id, Object::Dictionary(page));
        new_ids.push(new_id);
    }

    // A link copied with a page can only stay if the page it opens is in this
    // document. The other file's pages are not here, so its links go.
    let mut allowed: BTreeSet<ObjectId> = target.get_pages().into_values().collect();
    allowed.extend(new_ids.iter().copied());

    let mut imported_fields = 0;
    let mut dropped_links = Vec::with_capacity(new_ids.len());
    for page_id in &new_ids {
        repoint_annotations(target, *page_id)?;
        dropped_links.push(drop_foreign_links(target, *page_id, &allowed)?);
        imported_fields += import_widget_fields(target, *page_id)?;
    }
    Ok((new_ids, imported_fields, dropped_links))
}

/// Drops link annotations of a copied page that point outside this document.
fn drop_foreign_links(
    target: &mut Document,
    page_id: ObjectId,
    allowed: &BTreeSet<ObjectId>,
) -> Result<usize, PageOpError> {
    let Some(items) = target
        .get_dictionary(page_id)
        .ok()
        .and_then(|dict| dict.get(b"Annots").ok().cloned())
        .and_then(|object| object.as_array().ok().cloned())
    else {
        return Ok(0);
    };
    let mut out = Vec::with_capacity(items.len());
    let mut dropped = 0;
    for item in items {
        let keep = match annot_destination(target, &item) {
            Some(DestTarget::Page(id)) => allowed.contains(&id),
            // A page number means a position in the other file; it cannot be
            // carried across, so the link is not kept.
            Some(DestTarget::Number(_)) => false,
            None => true,
        };
        if keep {
            out.push(item);
        } else {
            dropped += 1;
        }
    }
    if dropped > 0 {
        let dict = target
            .get_dictionary_mut(page_id)
            .map_err(|err| PageOpError::Parse(err.to_string()))?;
        if out.is_empty() {
            dict.remove(b"Annots");
        } else {
            dict.set("Annots", Object::Array(out));
        }
    }
    Ok(dropped)
}

/// Points the annotations of a copied page at the page's new object.
fn repoint_annotations(target: &mut Document, page_id: ObjectId) -> Result<(), PageOpError> {
    let Some(items) = target
        .get_dictionary(page_id)
        .ok()
        .and_then(|dict| dict.get(b"Annots").ok().cloned())
        .and_then(|object| object.as_array().ok().cloned())
    else {
        return Ok(());
    };
    for item in items {
        let Ok(annot_id) = item.as_reference() else {
            continue;
        };
        if let Ok(annot) = target.get_dictionary_mut(annot_id) {
            annot.set("P", Object::Reference(page_id));
        }
    }
    Ok(())
}

/// Adds the widget fields of a copied page to this document's form.
fn import_widget_fields(target: &mut Document, page_id: ObjectId) -> Result<usize, PageOpError> {
    let Some(items) = target
        .get_dictionary(page_id)
        .ok()
        .and_then(|dict| dict.get(b"Annots").ok().cloned())
        .and_then(|object| object.as_array().ok().cloned())
    else {
        return Ok(0);
    };
    let mut fields: Vec<ObjectId> = Vec::new();
    for item in items {
        let Ok(annot_id) = item.as_reference() else {
            continue;
        };
        let Ok(annot) = target.get_dictionary(annot_id) else {
            continue;
        };
        if !matches!(
            annot.get(b"Subtype").and_then(Object::as_name),
            Ok(b"Widget")
        ) {
            continue;
        }
        let field_id = annot
            .get(b"Parent")
            .ok()
            .and_then(|object| object.as_reference().ok())
            .unwrap_or(annot_id);
        if !fields.contains(&field_id) {
            fields.push(field_id);
        }
    }
    if fields.is_empty() {
        return Ok(0);
    }
    let catalog = target
        .catalog_mut()
        .map_err(|err| PageOpError::Parse(err.to_string()))?;
    let form_id = match catalog.get(b"AcroForm").and_then(Object::as_reference) {
        Ok(id) => id,
        Err(_) => {
            let id = target.new_object_id();
            let mut form = Dictionary::new();
            form.set("Fields", Object::Array(Vec::new()));
            target.objects.insert(id, Object::Dictionary(form));
            let catalog = target
                .catalog_mut()
                .map_err(|err| PageOpError::Parse(err.to_string()))?;
            catalog.set("AcroForm", Object::Reference(id));
            id
        }
    };
    let form = target
        .get_dictionary_mut(form_id)
        .map_err(|err| PageOpError::Parse(err.to_string()))?;
    let mut existing: Vec<Object> = form
        .get(b"Fields")
        .ok()
        .and_then(|object| object.as_array().ok().cloned())
        .unwrap_or_default();
    let mut added = 0;
    for field_id in fields {
        if existing
            .iter()
            .any(|object| object.as_reference().ok() == Some(field_id))
        {
            continue;
        }
        existing.push(Object::Reference(field_id));
        added += 1;
    }
    form.set("Fields", Object::Array(existing));
    Ok(added)
}

// ---------------------------------------------------------------------------
// Notes on pages that moved or turned
// ---------------------------------------------------------------------------

/// What carrying notes to a written file did.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct NoteCarry {
    /// Notes written to the new file's sidecar.
    pub carried: usize,
    /// Notes left behind because their page is not in the new file.
    pub dropped: usize,
    /// Notes whose word index changed, because the page moved or turned.
    pub moved: usize,
    /// Notes that were placed by position alone, because the word under them
    /// could not be found on the page they now sit on.
    pub approximate: usize,
    /// Anything the caller should say about the notes, in plain words.
    pub warnings: Vec<String>,
}

/// Notes re-anchored for a written file.
pub struct ReanchoredNotes {
    /// The notes, pointed at their page and word in the new file.
    pub notes: Vec<Note>,
    /// Notes whose page the operation removed.
    pub dropped: Vec<NoteId>,
    /// How many notes changed word.
    pub moved: usize,
    /// Notes placed by position alone.
    pub approximate: Vec<NoteId>,
}

/// One page's words, as the app extracts them.
struct PageWords {
    width: f32,
    height: f32,
    rotation: i32,
    words: Vec<crate::pdf::text::WordBox>,
}

fn page_words(engine: &EngineDocument, index: usize) -> Result<PageWords, PageOpError> {
    let text = extract_page_text(engine.pdfium_document(), index)?;
    let rotation = page_rotation(engine.pdfium_document(), index)?;
    Ok(PageWords {
        width: text.page_width,
        height: text.page_height,
        rotation,
        words: text.words,
    })
}

/// Points notes at the words they were written on, in a file that came out of
/// one of the operations above.
///
/// A note remembers the word it was written on by its index among the page's
/// words. Moving pages around keeps that index valid; turning a page does not,
/// because the extractor reads a turned page in a different order. So a note's
/// own box is carried through the turn into the new frame, and the word under
/// that box is the word the note belongs to. The word's text is used to settle
/// ties, and a note whose word cannot be found is still placed where it was, and
/// counted as approximate rather than silently moved somewhere else.
///
/// # Errors
///
/// Returns [`PageOpError::PageOutOfRange`] when a note names a page the input
/// does not have, and the [`PageOpError::Pdfium`] errors for a file that cannot
/// be read.
pub fn reanchor_notes(
    old: &Path,
    new: &Path,
    report: &PageOpReport,
    notes: &[Note],
    new_hash: &str,
) -> Result<ReanchoredNotes, PageOpError> {
    let old_engine = EngineDocument::open(old)?;
    let new_engine = EngineDocument::open(new)?;
    let mut old_pages: BTreeMap<usize, PageWords> = BTreeMap::new();
    let mut new_pages: BTreeMap<usize, PageWords> = BTreeMap::new();

    let mut out = Vec::with_capacity(notes.len());
    let mut dropped = Vec::new();
    let mut approximate = Vec::new();
    let mut moved = 0;

    for note in notes {
        let from = note.anchor.page_index;
        if from >= old_engine.page_count() {
            return Err(PageOpError::PageOutOfRange {
                page: from,
                count: old_engine.page_count(),
            });
        }
        let Some(to) = report.page_map.get(from).copied().flatten() else {
            dropped.push(note.id);
            continue;
        };
        if !old_pages.contains_key(&from) {
            old_pages.insert(from, page_words(&old_engine, from)?);
        }
        if !new_pages.contains_key(&to) {
            new_pages.insert(to, page_words(&new_engine, to)?);
        }
        let before = &old_pages[&from];
        let after = &new_pages[&to];
        let delta = (after.rotation - before.rotation).rem_euclid(360);

        let mut carried = note.clone();
        carried.anchor.file_hash = new_hash.to_string();
        carried.anchor.page_index = to;

        if delta == 0 {
            if carried.anchor.word_index < after.words.len()
                && after.words[carried.anchor.word_index].text == note.anchor.word_text
            {
                out.push(carried);
                continue;
            }
        }

        let moved_box = rotate_bbox(
            note.anchor.bbox,
            delta,
            before.width,
            before.height,
            before.rotation,
        );
        match word_under(&moved_box, &note.anchor.word_text, &after.words) {
            Some(index) => {
                let word = &after.words[index];
                if index != note.anchor.word_index || to != from {
                    moved += 1;
                }
                carried.anchor.word_index = index;
                carried.anchor.line_index = word.line_index;
                carried.anchor.bbox = word.bbox;
                carried.anchor.word_text = word.text.clone();
            }
            None => {
                approximate.push(note.id);
                carried.anchor.bbox = moved_box;
            }
        }
        out.push(carried);
    }

    Ok(ReanchoredNotes {
        notes: out,
        dropped,
        moved,
        approximate,
    })
}

/// The word whose box holds the middle of `target`, preferring one that reads
/// the same as the word the note was written on.
fn word_under(
    target: &BBox,
    text: &str,
    words: &[crate::pdf::text::WordBox],
) -> Option<usize> {
    let x = (target.x0 + target.x1) / 2.0;
    let y = (target.y0 + target.y1) / 2.0;
    let mut best: Option<usize> = None;
    let mut best_area = f32::MAX;
    for (index, word) in words.iter().enumerate() {
        let bbox = word.bbox;
        if x >= bbox.x0 && x <= bbox.x1 && y >= bbox.y0 && y <= bbox.y1 {
            let area = (bbox.x1 - bbox.x0) * (bbox.y1 - bbox.y0);
            let same = word.text == text;
            let best_same = best.is_some_and(|found| words[found].text == text);
            if (same && !best_same) || (same == best_same && area < best_area) {
                best = Some(index);
                best_area = area;
            }
        }
    }
    if best.is_some() {
        return best;
    }
    // Nothing holds the point: fall back to the nearest word that reads the same.
    let mut nearest: Option<(usize, f32)> = None;
    for (index, word) in words.iter().enumerate() {
        if word.text != text {
            continue;
        }
        let cx = (word.bbox.x0 + word.bbox.x1) / 2.0;
        let cy = (word.bbox.y0 + word.bbox.y1) / 2.0;
        let distance = ((cx - x).powi(2) + (cy - y).powi(2)).sqrt();
        if distance <= 12.0 && nearest.is_none_or(|(_, best)| distance < best) {
            nearest = Some((index, distance));
        }
    }
    nearest.map(|(index, _)| index)
}

/// Carries the notes of `old_pdf` over to `new_pdf`, re-anchored.
///
/// The app keeps notes in `<name>.notes.sqlite` next to the PDF, keyed by the
/// file's hash. A page operation writes a new file, so its notes have to be
/// written to the new file's sidecar, pointed at the page and word each note now
/// belongs to. A file with no sidecar, or a sidecar with no notes, carries
/// nothing and is not an error.
///
/// # Errors
///
/// As [`reanchor_notes`], plus [`PageOpError::Store`] when a sidecar cannot be
/// read or written.
pub fn carry_notes(
    old_pdf: &Path,
    new_pdf: &Path,
    report: &PageOpReport,
) -> Result<NoteCarry, PageOpError> {
    let old_hash = file_hash(old_pdf)?;
    let sidecar = old_pdf.with_file_name({
        let mut name = old_pdf
            .file_stem()
            .map(std::ffi::OsStr::to_os_string)
            .unwrap_or_default();
        name.push(".notes.sqlite");
        name
    });
    if !sidecar.exists() {
        return Ok(NoteCarry::default());
    }
    let (store, _warning) =
        Store::open_for_pdf(old_pdf, &old_hash).map_err(|err| PageOpError::Store(err.to_string()))?;
    let notes = store
        .all_notes(&old_hash)
        .map_err(|err| PageOpError::Store(err.to_string()))?;
    if notes.is_empty() {
        return Ok(NoteCarry::default());
    }

    let new_hash = file_hash(new_pdf)?;
    let reanchored = reanchor_notes(old_pdf, new_pdf, report, &notes, &new_hash)?;
    let (mut new_store, _warning) = Store::open_for_pdf(new_pdf, &new_hash)
        .map_err(|err| PageOpError::Store(err.to_string()))?;
    let mut carried = 0;
    for note in &reanchored.notes {
        new_store
            .insert(note)
            .map_err(|err| PageOpError::Store(err.to_string()))?;
        carried += 1;
    }
    let mut warnings = Vec::new();
    if !reanchored.dropped.is_empty() {
        warnings.push(format!(
            "{} note(s) were on pages this change removed and were not carried over",
            reanchored.dropped.len()
        ));
    }
    if !reanchored.approximate.is_empty() {
        warnings.push(format!(
            "{} note(s) could not find their word on the new page and are pinned to where they \
             were instead",
            reanchored.approximate.len()
        ));
    }
    Ok(NoteCarry {
        carried,
        dropped: reanchored.dropped.len(),
        moved: reanchored.moved,
        approximate: reanchored.approximate.len(),
        warnings,
    })
}

/// The SHA-256 of a file, as the note store records it.
fn file_hash(path: &Path) -> Result<String, PageOpError> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path)?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

/// How many marks of each kind a page operation carried, and what it left behind.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct MarkCarry {
    /// Ink strokes written to the new file's sidecar.
    pub strokes: usize,
    /// Text boxes written.
    pub boxes: usize,
    /// Cover rectangles written.
    pub rects: usize,
    /// Placed images written.
    pub images: usize,
    /// Marks left behind because their page is not in the written file.
    pub dropped: usize,
    /// Marks whose geometry was turned with their page.
    pub rotated: usize,
    /// Anything the caller should say about the marks, in plain words.
    pub warnings: Vec<String>,
}

impl MarkCarry {
    /// Every mark written, of every kind.
    #[must_use]
    pub fn carried(&self) -> usize {
        self.strokes + self.boxes + self.rects + self.images
    }
}

/// Where a mark on one old page belongs in the written file.
#[derive(Debug, Clone, Copy)]
struct Turn {
    /// Page index in the written file.
    to: usize,
    /// Degrees the page was turned by.
    delta: i32,
    /// The page's displayed width before the turn.
    width: f32,
    /// The page's displayed height before the turn.
    height: f32,
    /// The page's rotation before the turn.
    rotation: i32,
}

/// A mark that can be carried across a page operation.
///
/// One trait, so the four kinds of mark that are placed by geometry share a
/// single carry path instead of four copies of it. Notes are the fifth kind and
/// are carried by [`carry_notes`], because a note is anchored to a word rather
/// than to a rectangle.
trait CarriedMark: Clone {
    /// The page in the old file this mark sits on.
    fn page(&self) -> usize;

    /// Puts the mark on `page` of the written file.
    fn land_on(&mut self, page: usize);

    /// Turns the mark with its page, when the page was turned.
    fn turn(&mut self, turn: Turn);
}

impl CarriedMark for InkStroke {
    fn page(&self) -> usize {
        self.page_index
    }

    fn land_on(&mut self, page: usize) {
        self.page_index = page;
    }

    fn turn(&mut self, turn: Turn) {
        if turn.delta == 0 {
            return;
        }
        self.points = self
            .points
            .iter()
            .map(|point| {
                let (x, y) = turn_point(point.x, point.y, turn.delta, turn.width, turn.height, turn.rotation);
                PdfPoint { x, y }
            })
            .collect();
    }
}

impl CarriedMark for TextBox {
    fn page(&self) -> usize {
        self.page_index
    }

    fn land_on(&mut self, page: usize) {
        self.page_index = page;
    }

    fn turn(&mut self, turn: Turn) {
        self.bbox = rotate_bbox(self.bbox, turn.delta, turn.width, turn.height, turn.rotation);
    }
}

impl CarriedMark for RectMark {
    fn page(&self) -> usize {
        self.page_index
    }

    fn land_on(&mut self, page: usize) {
        self.page_index = page;
    }

    fn turn(&mut self, turn: Turn) {
        self.bbox = rotate_bbox(self.bbox, turn.delta, turn.width, turn.height, turn.rotation);
    }
}

impl CarriedMark for ImageMark {
    fn page(&self) -> usize {
        self.page_index
    }

    fn land_on(&mut self, page: usize) {
        self.page_index = page;
    }

    fn turn(&mut self, turn: Turn) {
        self.bbox = rotate_bbox(self.bbox, turn.delta, turn.width, turn.height, turn.rotation);
    }
}

/// Carries `marks` onto the pages of the written file.
///
/// A mark whose page the operation kept keeps its place, turned with the page if
/// the page was turned; a mark whose page the operation removed is dropped and
/// counted. Pure: the caller decides where the result goes.
fn carry_kind<M: CarriedMark>(
    marks: Vec<M>,
    turns: &BTreeMap<usize, Turn>,
    dropped: &mut usize,
    rotated: &mut usize,
) -> Vec<M> {
    let mut out = Vec::with_capacity(marks.len());
    for mut mark in marks {
        let from = mark.page();
        let Some(turn) = turns.get(&from).copied() else {
            *dropped += 1;
            continue;
        };
        mark.land_on(turn.to);
        if turn.delta != 0 {
            *rotated += 1;
        }
        mark.turn(turn);
        out.push(mark);
    }
    out
}

/// Carries the ink, text boxes, covers and placed images of `old_pdf` over to `new_pdf`.
///
/// The companion of [`carry_notes`] for the marks that are placed by geometry: a
/// page operation writes a new file, so its marks have to be written to the new
/// file's sidecar, on the page each one now belongs to, turned with the page when
/// the page was turned. A mark on a page the operation removed is dropped and
/// counted. A file with no sidecar, or a sidecar with no marks, carries nothing
/// and is not an error.
///
/// # Errors
///
/// As [`reanchor_notes`], plus [`PageOpError::Store`] when a sidecar cannot be
/// read or written.
pub fn carry_marks(
    old_pdf: &Path,
    new_pdf: &Path,
    report: &PageOpReport,
) -> Result<MarkCarry, PageOpError> {
    let old_hash = file_hash(old_pdf)?;
    let sidecar = sidecar_path(old_pdf);
    if !sidecar.exists() {
        return Ok(MarkCarry::default());
    }

    let (old_store, _warning) =
        Store::open_for_pdf(old_pdf, &old_hash).map_err(|err| PageOpError::Store(err.to_string()))?;
    let mut strokes = Vec::new();
    let mut boxes = Vec::new();
    let mut rects = Vec::new();
    let mut images = Vec::new();
    for page in 0..report.pages_before {
        strokes.extend(
            old_store
                .strokes_for_page(&old_hash, page)
                .map_err(|err| PageOpError::Store(err.to_string()))?,
        );
        boxes.extend(
            old_store
                .boxes_for_page(&old_hash, page)
                .map_err(|err| PageOpError::Store(err.to_string()))?,
        );
        rects.extend(
            old_store
                .rects_for_page(&old_hash, page)
                .map_err(|err| PageOpError::Store(err.to_string()))?,
        );
        images.extend(
            old_store
                .images_for_page(&old_hash, page)
                .map_err(|err| PageOpError::Store(err.to_string()))?,
        );
    }
    if strokes.is_empty() && boxes.is_empty() && rects.is_empty() && images.is_empty() {
        return Ok(MarkCarry::default());
    }

    // One turn per page that survived, read from the two files rather than from
    // the operation's own report, so a rotation the report did not mention cannot
    // leave a mark pointing the wrong way.
    let old_engine = EngineDocument::open(old_pdf)?;
    let new_engine = EngineDocument::open(new_pdf)?;
    let mut turns: BTreeMap<usize, Turn> = BTreeMap::new();
    for (from, to) in report.page_map.iter().enumerate() {
        let Some(to) = *to else {
            continue;
        };
        if from >= report.pages_before || to >= report.pages_after {
            continue;
        }
        let before = page_words(&old_engine, from)?;
        let after = page_words(&new_engine, to)?;
        turns.insert(
            from,
            Turn {
                to,
                delta: (after.rotation - before.rotation).rem_euclid(360),
                width: before.width,
                height: before.height,
                rotation: before.rotation,
            },
        );
    }

    let mut dropped = 0usize;
    let mut rotated = 0usize;
    let carried_strokes = carry_kind(strokes, &turns, &mut dropped, &mut rotated);
    let carried_boxes = carry_kind(boxes, &turns, &mut dropped, &mut rotated);
    let carried_rects = carry_kind(rects, &turns, &mut dropped, &mut rotated);
    let carried_images = carry_kind(images, &turns, &mut dropped, &mut rotated);

    let new_hash = file_hash(new_pdf)?;
    let (mut new_store, _warning) =
        Store::open_for_pdf(new_pdf, &new_hash).map_err(|err| PageOpError::Store(err.to_string()))?;
    for stroke in &carried_strokes {
        new_store
            .insert_stroke(&new_hash, stroke)
            .map_err(|err| PageOpError::Store(err.to_string()))?;
    }
    for text_box in &carried_boxes {
        new_store
            .insert_box(&new_hash, text_box)
            .map_err(|err| PageOpError::Store(err.to_string()))?;
    }
    for rect in &carried_rects {
        new_store
            .insert_rect(&new_hash, rect)
            .map_err(|err| PageOpError::Store(err.to_string()))?;
    }
    for image in &carried_images {
        new_store
            .insert_image(&new_hash, image)
            .map_err(|err| PageOpError::Store(err.to_string()))?;
    }

    let mut warnings = Vec::new();
    if dropped > 0 {
        warnings.push(format!(
            "{dropped} mark(s) were on pages this change removed and were not carried over"
        ));
    }

    Ok(MarkCarry {
        strokes: carried_strokes.len(),
        boxes: carried_boxes.len(),
        rects: carried_rects.len(),
        images: carried_images.len(),
        dropped,
        rotated,
        warnings,
    })
}

/// Everything a page operation carried from one file to another.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct CarryReport {
    /// Notes, re-anchored to the word they belong to.
    pub notes: NoteCarry,
    /// Ink, text boxes, covers and placed images, turned with their page.
    pub marks: MarkCarry,
}

impl CarryReport {
    /// Every mark of every kind written to the new file.
    #[must_use]
    pub fn carried(&self) -> usize {
        self.notes.carried + self.marks.carried()
    }

    /// Every mark left behind because its page is gone.
    #[must_use]
    pub fn dropped(&self) -> usize {
        self.notes.dropped + self.marks.dropped
    }

    /// Everything the caller should say, in plain words.
    #[must_use]
    pub fn warnings(&self) -> Vec<String> {
        let mut out = self.notes.warnings.clone();
        out.extend(self.marks.warnings.iter().cloned());
        out
    }
}

/// Carries every mark of `old_pdf` over to `new_pdf`: notes by their word, ink,
/// text boxes, covers and placed images by their page.
///
/// This is the one call a page operation's caller needs. It is deliberately not
/// folded into the operations themselves: they write the file and verify it
/// first, and a sidecar that cannot be written must not undo a file that is
/// already correct.
///
/// # Errors
///
/// [`PageOpError::Store`] when either sidecar cannot be read or written, and the
/// [`reanchor_notes`] errors for a file whose words cannot be read.
pub fn carry_everything(
    old_pdf: &Path,
    new_pdf: &Path,
    report: &PageOpReport,
) -> Result<CarryReport, PageOpError> {
    let notes = carry_notes(old_pdf, new_pdf, report)?;
    let marks = carry_marks(old_pdf, new_pdf, report)?;
    Ok(CarryReport { notes, marks })
}

/// What a split carried into each of the two files it wrote.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct SplitCarry {
    /// Marks written to the file holding the pages before the split point.
    pub first: CarryReport,
    /// Marks written to the file holding the pages from the split point on.
    pub second: CarryReport,
}

impl SplitCarry {
    /// Every mark written to either file.
    #[must_use]
    pub fn carried(&self) -> usize {
        self.first.carried() + self.second.carried()
    }

    /// Every mark left behind, which for a split is only a mark whose page went
    /// to neither file, so it is normally zero.
    #[must_use]
    pub fn dropped(&self) -> usize {
        self.first.dropped() + self.second.dropped()
    }
}

/// Carries the marks of `old_pdf` into both files a split wrote.
///
/// A split writes two files from one page map. Each of the two reports already
/// says which pages it took and where they landed, so each file is carried with
/// its own map: a mark follows its page into the file that page went to, and a
/// page the other file took is not a lost mark. That is why the per-file
/// "dropped" counts are cleared here and the warning that goes with them is
/// dropped: a mark on the other side of the split point is not left behind.
///
/// # Errors
///
/// As [`carry_everything`].
pub fn carry_split(
    old_pdf: &Path,
    first_pdf: &Path,
    second_pdf: &Path,
    report: &SplitReport,
) -> Result<SplitCarry, PageOpError> {
    let mut first = carry_everything(old_pdf, first_pdf, &report.first)?;
    let mut second = carry_everything(old_pdf, second_pdf, &report.second)?;

    for carry in [&mut first, &mut second] {
        carry.notes.dropped = 0;
        carry.marks.dropped = 0;
        carry.notes.warnings.retain(|line| !line.contains("removed"));
        carry.marks.warnings.retain(|line| !line.contains("removed"));
    }

    Ok(SplitCarry { first, second })
}

/// The sidecar database that sits next to `pdf_path`.
fn sidecar_path(pdf_path: &Path) -> PathBuf {
    pdf_path.with_file_name({
        let mut name = pdf_path
            .file_stem()
            .map(std::ffi::OsStr::to_os_string)
            .unwrap_or_default();
        name.push(".notes.sqlite");
        name
    })
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::fs;
    use std::sync::Once;

    use lopdf::dictionary;

    use super::*;

    type TestResult = Result<(), Box<dyn Error>>;

    // The page tools read text back through PDFium, so the tests need the same
    // library the app loads at runtime. `PDFIUM_DLL` wins when it is set; this
    // only supplies the usual build-time location when it is not. Tests run
    // single-threaded (`cargo test -- --test-threads=1`) because the library is
    // bound once per process.
    static PDFIUM: Once = Once::new();

    fn bind_pdfium() {
        PDFIUM.call_once(|| {
            if env::var_os("PDFIUM_DLL").is_none() {
                let path = Path::new("/tmp/pdfium/lib/libpdfium.so");
                if path.exists() {
                    env::set_var("PDFIUM_DLL", path);
                }
            }
        });
    }

    use std::env;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> std::io::Result<Self> {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = env::temp_dir().join(format!(
                "rustynotes_pages_{}_{}_{}",
                std::process::id(),
                label,
                seq
            ));
            fs::create_dir_all(&path)?;
            Ok(Self { path })
        }

        fn join(&self, name: &str) -> PathBuf {
            self.path.join(name)
        }

        fn entries(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.path)
                .map(|entries| {
                    entries
                        .filter_map(|entry| entry.ok())
                        .map(|entry| entry.file_name().to_string_lossy().to_string())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    /// A three-page handout-shaped fixture:
    ///
    /// * page 0 sits under a nested `/Pages` node and inherits its `/MediaBox`
    ///   from the root, its `/Resources` and a `/Rotate 90` from that node; it
    ///   carries a text annotation and a link to page 2;
    /// * page 1 carries a form field widget (a merged field and widget);
    /// * page 2 is a plain page, the target of the link and of a bookmark;
    /// * the outline has a top-level item, an item with a child, and an item that
    ///   names its page by number;
    /// * a named destination points at page 0 and another at page 2;
    /// * `/OpenAction` opens page 0 and `/PageLabels` describes the page order.
    fn build_fixture() -> Vec<u8> {
        let mut doc = Document::with_version("1.5");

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

        let contents: Vec<ObjectId> = ["Page one", "Page two", "Page three"]
            .iter()
            .map(|text| {
                let body = format!("BT /F1 24 Tf 72 700 Td ({text}) Tj ET").into_bytes();
                let mut stream = Stream::new(Dictionary::new(), body);
                let length = stream.content.len() as i64;
                stream.dict.set("Length", Object::Integer(length));
                doc.add_object(Object::Stream(stream))
            })
            .collect();

        let page0 = doc.new_object_id();
        let page1 = doc.new_object_id();
        let page2 = doc.new_object_id();
        let node = doc.new_object_id();
        let root = doc.new_object_id();

        let text_annot = doc.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Text",
            "Rect" => vec![100.into(), 100.into(), 120.into(), 120.into()],
            "Contents" => Object::string_literal("a note in the margin"),
            "P" => Object::Reference(page0),
        });
        let link_annot = doc.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => vec![72.into(), 690.into(), 300.into(), 720.into()],
            "Dest" => vec![Object::Reference(page2), Object::Name(b"Fit".to_vec())],
            "P" => Object::Reference(page0),
        });
        let widget = doc.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Widget",
            "FT" => "Tx",
            "T" => Object::string_literal("patient"),
            "Rect" => vec![72.into(), 600.into(), 300.into(), 620.into()],
            "P" => Object::Reference(page1),
        });

        doc.objects.insert(
            page0,
            Object::Dictionary(dictionary! {
                "Type" => "Page",
                "Parent" => Object::Reference(node),
                "Contents" => Object::Reference(contents[0]),
                "Annots" => vec![Object::Reference(text_annot), Object::Reference(link_annot)],
            }),
        );
        doc.objects.insert(
            page1,
            Object::Dictionary(dictionary! {
                "Type" => "Page",
                "Parent" => Object::Reference(root),
                "Contents" => Object::Reference(contents[1]),
                "Resources" => Object::Reference(resources),
                "Annots" => vec![Object::Reference(widget)],
            }),
        );
        doc.objects.insert(
            page2,
            Object::Dictionary(dictionary! {
                "Type" => "Page",
                "Parent" => Object::Reference(root),
                "Contents" => Object::Reference(contents[2]),
                "Resources" => Object::Reference(resources),
            }),
        );
        doc.objects.insert(
            node,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Parent" => Object::Reference(root),
                "Kids" => vec![Object::Reference(page0)],
                "Count" => 1,
                "Rotate" => 90,
                "Resources" => Object::Reference(resources),
            }),
        );
        doc.objects.insert(
            root,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![
                    Object::Reference(node),
                    Object::Reference(page1),
                    Object::Reference(page2),
                ],
                "Count" => 3,
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            }),
        );

        let outlines = doc.new_object_id();
        let item_middle = doc.new_object_id();
        let item_start = doc.add_object(dictionary! {
            "Title" => Object::string_literal("Start"),
            "Parent" => Object::Reference(outlines),
            "Dest" => vec![Object::Reference(page0), Object::Name(b"Fit".to_vec())],
            "Next" => Object::Reference(item_middle),
        });
        let item_child = doc.add_object(dictionary! {
            "Title" => Object::string_literal("Child"),
            "Parent" => Object::Reference(item_middle),
            "Dest" => vec![Object::Reference(page2), Object::Name(b"Fit".to_vec())],
        });
        let item_number = doc.add_object(dictionary! {
            "Title" => Object::string_literal("By number"),
            "Parent" => Object::Reference(outlines),
            "Dest" => vec![2.into(), Object::Name(b"Fit".to_vec())],
            "Prev" => Object::Reference(item_middle),
        });
        doc.objects.insert(
            item_middle,
            Object::Dictionary(dictionary! {
                "Title" => Object::string_literal("Middle"),
                "Parent" => Object::Reference(outlines),
                "Dest" => vec![Object::Reference(page1), Object::Name(b"XYZ".to_vec()), 0.into(), 792.into(), 0.into()],
                "Prev" => Object::Reference(item_start),
                "Next" => Object::Reference(item_number),
                "First" => Object::Reference(item_child),
                "Last" => Object::Reference(item_child),
                "Count" => 1,
            }),
        );
        doc.objects.insert(
            outlines,
            Object::Dictionary(dictionary! {
                "Type" => "Outlines",
                "First" => Object::Reference(item_start),
                "Last" => Object::Reference(item_number),
                "Count" => 4,
            }),
        );

        let form = doc.add_object(dictionary! {
            "Fields" => vec![Object::Reference(widget)],
        });
        let names = doc.add_object(dictionary! {
            "Names" => vec![
                Object::string_literal("start"),
                vec![Object::Reference(page0), Object::Name(b"Fit".to_vec())].into(),
                Object::string_literal("gone"),
                vec![Object::Reference(page2), Object::Name(b"Fit".to_vec())].into(),
            ],
        });
        let mut names_dict = Dictionary::new();
        names_dict.set("Dests", Object::Reference(names));

        let mut catalog = dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(root),
            "Outlines" => Object::Reference(outlines),
            "AcroForm" => Object::Reference(form),
            "Names" => Object::Dictionary(names_dict),
            "OpenAction" => vec![Object::Reference(page0), Object::Name(b"Fit".to_vec())],
        };
        catalog.set(
            "PageLabels",
            dictionary! { "Nums" => vec![0.into(), dictionary! { "S" => "D" }.into()] },
        );
        let catalog = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog));

        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("fixture saves");
        bytes
    }

    fn write_fixture(dir: &TempDir, name: &str) -> Result<PathBuf, Box<dyn Error>> {
        let path = dir.join(name);
        fs::write(&path, build_fixture())?;
        Ok(path)
    }

    /// The measured facts of every page of a file.
    fn facts(path: &Path) -> Result<Vec<PageFacts>, Box<dyn Error>> {
        let doc = Document::load(path)?;
        let ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
        Ok(measure(path, &doc, &ids)?)
    }

    fn words(path: &Path) -> Result<Vec<String>, Box<dyn Error>> {
        Ok(facts(path)?
            .into_iter()
            .map(|page| page.words.join(" "))
            .collect())
    }

    #[test]
    fn rotate_turns_the_page_a_reader_sees_and_its_text_frame() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("rotate")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");
        let before = facts(&input)?;
        assert_eq!(before[0].rotation, 90, "page 0 inherits /Rotate 90");

        let report = rotate_pages(&input, &output, &[0], 90)?;
        assert_eq!(report.operation, PageOp::Rotate);
        assert_eq!(report.pages_before, 3);
        assert_eq!(report.pages_after, 3);
        assert_eq!(report.rotations.len(), 1);
        assert_eq!(
            report.rotations[0],
            RotationChange {
                page: 0,
                before: 90,
                after: 180
            }
        );

        let after = facts(&output)?;
        assert_eq!(after[0].rotation, 180);
        // Page 0 inherits /Rotate 90, so a half turn takes it to 180 and the
        // displayed box turns back from 792x612 to 612x792.
        assert!(
            (after[0].width - before[0].height).abs() < 0.5
                && (after[0].height - before[0].width).abs() < 0.5,
            "a half turn turns the displayed box: {}x{} became {}x{}",
            before[0].width,
            before[0].height,
            after[0].width,
            after[0].height
        );
        assert_eq!(after[0].words, before[0].words, "the text is untouched");
        // Every word box moved the way a half turn moves it.
        for (was, now) in before[0].boxes.iter().zip(after[0].boxes.iter()) {
            let want = rotate_bbox(
                *was,
                90,
                before[0].width,
                before[0].height,
                before[0].rotation,
            );
            assert!(
                (want.x0 - now.x0).abs() < 2.0
                    && (want.y0 - now.y0).abs() < 2.0
                    && (want.x1 - now.x1).abs() < 2.0
                    && (want.y1 - now.y1).abs() < 2.0,
                "word box {was:?} should read as {want:?}, got {now:?}"
            );
        }
        assert_eq!(after[0].annots, 2, "both annotations stay on the page");
        assert!(
            report
                .warnings
                .iter()
                .any(|line| line.contains("annotation")),
            "the report should say the page carries annotations: {:?}",
            report.warnings
        );
        Ok(())
    }

    #[test]
    fn rotate_by_a_quarter_turn_swaps_the_displayed_size() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("rotate_quarter")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");
        let before = facts(&input)?;

        rotate_pages(&input, &output, &[1], 90)?;
        let after = facts(&output)?;
        assert_eq!(after[1].rotation, 90);
        assert!(
            (after[1].width - before[1].height).abs() < 0.5
                && (after[1].height - before[1].width).abs() < 0.5,
            "a quarter turn swaps width and height: {}x{} became {}x{}",
            before[1].width,
            before[1].height,
            after[1].width,
            after[1].height
        );
        assert_eq!(after[1].words, before[1].words);
        assert_eq!(after[1].annots, 1, "the form field stays on the page");
        Ok(())
    }

    #[test]
    fn rotate_wraps_past_a_full_turn() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("rotate_wrap")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");
        let report = rotate_pages(&input, &output, &[0], 270)?;
        assert_eq!(report.rotations[0].after, 0);
        assert_eq!(facts(&output)?[0].rotation, 0);
        Ok(())
    }

    #[test]
    fn rotate_refuses_bad_input_without_writing() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("rotate_refuse")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");

        assert!(matches!(
            rotate_pages(&input, &output, &[0], 45),
            Err(PageOpError::BadRotation(45))
        ));
        assert!(matches!(
            rotate_pages(&input, &output, &[0], 0),
            Err(PageOpError::BadRotation(0))
        ));
        assert!(matches!(
            rotate_pages(&input, &output, &[3], 90),
            Err(PageOpError::PageOutOfRange { page: 3, count: 3 })
        ));
        assert!(matches!(
            rotate_pages(&input, &output, &[], 90),
            Err(PageOpError::EmptySelection)
        ));
        assert!(matches!(
            rotate_pages(&input, &input, &[0], 90),
            Err(PageOpError::SamePath)
        ));
        assert!(!output.exists(), "a refused rotation writes nothing");
        Ok(())
    }

    #[test]
    fn delete_removes_the_page_its_bookmarks_and_its_links() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("delete")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");
        let before = fs::read(&input)?;

        let report = delete_pages(&input, &output, &[2])?;
        assert_eq!(report.pages_after, 2);
        assert_eq!(report.page_map, vec![Some(0), Some(1), None]);
        assert!(
            report.bookmarks_removed >= 1,
            "the bookmark on the removed page goes with it: {:?}",
            report.bookmarks_removed
        );
        assert!(
            report.links_dropped >= 1,
            "the link from page 0 to the removed page is dropped"
        );
        assert_eq!(
            fs::read(&input)?,
            before,
            "the input file is never modified"
        );

        let after = facts(&output)?;
        assert_eq!(after.len(), 2);
        assert_eq!(after[0].words, vec!["Page".to_string(), "one".to_string()]);
        assert_eq!(
            after[0].annots, 1,
            "the text annotation stays, the link to the removed page is gone"
        );
        assert_eq!(after[1].words, vec!["Page".to_string(), "two".to_string()]);

        // The removed page's object is not in the file at all.
        let bytes = fs::read(&output)?;
        assert!(!String::from_utf8_lossy(&bytes).contains("Page three"));
        Ok(())
    }

    #[test]
    fn delete_the_first_page_moves_the_open_action() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("delete_first")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");

        let report = delete_pages(&input, &output, &[0])?;
        assert!(report.bookmarks_removed >= 1, "the Start bookmark goes");
        let doc = Document::load(&output)?;
        let catalog = doc.catalog()?;
        assert!(
            catalog.get(b"OpenAction").is_err(),
            "/OpenAction pointed at the removed page, so it is gone"
        );
        assert_eq!(facts(&output)?.len(), 2);
        Ok(())
    }

    #[test]
    fn delete_refuses_to_leave_a_document_with_no_pages() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("delete_all")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");
        assert!(matches!(
            delete_pages(&input, &output, &[0, 1, 2]),
            Err(PageOpError::NoPagesLeft { count: 3 })
        ));
        assert!(!output.exists());
        Ok(())
    }

    #[test]
    fn reorder_puts_the_pages_in_the_requested_order_and_retargets_bookmarks() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("reorder")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");

        let report = reorder_pages(&input, &output, &[2, 0, 1])?;
        assert_eq!(report.page_map, vec![Some(1), Some(2), Some(0)]);
        assert!(
            report.bookmarks_retargeted >= 1,
            "the bookmark that named page 2 by number is rewritten: {report:?}"
        );
        let pages = words(&output)?;
        assert_eq!(pages[0], "Page three");
        assert_eq!(pages[1], "Page one");
        assert_eq!(pages[2], "Page two");

        // The numeric destination now names the page in its new position.
        let doc = Document::load(&output)?;
        let mut found = None;
        for (_, object) in doc.objects.iter() {
            if let Ok(dict) = object.as_dict() {
                if matches!(
                    dict.get(b"Title").and_then(Object::as_str),
                    Ok(b"By number")
                ) {
                    found = dict
                        .get(b"Dest")
                        .ok()
                        .and_then(|dest| dest.as_array().ok())
                        .and_then(|items| items.first())
                        .and_then(|first| first.as_i64().ok());
                }
            }
        }
        assert_eq!(
            found,
            Some(3),
            "the destination named page 2 (1-based), which is now page 3"
        );
        Ok(())
    }

    #[test]
    fn reorder_refuses_an_order_that_is_not_a_permutation() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("reorder_refuse")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");
        assert!(matches!(
            reorder_pages(&input, &output, &[0, 1]),
            Err(PageOpError::NotAPermutation { count: 3, given: 2 })
        ));
        assert!(matches!(
            reorder_pages(&input, &output, &[0, 0, 1]),
            Err(PageOpError::NotAPermutation { .. })
        ));
        assert!(!output.exists());
        Ok(())
    }

    #[test]
    fn extract_writes_only_the_named_pages_in_the_named_order() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("extract")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");

        let report = extract_pages(&input, &output, &[2, 0])?;
        assert_eq!(report.pages_before, 3);
        assert_eq!(report.pages_after, 2);
        assert_eq!(report.page_map, vec![Some(1), None, Some(0)]);
        let pages = words(&output)?;
        assert_eq!(
            pages,
            vec!["Page three".to_string(), "Page one".to_string()]
        );
        let after = facts(&output)?;
        assert_eq!(after[1].annots, 2, "page 0 keeps its two annotations");
        assert_eq!(after[1].rotation, 90, "and the rotation it had");
        Ok(())
    }

    #[test]
    fn split_writes_two_checked_files_and_leaves_nothing_when_it_fails() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("split")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let first = dir.join("first.pdf");
        let second = dir.join("second.pdf");

        let report = split_pdf(&input, &first, &second, 1)?;
        assert_eq!(report.first.pages_after, 1);
        assert_eq!(report.second.pages_after, 2);
        assert_eq!(words(&first)?, vec!["Page one".to_string()]);
        assert_eq!(
            words(&second)?,
            vec!["Page two".to_string(), "Page three".to_string()]
        );

        let bad_first = dir.join("bad_first.pdf");
        let bad_second = dir.join("bad_second.pdf");
        assert!(matches!(
            split_pdf(&input, &bad_first, &bad_second, 0),
            Err(PageOpError::SplitPoint { at: 0, count: 3 })
        ));
        assert!(!bad_first.exists() && !bad_second.exists());
        let leftovers = dir
            .entries()
            .into_iter()
            .filter(|name| name.contains("rn-"))
            .collect::<Vec<_>>();
        assert!(
            leftovers.is_empty(),
            "no temporary files left: {leftovers:?}"
        );
        Ok(())
    }

    #[test]
    fn insert_copies_a_page_with_its_annotations_and_drops_links_that_cannot_resolve() -> TestResult
    {
        bind_pdfium();
        let dir = TempDir::new("insert")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");

        let report = insert_pages(&input, &input, &[0], 1, &output)?;
        assert_eq!(report.pages_before, 3);
        assert_eq!(report.pages_after, 4);
        assert_eq!(
            report.page_map,
            vec![Some(0), Some(2), Some(3), Some(1)],
            "the copied page lands at position 1"
        );
        let pages = words(&output)?;
        assert_eq!(
            pages,
            vec![
                "Page one".to_string(),
                "Page one".to_string(),
                "Page two".to_string(),
                "Page three".to_string()
            ]
        );
        let after = facts(&output)?;
        assert_eq!(after[1].rotation, 90, "the copy keeps its rotation");
        assert_eq!(
            after[1].annots, 1,
            "the text annotation is copied; the link to the other file's page is dropped"
        );
        assert!(report.annotations_dropped >= 1);
        Ok(())
    }

    #[test]
    fn insert_keeps_a_form_field_usable() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("insert_form")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");

        let report = insert_pages(&input, &input, &[1], 0, &output)?;
        assert_eq!(report.pages_after, 4);
        let doc = Document::load(&output)?;
        let catalog = doc.catalog()?;
        let form = catalog
            .get(b"AcroForm")
            .and_then(Object::as_reference)
            .and_then(|id| doc.get_dictionary(id))?;
        let fields = form.get(b"Fields")?.as_array()?;
        assert_eq!(fields.len(), 2, "the inserted widget joins the form");
        assert_eq!(report.form_fields_kept, 1);
        Ok(())
    }

    #[test]
    fn compare_facts_rejects_a_result_that_does_not_match() {
        let page = PageFacts {
            width: 612.0,
            height: 792.0,
            rotation: 0,
            words: vec!["Page".to_string(), "one".to_string()],
            boxes: Vec::new(),
            chars: "Pageone".to_string(),
            annots: 1,
            links: 0,
        };
        let expected = vec![ExpectedPage {
            label: "page 0".to_string(),
            facts: page.clone(),
            rotation_changed: false,
        }];
        let mut checks = Vec::new();
        let mut warnings = Vec::new();
        assert!(compare_facts(
            std::slice::from_ref(&page),
            &expected,
            &mut checks,
            &mut warnings
        )
        .is_ok());

        let mut wrong = page.clone();
        wrong.words = vec!["Page".to_string(), "two".to_string()];
        assert!(matches!(
            compare_facts(&[wrong], &expected, &mut checks, &mut warnings),
            Err(PageOpError::Verification(_))
        ));

        let mut wrong = page.clone();
        wrong.rotation = 90;
        assert!(matches!(
            compare_facts(&[wrong], &expected, &mut checks, &mut warnings),
            Err(PageOpError::Verification(_))
        ));

        let mut wrong = page.clone();
        wrong.annots = 0;
        assert!(matches!(
            compare_facts(&[wrong], &expected, &mut checks, &mut warnings),
            Err(PageOpError::Verification(_))
        ));
    }

    #[test]
    fn a_page_that_does_not_exist_is_refused_by_every_operation() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("range")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");
        for result in [
            delete_pages(&input, &output, &[9]).map(|_| ()),
            extract_pages(&input, &output, &[9]).map(|_| ()),
            insert_pages(&input, &input, &[9], 0, &output).map(|_| ()),
        ] {
            assert!(matches!(result, Err(PageOpError::PageOutOfRange { .. })));
        }
        assert!(!output.exists());
        Ok(())
    }

    /// The share of dark pixels in each quadrant of a rendered page:
    /// top-left, top-right, bottom-left, bottom-right.
    fn ink_quadrants(path: &Path, page: usize, width_px: u32) -> Result<[f32; 4], Box<dyn Error>> {
        let doc = EngineDocument::open(path)?;
        let rendered = doc.render_page(page, width_px)?;
        let width = rendered.width_px as usize;
        let height = rendered.height_px as usize;
        let mut counts = [0usize; 4];
        let mut total = [0usize; 4];
        for y in 0..height {
            for x in 0..width {
                let offset = (y * width + x) * 4;
                let pixel = &rendered.rgba[offset..offset + 4];
                let dark =
                    (u32::from(pixel[0]) + u32::from(pixel[1]) + u32::from(pixel[2])) / 3 < 200;
                let quadrant = usize::from(x >= width / 2) + 2 * usize::from(y >= height / 2);
                total[quadrant] += 1;
                if dark {
                    counts[quadrant] += 1;
                }
            }
        }
        Ok([
            counts[0] as f32 / total[0] as f32,
            counts[1] as f32 / total[1] as f32,
            counts[2] as f32 / total[2] as f32,
            counts[3] as f32 / total[3] as f32,
        ])
    }

    #[test]
    fn a_turned_page_is_turned_for_a_reader_too() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("render")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let output = dir.join("out.pdf");

        // Page 0 starts at /Rotate 90 and is turned to 180.
        let before = ink_quadrants(&input, 0, 400)?;
        rotate_pages(&input, &output, &[0], 90)?;
        let after = ink_quadrants(&output, 0, 400)?;

        // A half turn moves the ink to the opposite quadrant.
        let expect = [before[3], before[2], before[1], before[0]];
        for (index, (got, want)) in after.iter().zip(expect.iter()).enumerate() {
            assert!(
                (got - want).abs() < 0.06,
                "quadrant {index} holds {got:.3} of the ink, expected {want:.3} (before {before:?}, \
                 after {after:?})"
            );
        }
        Ok(())
    }

    #[test]
    fn the_output_of_one_operation_is_a_usable_input_for_the_next() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("chain")?;
        let input = write_fixture(&dir, "in.pdf")?;

        let turned = dir.join("turned.pdf");
        rotate_pages(&input, &turned, &[0, 1], 90)?;

        let trimmed = dir.join("trimmed.pdf");
        let report = delete_pages(&turned, &trimmed, &[2])?;
        assert_eq!(report.pages_after, 2);
        assert_eq!(facts(&trimmed)?[0].rotation, 180, "the turn survives");

        let ordered = dir.join("ordered.pdf");
        reorder_pages(&trimmed, &ordered, &[1, 0])?;
        let pages = words(&ordered)?;
        assert_eq!(pages, vec!["Page two".to_string(), "Page one".to_string()]);

        let only = dir.join("only.pdf");
        extract_pages(&ordered, &only, &[1])?;
        assert_eq!(words(&only)?, vec!["Page one".to_string()]);

        let split_a = dir.join("a.pdf");
        let split_b = dir.join("b.pdf");
        split_pdf(&ordered, &split_a, &split_b, 1)?;
        assert_eq!(words(&split_a)?, vec!["Page two".to_string()]);
        assert_eq!(words(&split_b)?, vec!["Page one".to_string()]);
        Ok(())
    }

    /// The words of a page, with the line each sits on and its box.
    fn page_words_of(path: &Path, page: usize) -> Result<Vec<(String, usize, BBox)>, Box<dyn Error>> {
        let doc = EngineDocument::open(path)?;
        let text = extract_page_text(doc.pdfium_document(), page)?;
        Ok(text
            .words
            .iter()
            .map(|word| (word.text.clone(), word.line_index, word.bbox))
            .collect())
    }

    #[test]
    fn notes_follow_their_word_through_a_rotation_and_a_deletion() -> TestResult {
        use crate::model::{Anchor, NoteKind};

        bind_pdfium();
        let dir = TempDir::new("notes")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let hash = file_hash(&input)?;
        let words = page_words_of(&input, 0)?;
        let (word_text, line_index, bbox) = words[1].clone();

        let note = Note {
            id: 0,
            kind: NoteKind::Note,
            tag: None,
            body: "remember this word".to_string(),
            anchor: Anchor {
                file_hash: hash.clone(),
                page_index: 0,
                word_index: 1,
                line_index,
                bbox,
                word_text: word_text.clone(),
                context_before: String::new(),
                context_after: String::new(),
            },
            created_at: 1,
            updated_at: 1,
        };
        {
            let (mut store, _) = Store::open_for_pdf(&input, &hash)?;
            store.insert(&note)?;
        }

        let rotated = dir.join("rotated.pdf");
        let report = rotate_pages(&input, &rotated, &[0], 90)?;
        let carried = carry_notes(&input, &rotated, &report)?;
        assert_eq!(carried.carried, 1, "the note follows its page: {carried:?}");
        assert_eq!(carried.dropped, 0);

        let new_hash = file_hash(&rotated)?;
        let (store, _) = Store::open_for_pdf(&rotated, &new_hash)?;
        let notes = store.all_notes(&new_hash)?;
        assert_eq!(notes.len(), 1);
        let moved = &notes[0];
        assert_eq!(moved.anchor.page_index, 0);
        assert_eq!(moved.anchor.file_hash, new_hash);
        let now = page_words_of(&rotated, 0)?;
        let pointed = &now[moved.anchor.word_index];
        assert_eq!(
            pointed.0, word_text,
            "the note still points at the word it was written on"
        );
        assert!(
            (pointed.2.x0 - moved.anchor.bbox.x0).abs() < 0.5
                && (pointed.2.y0 - moved.anchor.bbox.y0).abs() < 0.5,
            "and its box is that word's box: {:?} vs {:?}",
            moved.anchor.bbox,
            pointed.2
        );

        let deleted = dir.join("deleted.pdf");
        let report = delete_pages(&input, &deleted, &[0])?;
        let carried = carry_notes(&input, &deleted, &report)?;
        assert_eq!(carried.carried, 0);
        assert_eq!(carried.dropped, 1, "the note's page is gone: {carried:?}");
        assert!(!carried.warnings.is_empty());
        Ok(())
    }

    /// One of each mark kind, all on page 0, written to the input's sidecar.
    fn seed_every_mark_kind(input: &Path, hash: &crate::model::FileHash) -> Result<(), Box<dyn Error>> {
        use crate::marks::{ImageMark, InkStroke, RectMark, TextBox};
        use crate::model::PdfPoint;

        let (mut store, _) = Store::open_for_pdf(input, hash)?;
        store.insert_stroke(
            hash,
            &InkStroke {
                id: 0,
                page_index: 0,
                points: vec![PdfPoint { x: 60.0, y: 700.0 }, PdfPoint { x: 140.0, y: 730.0 }],
                color: [0x10, 0x20, 0x30],
                width: 2.0,
                kind: Default::default(),
                alpha: 1.0,
                created_at: 1,
                updated_at: 1,
            },
        )?;
        store.insert_box(
            hash,
            &TextBox {
                id: 0,
                page_index: 0,
                bbox: BBox { x0: 200.0, y0: 700.0, x1: 320.0, y1: 760.0 },
                text: "a note of my own".to_string(),
                color: [0, 0, 0],
                font_size: 11.0,
                created_at: 1,
                updated_at: 1,
            },
        )?;
        store.insert_rect(
            hash,
            &RectMark {
                id: 0,
                page_index: 0,
                bbox: BBox { x0: 50.0, y0: 700.0, x1: 150.0, y1: 750.0 },
                color: [255, 255, 255],
                created_at: 1,
                updated_at: 1,
            },
        )?;
        store.insert_image(
            hash,
            &ImageMark {
                id: 0,
                page_index: 0,
                bbox: BBox { x0: 300.0, y0: 400.0, x1: 400.0, y1: 500.0 },
                data: tiny_png(),
                created_at: 1,
                updated_at: 1,
            },
        )?;
        Ok(())
    }

    /// A 2x2 PNG, the smallest thing the marks module accepts.
    fn tiny_png() -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png header");
            writer
                .write_image_data(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0])
                .expect("png data");
        }
        bytes
    }

    #[test]
    fn every_mark_kind_follows_its_page_through_a_rotation() -> TestResult {
        use crate::model::{Anchor, NoteKind};

        bind_pdfium();
        let dir = TempDir::new("marks-rotate")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let hash = file_hash(&input)?;
        let words = page_words_of(&input, 0)?;
        let (word_text, line_index, bbox) = words[0].clone();

        let note = Note {
            id: 0,
            kind: NoteKind::Note,
            tag: None,
            body: "and a note".to_string(),
            anchor: Anchor {
                file_hash: hash.clone(),
                page_index: 0,
                word_index: 0,
                line_index,
                bbox,
                word_text,
                context_before: String::new(),
                context_after: String::new(),
            },
            created_at: 1,
            updated_at: 1,
        };
        {
            let (mut store, _) = Store::open_for_pdf(&input, &hash)?;
            store.insert(&note)?;
        }
        seed_every_mark_kind(&input, &hash)?;

        let rotated = dir.join("rotated.pdf");
        let report = rotate_pages(&input, &rotated, &[0], 90)?;

        let notes = carry_notes(&input, &rotated, &report)?;
        assert_eq!(notes.carried, 1, "the note follows its page: {notes:?}");

        let marks = carry_marks(&input, &rotated, &report)?;
        assert_eq!(marks.strokes, 1, "{marks:?}");
        assert_eq!(marks.boxes, 1, "{marks:?}");
        assert_eq!(marks.rects, 1, "{marks:?}");
        assert_eq!(marks.images, 1, "{marks:?}");
        assert_eq!(marks.carried(), 4);
        assert_eq!(marks.dropped, 0);
        assert_eq!(marks.rotated, 4, "every mark was turned with its page");
        assert!(marks.warnings.is_empty());

        // All five are in the new file's sidecar, on the page they were on.
        let new_hash = file_hash(&rotated)?;
        let (store, _) = Store::open_for_pdf(&rotated, &new_hash)?;
        assert_eq!(store.all_notes(&new_hash)?.len(), 1);
        let strokes = store.strokes_for_page(&new_hash, 0)?;
        assert_eq!(strokes.len(), 1);
        let boxes = store.boxes_for_page(&new_hash, 0)?;
        assert_eq!(boxes.len(), 1);
        let rects = store.rects_for_page(&new_hash, 0)?;
        assert_eq!(rects.len(), 1);
        let images = store.images_for_page(&new_hash, 0)?;
        assert_eq!(images.len(), 1);

        // The cover sat at x 50..150, y 700..750. A quarter turn takes a point
        // (x, y) to (y, width - x) in the turned frame, so the cover ends up on
        // the right-hand edge, 50..150 from the top.
        let (page_width, _) = EngineDocument::open(&input)?.page_size(0)?;
        let cover = rects[0].bbox;
        assert!((cover.x0 - 700.0).abs() < 0.5, "{cover:?}");
        assert!((cover.x1 - 750.0).abs() < 0.5, "{cover:?}");
        assert!((cover.y0 - (page_width - 150.0)).abs() < 0.5, "{cover:?} vs {page_width}");
        assert!((cover.y1 - (page_width - 50.0)).abs() < 0.5, "{cover:?} vs {page_width}");

        // The stroke's points went the same way, so the ink still sits on the
        // words it was drawn over.
        let stroke = &strokes[0];
        let first = stroke.points[0];
        assert!((first.x - 700.0).abs() < 0.5, "{first:?}");
        assert!((first.y - (page_width - 60.0)).abs() < 0.5, "{first:?}");

        // The picture kept its size and moved with the page, not with the box.
        let picture = images[0].bbox;
        assert!((picture.x1 - picture.x0 - 100.0).abs() < 0.5, "{picture:?}");
        assert!((picture.y1 - picture.y0 - 100.0).abs() < 0.5, "{picture:?}");
        Ok(())
    }

    #[test]
    fn a_mark_on_a_removed_page_is_dropped_and_counted() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("marks-delete")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let hash = file_hash(&input)?;
        seed_every_mark_kind(&input, &hash)?;

        let deleted = dir.join("deleted.pdf");
        let report = delete_pages(&input, &deleted, &[0])?;
        let marks = carry_marks(&input, &deleted, &report)?;

        assert_eq!(marks.carried(), 0, "{marks:?}");
        assert_eq!(marks.dropped, 4, "one of each kind, all on the removed page");
        assert_eq!(marks.rotated, 0);
        assert!(!marks.warnings.is_empty());

        let new_hash = file_hash(&deleted)?;
        let (store, _) = Store::open_for_pdf(&deleted, &new_hash)?;
        assert!(store.all_notes(&new_hash)?.is_empty());
        assert!(store.rects_for_page(&new_hash, 0)?.is_empty());
        Ok(())
    }

    #[test]
    fn a_split_sends_each_mark_to_the_file_that_took_its_page() -> TestResult {
        use crate::marks::InkStroke;
        use crate::model::PdfPoint;

        bind_pdfium();
        let dir = TempDir::new("split-marks")?;
        let input = write_fixture(&dir, "in.pdf")?;
        let hash = file_hash(&input)?;

        // The fixture has three pages; a stroke on the first and one on the last
        // stand in for the page 1 and page 4 of the case that was asked for.
        let stroke = |page: usize, y: f32| InkStroke {
            id: 0,
            page_index: page,
            points: vec![PdfPoint { x: 60.0, y }, PdfPoint { x: 140.0, y: y + 20.0 }],
            color: [0x10, 0x20, 0x30],
            width: 2.0,
            kind: Default::default(),
            alpha: 1.0,
            created_at: 1,
            updated_at: 1,
        };
        {
            let (mut store, _) = Store::open_for_pdf(&input, &hash)?;
            store.insert_stroke(&hash, &stroke(0, 700.0))?;
            store.insert_stroke(&hash, &stroke(2, 400.0))?;
        }

        let first = dir.join("first.pdf");
        let second = dir.join("second.pdf");
        let report = split_pdf(&input, &first, &second, 2)?;
        let carried = carry_split(&input, &first, &second, &report)?;

        assert_eq!(carried.first.marks.strokes, 1, "{carried:?}");
        assert_eq!(carried.second.marks.strokes, 1, "{carried:?}");
        assert_eq!(carried.carried(), 2, "each stroke went to exactly one file");
        assert_eq!(carried.dropped(), 0, "nothing was on a page neither file took");

        // The first file has the stroke from its own page, and only that one.
        let first_hash = file_hash(&first)?;
        let (first_store, _) = Store::open_for_pdf(&first, &first_hash)?;
        let first_strokes = first_store.strokes_for_page(&first_hash, 0)?;
        assert_eq!(first_strokes.len(), 1);
        assert!((first_strokes[0].points[0].y - 700.0).abs() < 0.5);
        assert!(first_store.strokes_for_page(&first_hash, 1)?.is_empty());

        // The second file has the other stroke, on the page it landed on: the
        // third page of the input is the first page of the second file.
        let second_hash = file_hash(&second)?;
        let (second_store, _) = Store::open_for_pdf(&second, &second_hash)?;
        let second_strokes = second_store.strokes_for_page(&second_hash, 0)?;
        assert_eq!(second_strokes.len(), 1);
        assert!(
            (second_strokes[0].points[0].y - 400.0).abs() < 0.5,
            "the stroke that was on page three: {:?}",
            second_strokes[0].points
        );

        // Neither stroke is in both files.
        assert!(
            !first_strokes
                .iter()
                .any(|s| (s.points[0].y - 400.0).abs() < 0.5),
            "the second file's stroke leaked into the first"
        );
        assert!(
            !second_strokes
                .iter()
                .any(|s| (s.points[0].y - 700.0).abs() < 0.5),
            "the first file's stroke leaked into the second"
        );
        Ok(())
    }

    /// Builds a four-page PDF whose bookmarks point at named destinations.
    fn build_named_fixture() -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        });
        let mut kids = Vec::new();
        for text in ["one", "two", "three", "four"] {
            let body = format!("BT /F1 12 Tf 72 700 Td ({text}) Tj ET").into_bytes();
            let mut stream = Stream::new(Dictionary::new(), body);
            let length = stream.content.len() as i64;
            stream.dict.set("Length", Object::Integer(length));
            let content = doc.add_object(Object::Stream(stream));
            let page = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => Object::Reference(pages_id),
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
                "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
                "Contents" => content,
            });
            kids.push(Object::Reference(page));
        }
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => Object::Array(kids.clone()),
            "Count" => 4,
        }));
        let dest = |page: &Object| Object::Array(vec![page.clone(), Object::Name(b"Fit".to_vec())]);
        let entries = vec![
            Object::string_literal("named-one"),
            dest(&kids[0]),
            Object::string_literal("named-two"),
            dest(&kids[1]),
            Object::string_literal("named-three"),
            dest(&kids[2]),
        ];
        let dests = doc.add_object(dictionary! { "Names" => Object::Array(entries) });
        let names = doc.add_object(dictionary! { "Dests" => dests });
        let outlines = doc.new_object_id();
        let second_id = doc.new_object_id();
        let first = doc.add_object(dictionary! {
            "Title" => Object::string_literal("Bookmark two"),
            "Parent" => Object::Reference(outlines),
            "Dest" => Object::string_literal("named-two"),
            "Next" => Object::Reference(second_id),
        });
        doc.objects.insert(second_id, Object::Dictionary(dictionary! {
            "Title" => Object::string_literal("Bookmark three"),
            "Parent" => Object::Reference(outlines),
            "Dest" => Object::string_literal("named-three"),
            "Prev" => Object::Reference(first),
        }));
        let second = second_id;
        doc.objects.insert(outlines, Object::Dictionary(dictionary! {
            "Type" => "Outlines",
            "First" => Object::Reference(first),
            "Last" => Object::Reference(second),
            "Count" => 2,
        }));
        let catalog = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
            "Names" => Object::Reference(names),
            "Outlines" => Object::Reference(outlines),
        });
        doc.trailer.set("Root", Object::Reference(catalog));
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("fixture saves");
        bytes
    }

    /// Every named destination and bookmark survives a reorder.
    #[test]
    fn reorder_keeps_every_named_destination_and_bookmark() -> TestResult {
        bind_pdfium();
        let dir = TempDir::new("named")?;
        let input = dir.join("in.pdf");
        fs::write(&input, build_named_fixture())?;
        let output = dir.join("out.pdf");

        let before = Document::load(&input)?;
        assert_eq!(named_entry_count(&before), 3, "three destinations to start");
        assert_eq!(outline_item_count(&before), 2, "two bookmarks to start");

        let report = reorder_pages(&input, &output, &[3, 2, 1, 0])?;
        let after = Document::load(&output)?;
        assert_eq!(
            named_entry_count(&after),
            3,
            "all three named destinations survive: {:?}",
            report.warnings
        );
        assert_eq!(outline_item_count(&after), 2, "both bookmarks survive");
        Ok(())
    }

    /// A real handout, when the test run points at one through the environment.
    ///
    /// The paths are set by the run that measures this module against the files
    /// in `/downloads`; a run without them skips these tests rather than failing.
    fn real_pdf(name: &str) -> Option<PathBuf> {
        let path = PathBuf::from(env::var_os(name)?);
        path.exists().then_some(path)
    }

    #[test]
    fn real_handouts_take_every_operation() -> TestResult {
        bind_pdfium();
        let mut measured = 0;
        for (label, variable) in [
            ("appendicitis", "RN_REAL_PDF_SMALL"),
            ("diverticular", "RN_REAL_PDF_DIVERTICULAR"),
            ("limb", "RN_REAL_PDF_LIMB"),
        ] {
            let Some(input) = real_pdf(variable) else {
                continue;
            };
            measured += 1;
            let dir = TempDir::new(&format!("real_{label}"))?;
            let before = facts(&input)?;
            let pages = before.len();
            let annots: usize = before.iter().map(|page| page.annots).sum();
            eprintln!(
                "[{label}] {pages} page(s), {annots} annotation(s), {} bytes",
                fs::metadata(&input)?.len()
            );

            // Rotate the first page a quarter turn.
            let rotated = dir.join("rotated.pdf");
            let report = rotate_pages(&input, &rotated, &[0], 90)?;
            let after = facts(&rotated)?;
            assert_eq!(after.len(), pages);
            assert_eq!(after[0].rotation, (before[0].rotation + 90) % 360);
            assert!(
                same_characters(&after[0].chars, &before[0].chars),
                "a turn must not add or lose a character"
            );
            eprintln!(
                "[{label}] rotate page 0: {}x{} -> {}x{}, {} words -> {} words, {} checks, {} bytes{}",
                before[0].width,
                before[0].height,
                after[0].width,
                after[0].height,
                before[0].words.len(),
                after[0].words.len(),
                report.checks.len(),
                report.output_bytes,
                if report.warnings.is_empty() { "" } else { " (with warnings)" }
            );

            // Delete the last page.
            let deleted = dir.join("deleted.pdf");
            let report = delete_pages(&input, &deleted, &[pages - 1])?;
            assert_eq!(facts(&deleted)?.len(), pages - 1);
            eprintln!(
                "[{label}] delete page {}: {} -> {} pages, {} bookmark(s) removed, {} bytes",
                pages - 1,
                report.pages_before,
                report.pages_after,
                report.bookmarks_removed,
                report.output_bytes
            );

            // Extract the first two pages, in reverse.
            let extracted = dir.join("extracted.pdf");
            let report = extract_pages(&input, &extracted, &[1.min(pages - 1), 0])?;
            let extracted_pages = words(&extracted)?;
            assert_eq!(extracted_pages.len(), 2);
            assert_eq!(extracted_pages[1], before[0].words.join(" "));
            eprintln!(
                "[{label}] extract pages [1, 0]: {} pages, {} bytes",
                report.pages_after, report.output_bytes
            );

            // Put the pages in reverse order.
            let reversed_order: Vec<usize> = (0..pages).rev().collect();
            let reversed = dir.join("reversed.pdf");
            let report = reorder_pages(&input, &reversed, &reversed_order)?;
            assert_eq!(facts(&reversed)?.len(), pages);
            eprintln!(
                "[{label}] reorder reversed: {} pages, {} bytes",
                report.pages_after, report.output_bytes
            );

            // Split in half.
            let at = pages / 2;
            let first = dir.join("split_first.pdf");
            let second = dir.join("split_second.pdf");
            let report = split_pdf(&input, &first, &second, at)?;
            assert_eq!(report.first.pages_after, at);
            assert_eq!(report.second.pages_after, pages - at);
            eprintln!(
                "[{label}] split at {at}: {} + {} pages, {} + {} bytes",
                report.first.pages_after,
                report.second.pages_after,
                report.first.output_bytes,
                report.second.output_bytes
            );

            // Insert its own first page at the front.
            let inserted = dir.join("inserted.pdf");
            let report = insert_pages(&input, &input, &[0], 0, &inserted)?;
            assert_eq!(report.pages_after, pages + 1);
            eprintln!(
                "[{label}] insert page 0 at 0: {} pages, {} bytes",
                report.pages_after, report.output_bytes
            );
        }
        if measured == 0 {
            eprintln!("skipping real_handouts_take_every_operation: no handout paths were set");
        }
        Ok(())
    }
}
