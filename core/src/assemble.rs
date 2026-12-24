//! Page assembly at export: reorder, rotate, drop, insert blanks and merge documents.
//!
//! Notes are anchored to words by page index in the *open* document, so the document the
//! user works in never has its pages moved underneath them. Page operations are a plan
//! applied here instead: [`assemble_pdf`] writes a new PDF whose pages come from the open
//! document and any merged files, in the planned order and rotation, and then bakes every
//! note, ink stroke, text box, cover rectangle and placed image onto the output page that
//! carries its source page.
//!
//! - A plan entry with `page_index == BLANK_PAGE` inserts a blank page.
//! - A mark whose page the plan dropped is skipped and counted, never an error.
//! - Input files are read only, and the output path may not be one of them.
//!
//! Annotations are written by [`crate::export::export_annotated_pdf_with_all_marks`], so
//! mark geometry, appearance streams and existing-annotation handling stay in one place:
//! the assembled document is saved to a temporary file, annotated into `output`, and the
//! temporary file is removed on every path out of this module.
//!
//! Mark coordinates are in the *displayed* space of the page in the open document. A plan
//! rotation changes that space, so a mark on a rotated page is mapped through unrotated
//! page space onto the new displayed space; it lands on the same spot on the page and is
//! drawn upright there, exactly as it was on the page the user annotated.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::export::{
    export_annotated_pdf_with_all_marks, paths_refer_to_same_file, ExportError, FullExportReport,
    PageMarkSet,
};
use crate::marks::{ImageMark, InkStroke, RectMark, TextBox};
use crate::model::{BBox, Note, PdfPoint};

/// `page_index` of a plan entry that inserts a blank page.
pub const BLANK_PAGE: usize = usize::MAX;

/// Guard against cycles in malformed `/Pages` parent trees.
const MAX_PARENT_DEPTH: usize = 64;

/// Guard against cycles in malformed indirect object reference chains.
const MAX_REF_DEPTH: usize = 64;

/// One output page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PagePlan {
    /// Which input document: 0 is the open document, 1.. are the merged files.
    pub source: usize,
    /// Page in that source, or [`BLANK_PAGE`] for an inserted blank page.
    pub page_index: usize,
    /// Degrees to add to the page's own rotation: 0, 90, 180 or 270.
    pub rotation: i32,
}

impl PagePlan {
    /// Whether this entry inserts a blank page.
    #[must_use]
    pub fn is_blank(&self) -> bool {
        self.page_index == BLANK_PAGE
    }
}

/// The final page order and the size used for inserted blank pages.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Assembly {
    /// Final order.
    pub pages: Vec<PagePlan>,
    /// Unrotated size for inserted blank pages, in PDF points.
    pub blank_size: Option<(f32, f32)>,
}

/// Assemble the planned pages from `main` and `merged`, then export the marks onto them.
///
/// Notes, strokes, boxes, covers and images keep their page index in the open document.
/// Each one lands on every output page that carries its source page, so a page the plan
/// repeats carries its marks more than once; one whose page the plan dropped is skipped
/// and counted in the report.
///
/// Returns the exporter's [`FullExportReport`] with the skipped counts filled in: covers
/// and images that never reached a page are counted there, and an image whose bytes could
/// not be used comes back in `image_failures` rather than failing the export.
///
/// # Errors
///
/// Returns [`ExportError::SamePath`] if `output` is one of the inputs,
/// [`ExportError::InvalidPlan`] for a plan that names a document the export does not have,
/// a page past the end of its document, a rotation that is not a multiple of 90, or a
/// blank page whose size cannot be determined, [`ExportError::PageOutOfRange`] for a note
/// or mark on a page the open document does not have, and the [`crate::export`] errors for
/// a PDF this module cannot read or write. Nothing is written to `output` when a plan is
/// rejected.
#[expect(
    clippy::too_many_arguments,
    reason = "the mark kinds are separate store tables; a caller passes the five slices it \
              already holds"
)]
pub fn assemble_pdf(
    main: &Path,
    merged: &[PathBuf],
    assembly: &Assembly,
    notes: &[Note],
    strokes: &[InkStroke],
    boxes: &[TextBox],
    rects: &[RectMark],
    images: &[ImageMark],
    output: &Path,
) -> Result<FullExportReport, ExportError> {
    if paths_refer_to_same_file(main, output)
        || merged
            .iter()
            .any(|path| paths_refer_to_same_file(path, output))
    {
        return Err(ExportError::SamePath);
    }

    let mut sources = Vec::with_capacity(merged.len() + 1);
    sources.push(SourceDoc::load(main)?);
    for path in merged {
        sources.push(SourceDoc::load(path)?);
    }

    validate_plan(assembly, &sources)?;

    let main_source = sources
        .first()
        .ok_or_else(|| ExportError::InvalidPlan("no input document".to_owned()))?;
    let mut out = Document::new();
    // The assembled document is written with a cross-reference stream, which needs PDF 1.5
    // and a `/Type /XRef` in its trailer. lopdf reuses the trailer as the stream dictionary
    // and `Document::new` starts at 1.4 with an empty one, so both are set here: without
    // the type the file has no readable cross-reference and strict readers reject it.
    out.version = declared_version(&main_source.doc.version);
    out.trailer.set("Type", Object::Name(b"XRef".to_vec()));

    let mut imports = Vec::with_capacity(sources.len());
    for source in &sources {
        imports.push(import_document(&source.doc, &mut out));
    }

    let pages_id = out.new_object_id();
    let kids = write_pages(&mut out, pages_id, assembly, &sources, &imports)?;

    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(kids));
    pages.set("Count", Object::Integer(assembly.pages.len() as i64));
    out.objects.insert(pages_id, Object::Dictionary(pages));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = out.add_object(catalog);
    out.trailer.set("Root", Object::Reference(catalog_id));

    if let Ok(info) = main_source.doc.trailer.get(b"Info") {
        let copied = match imports.first() {
            Some(map) => renumber_object(info, map),
            None => Object::Null,
        };
        if !copied.is_null() {
            out.trailer.set("Info", copied);
        }
    }

    // Every mark is mapped before the first byte is written, so a note on a page the open
    // document does not have fails the export without leaving a file behind.
    let (mapped_notes, skipped_notes) = map_marks(notes, assembly, &sources)?;
    let (mapped_strokes, skipped_strokes) = map_marks(strokes, assembly, &sources)?;
    let (mapped_boxes, skipped_boxes) = map_marks(boxes, assembly, &sources)?;
    let (mapped_rects, skipped_rects) = map_marks(rects, assembly, &sources)?;
    let (mapped_images, skipped_images) = map_marks(images, assembly, &sources)?;

    out.prune_objects();

    let temp = TempPdf::new();
    out.save(temp.path())
        .map_err(|e| ExportError::Write(e.to_string()))?;

    let inner = export_annotated_pdf_with_all_marks(
        temp.path(),
        output,
        &mapped_notes,
        PageMarkSet {
            strokes: &mapped_strokes,
            boxes: &mapped_boxes,
            rects: &mapped_rects,
            images: &mapped_images,
        },
    )?;

    let mut annotations = inner.annotations;
    annotations.skipped_notes = skipped_notes;
    annotations.skipped_strokes = skipped_strokes;
    annotations.skipped_boxes = skipped_boxes;
    annotations.skipped_rects = skipped_rects;
    annotations.skipped_images = skipped_images;

    Ok(FullExportReport {
        annotations,
        rects_written: inner.rects_written,
        images_written: inner.images_written,
        image_failures: inner.image_failures,
    })
}

/// One input document with its page ids and the geometry of each page.
struct SourceDoc {
    doc: Document,
    pages: Vec<ObjectId>,
    frames: Vec<PageFrame>,
}

impl SourceDoc {
    fn load(path: &Path) -> Result<Self, ExportError> {
        let bytes = std::fs::read(path)?;
        let doc = Document::load_mem(&bytes).map_err(|e| ExportError::Parse(e.to_string()))?;
        let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let mut frames = Vec::with_capacity(pages.len());
        for (index, page_id) in pages.iter().enumerate() {
            frames.push(page_frame(&doc, *page_id, index)?);
        }
        Ok(Self { doc, pages, frames })
    }
}

/// A page box and its own rotation, in unrotated PDF space.
#[derive(Debug, Clone, Copy)]
struct PageFrame {
    box_x0: f64,
    box_y0: f64,
    w_u: f64,
    h_u: f64,
    rotation: i32,
}

impl PageFrame {
    /// Width and height of the page as displayed, after its rotation.
    fn displayed_size(&self) -> (f64, f64) {
        match self.rotation {
            90 | 270 => (self.h_u, self.w_u),
            _ => (self.w_u, self.h_u),
        }
    }

    /// The same page with `delta` more degrees of rotation.
    fn rotated(&self, delta: i32) -> Self {
        Self {
            rotation: normalize_degrees(self.rotation + delta),
            ..*self
        }
    }

    /// A point in displayed space to a point in unrotated page space.
    fn unrotated_point(&self, x_d: f64, y_d: f64) -> (f64, f64) {
        let h_d = match self.rotation {
            90 | 270 => self.w_u,
            _ => self.h_u,
        };
        let (rx, ry) = match self.rotation {
            90 => (h_d - y_d, x_d),
            180 => (self.w_u - x_d, self.h_u - y_d),
            270 => (y_d, self.h_u - x_d),
            _ => (x_d, y_d),
        };
        (self.box_x0 + rx, self.box_y0 + ry)
    }

    /// A point in unrotated page space to a point in displayed space.
    fn displayed_point(&self, x_u: f64, y_u: f64) -> (f64, f64) {
        let rx = x_u - self.box_x0;
        let ry = y_u - self.box_y0;
        match self.rotation {
            90 => (ry, self.w_u - rx),
            180 => (self.w_u - rx, self.h_u - ry),
            270 => (self.h_u - ry, rx),
            _ => (rx, ry),
        }
    }
}

/// Normalises any degree value into `0..360` in steps of 90.
fn normalize_degrees(degrees: i32) -> i32 {
    degrees.rem_euclid(360)
}

/// Where one planned page ended up in the output document.
#[derive(Debug, Clone, Copy)]
struct PlacedPage {
    output_index: usize,
    delta: i32,
}

/// Rejects a plan that cannot be built, before anything is written.
fn validate_plan(assembly: &Assembly, sources: &[SourceDoc]) -> Result<(), ExportError> {
    if assembly.pages.is_empty() {
        return Err(ExportError::InvalidPlan(
            "the page plan has no pages".to_owned(),
        ));
    }
    if let Some((width, height)) = assembly.blank_size {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err(ExportError::InvalidPlan(format!(
                "blank_size {width} x {height} is not a positive, finite page size"
            )));
        }
    }

    // Whether a blank page at this point has a page before it to take its size from.
    let mut have_previous = false;
    for (index, entry) in assembly.pages.iter().enumerate() {
        if entry.rotation % 90 != 0 {
            return Err(ExportError::InvalidPlan(format!(
                "page plan entry {index} has rotation {}, which is not a multiple of 90",
                entry.rotation
            )));
        }
        if entry.is_blank() {
            if assembly.blank_size.is_none() && !have_previous {
                return Err(ExportError::InvalidPlan(format!(
                    "page plan entry {index} is a blank page, and there is no blank_size and \
                     no page before it to take a size from"
                )));
            }
            have_previous = true;
            continue;
        }
        let source = sources.get(entry.source).ok_or_else(|| {
            ExportError::InvalidPlan(format!(
                "page plan entry {index} uses document {}, but the export has {} document(s)",
                entry.source,
                sources.len()
            ))
        })?;
        if entry.page_index >= source.pages.len() {
            return Err(ExportError::InvalidPlan(format!(
                "page plan entry {index} uses page {} of document {}, which has {} page(s)",
                entry.page_index,
                entry.source,
                source.pages.len()
            )));
        }
        have_previous = true;
    }

    Ok(())
}

/// Copies every object of `source` into `target`, returning the old-to-new id map.
///
/// Copying the whole object graph, not just the pages, means every reference a copied page
/// makes (contents, resources, fonts, annotations, parent trees) stays intact without this
/// module having to know which keys a page can carry. Objects the assembled document does
/// not reach are pruned before it is saved.
fn import_document(source: &Document, target: &mut Document) -> IdMap {
    let mut map = IdMap::new();
    for old_id in source.objects.keys() {
        map.insert(*old_id, target.new_object_id());
    }
    for (old_id, object) in &source.objects {
        if let Some(&new_id) = map.get(old_id) {
            target.objects.insert(new_id, renumber_object(object, &map));
        }
    }
    map
}

type IdMap = BTreeMap<ObjectId, ObjectId>;

/// The same object with every reference rewritten through `map`.
fn renumber_object(object: &Object, map: &IdMap) -> Object {
    match object {
        Object::Reference(old_id) => match map.get(old_id) {
            Some(new_id) => Object::Reference(*new_id),
            None => Object::Null,
        },
        Object::Array(items) => {
            Object::Array(items.iter().map(|item| renumber_object(item, map)).collect())
        }
        Object::Dictionary(dict) => Object::Dictionary(renumber_dictionary(dict, map)),
        Object::Stream(stream) => {
            let mut copy = Stream::new(
                renumber_dictionary(&stream.dict, map),
                stream.content.clone(),
            );
            copy.dict
                .set("Length", Object::Integer(copy.content.len() as i64));
            Object::Stream(copy)
        }
        other => other.clone(),
    }
}

/// The same dictionary with every reference rewritten through `map`.
fn renumber_dictionary(dict: &Dictionary, map: &IdMap) -> Dictionary {
    let mut out = Dictionary::new();
    for (key, value) in dict.iter() {
        out.set(key.clone(), renumber_object(value, map));
    }
    out
}

/// Writes one output page object per plan entry and returns the `/Pages` kids array.
fn write_pages(
    out: &mut Document,
    pages_id: ObjectId,
    assembly: &Assembly,
    sources: &[SourceDoc],
    imports: &[IdMap],
) -> Result<Vec<Object>, ExportError> {
    let mut kids = Vec::with_capacity(assembly.pages.len());
    // Size of the last page written, so a blank page can match the page it follows.
    let mut previous_size: Option<(f64, f64)> = None;

    for (index, entry) in assembly.pages.iter().enumerate() {
        let rotation = normalize_degrees(entry.rotation);

        if entry.is_blank() {
            let (width, height) = match (assembly.blank_size, previous_size) {
                (Some((width, height)), _) => (f64::from(width), f64::from(height)),
                (None, Some(size)) => size,
                (None, None) => {
                    return Err(ExportError::InvalidPlan(format!(
                        "page plan entry {index} is a blank page with no size to take"
                    )));
                }
            };
            let page_id = blank_page(out, pages_id, width, height, rotation);
            let frame = PageFrame {
                box_x0: 0.0,
                box_y0: 0.0,
                w_u: width,
                h_u: height,
                rotation,
            };
            previous_size = Some(frame.displayed_size());
            kids.push(Object::Reference(page_id));
            continue;
        }

        let source = sources.get(entry.source).ok_or_else(|| {
            ExportError::InvalidPlan(format!(
                "page plan entry {index} uses document {}",
                entry.source
            ))
        })?;
        let map = imports.get(entry.source).ok_or_else(|| {
            ExportError::InvalidPlan(format!(
                "page plan entry {index} uses document {}",
                entry.source
            ))
        })?;
        let source_page_id = *source.pages.get(entry.page_index).ok_or_else(|| {
            ExportError::InvalidPlan(format!(
                "page plan entry {index} uses page {} of document {}",
                entry.page_index, entry.source
            ))
        })?;
        let frame = *source.frames.get(entry.page_index).ok_or_else(|| {
            ExportError::InvalidPlan(format!(
                "page plan entry {index} uses page {} of document {}",
                entry.page_index, entry.source
            ))
        })?;

        let page_id = copy_page(
            out,
            &source.doc,
            source_page_id,
            map,
            pages_id,
            frame.rotated(rotation).rotation,
        )?;
        previous_size = Some(frame.rotated(rotation).displayed_size());
        kids.push(Object::Reference(page_id));
    }

    Ok(kids)
}

/// A fresh page object copied from `source_page_id`, reparented and re-rotated.
///
/// Every output page gets its own page dictionary, so a plan that repeats a page gives
/// each copy its own annotations and rotation.
fn copy_page(
    out: &mut Document,
    source: &Document,
    source_page_id: ObjectId,
    map: &IdMap,
    parent: ObjectId,
    rotation: i32,
) -> Result<ObjectId, ExportError> {
    let source_dict = source
        .get_dictionary(source_page_id)
        .map_err(|e| ExportError::Parse(e.to_string()))?;

    let mut page = Dictionary::new();
    for (key, value) in source_dict.iter() {
        if key.as_slice() == b"Parent" || key.as_slice() == b"Annots" {
            continue;
        }
        page.set(key.clone(), renumber_object(value, map));
    }

    // A page can inherit these from its `/Pages` ancestors; the new tree has none of them.
    for key in [b"MediaBox".as_slice(), b"CropBox", b"Resources"] {
        if !page.has(key) {
            if let Some(inherited) = inherited_value(source, source_page_id, key)? {
                page.set(key.to_vec(), renumber_object(&inherited, map));
            }
        }
    }

    // The page's own annotations are kept, as a direct array so that copies of a repeated
    // page do not share one `/Annots` object.
    if let Ok(annots) = source_dict.get(b"Annots") {
        match resolve_object(source, annots)? {
            Object::Array(items) => {
                let copied = items.iter().map(|item| renumber_object(item, map)).collect();
                page.set("Annots", Object::Array(copied));
            }
            other => {
                return Err(ExportError::Parse(format!(
                    "/Annots is not an array: {other:?}"
                )));
            }
        }
    }

    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(parent));
    page.set("Rotate", Object::Integer(i64::from(rotation)));
    Ok(out.add_object(page))
}

/// A page with no content, only a page box.
fn blank_page(out: &mut Document, parent: ObjectId, width: f64, height: f64, rotation: i32) -> ObjectId {
    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(parent));
    page.set(
        "MediaBox",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(width),
            Object::Real(height),
        ]),
    );
    page.set("Resources", Object::Dictionary(Dictionary::new()));
    if rotation != 0 {
        page.set("Rotate", Object::Integer(i64::from(rotation)));
    }
    out.add_object(page)
}

/// The value of `key` on the page, or on the nearest `/Pages` ancestor that sets it.
fn inherited_value(
    doc: &Document,
    page_id: ObjectId,
    key: &[u8],
) -> Result<Option<Object>, ExportError> {
    let mut current = Some(page_id);
    let mut visited = HashSet::new();
    for _ in 0..MAX_PARENT_DEPTH {
        let Some(id) = current else {
            return Ok(None);
        };
        if !visited.insert(id) {
            return Err(ExportError::Parse(
                "cycle in the /Pages tree".to_owned(),
            ));
        }
        let dict = doc
            .get_dictionary(id)
            .map_err(|e| ExportError::Parse(e.to_string()))?;
        if let Ok(value) = dict.get(key) {
            return Ok(Some(value.clone()));
        }
        current = match dict.get(b"Parent") {
            Ok(Object::Reference(parent_id)) => Some(*parent_id),
            _ => None,
        };
    }
    Err(ExportError::Parse(
        "/Pages tree deeper than the supported limit".to_owned(),
    ))
}

/// The page box, origin and own rotation of one source page.
fn page_frame(
    doc: &Document,
    page_id: ObjectId,
    page_index: usize,
) -> Result<PageFrame, ExportError> {
    let crop_box = inherited_value(doc, page_id, b"CropBox")?;
    let media_box = inherited_value(doc, page_id, b"MediaBox")?;
    let rotate = inherited_value(doc, page_id, b"Rotate")?;

    let box_object = crop_box.or(media_box).ok_or_else(|| {
        ExportError::Parse(format!("page {page_index} is missing /MediaBox"))
    })?;
    let [x0, y0, x1, y1] = pdf_box(doc, &box_object, "/MediaBox")?;
    let w_u = x1 - x0;
    let h_u = y1 - y0;
    if w_u <= 0.0 || h_u <= 0.0 {
        return Err(ExportError::Parse(format!(
            "page {page_index} has a degenerate page box"
        )));
    }

    let rotation = match rotate {
        Some(object) => {
            let resolved = resolve_object(doc, &object)?;
            let raw = match resolved {
                Object::Integer(value) => *value,
                Object::Real(value) => value.round() as i64,
                other => {
                    return Err(ExportError::Parse(format!(
                        "/Rotate on page {page_index} is not numeric: {other:?}"
                    )));
                }
            };
            let normalized = raw.rem_euclid(360);
            if !matches!(normalized, 0 | 90 | 180 | 270) {
                return Err(ExportError::Parse(format!(
                    "page {page_index} has unsupported /Rotate value {normalized}"
                )));
            }
            normalized as i32
        }
        None => 0,
    };

    Ok(PageFrame {
        box_x0: x0,
        box_y0: y0,
        w_u,
        h_u,
        rotation,
    })
}

/// A four-number PDF box, normalised so the first pair is the lower corner.
fn pdf_box(doc: &Document, object: &Object, label: &str) -> Result<[f64; 4], ExportError> {
    let array = match resolve_object(doc, object)? {
        Object::Array(items) => items,
        other => {
            return Err(ExportError::Parse(format!(
                "{label} is not an array: {other:?}"
            )));
        }
    };
    if array.len() != 4 {
        return Err(ExportError::Parse(format!(
            "{label} must have 4 elements, found {}",
            array.len()
        )));
    }
    let mut values = [0.0_f64; 4];
    for (slot, item) in values.iter_mut().zip(array.iter()) {
        let resolved = resolve_object(doc, item)?;
        let number = match resolved {
            Object::Integer(value) => *value as f64,
            Object::Real(value) => *value,
            other => {
                return Err(ExportError::Parse(format!(
                    "{label} element is not numeric: {other:?}"
                )));
            }
        };
        if !number.is_finite() {
            return Err(ExportError::Parse(format!(
                "{label} contains a non-finite coordinate"
            )));
        }
        *slot = number;
    }
    Ok([
        values[0].min(values[2]),
        values[1].min(values[3]),
        values[0].max(values[2]),
        values[1].max(values[3]),
    ])
}

/// Follows indirect references to the object they name.
fn resolve_object<'a>(doc: &'a Document, object: &'a Object) -> Result<&'a Object, ExportError> {
    let mut current = object;
    for _ in 0..MAX_REF_DEPTH {
        match current {
            Object::Reference(id) => {
                current = doc
                    .get_object(*id)
                    .map_err(|e| ExportError::Parse(e.to_string()))?;
            }
            other => return Ok(other),
        }
    }
    Err(ExportError::Parse(
        "indirect object reference chain exceeded the supported depth".to_owned(),
    ))
}

/// The open document, which is always the first source.
fn main_source(sources: &[SourceDoc]) -> Result<&SourceDoc, ExportError> {
    sources
        .first()
        .ok_or_else(|| ExportError::InvalidPlan("no input document".to_owned()))
}

/// The output page (or pages) that carry each page of the open document.
fn placements(assembly: &Assembly, main_pages: usize) -> BTreeMap<usize, Vec<PlacedPage>> {
    let mut out: BTreeMap<usize, Vec<PlacedPage>> = BTreeMap::new();
    for (index, entry) in assembly.pages.iter().enumerate() {
        if entry.is_blank() || entry.source != 0 || entry.page_index >= main_pages {
            continue;
        }
        out.entry(entry.page_index).or_default().push(PlacedPage {
            output_index: index,
            delta: normalize_degrees(entry.rotation),
        });
    }
    out
}

/// A mark that lives on one page of the open document and can be carried to another page.
///
/// Every mark kind is positioned in the displayed space of its page, so they all move the
/// same way: through unrotated page space into the displayed space of the output page.
/// An image is a rectangle with pixels, so it needs no special case.
trait PageMark {
    /// The page in the open document this mark is anchored to.
    fn source_page(&self) -> usize;

    /// Moves the mark to `output_index`, a page displayed `delta` degrees further round.
    fn carry_to(&mut self, output_index: usize, frame: PageFrame, delta: i32);
}

impl PageMark for Note {
    fn source_page(&self) -> usize {
        self.anchor.page_index
    }

    fn carry_to(&mut self, output_index: usize, frame: PageFrame, delta: i32) {
        self.anchor.page_index = output_index;
        self.anchor.bbox = rotate_bbox(&self.anchor.bbox, frame, delta);
    }
}

impl PageMark for TextBox {
    fn source_page(&self) -> usize {
        self.page_index
    }

    fn carry_to(&mut self, output_index: usize, frame: PageFrame, delta: i32) {
        self.page_index = output_index;
        self.bbox = rotate_bbox(&self.bbox, frame, delta);
    }
}

impl PageMark for RectMark {
    fn source_page(&self) -> usize {
        self.page_index
    }

    fn carry_to(&mut self, output_index: usize, frame: PageFrame, delta: i32) {
        self.page_index = output_index;
        self.bbox = rotate_bbox(&self.bbox, frame, delta);
    }
}

impl PageMark for ImageMark {
    fn source_page(&self) -> usize {
        self.page_index
    }

    fn carry_to(&mut self, output_index: usize, frame: PageFrame, delta: i32) {
        self.page_index = output_index;
        self.bbox = rotate_bbox(&self.bbox, frame, delta);
    }
}

impl PageMark for InkStroke {
    fn source_page(&self) -> usize {
        self.page_index
    }

    fn carry_to(&mut self, output_index: usize, frame: PageFrame, delta: i32) {
        self.page_index = output_index;
        if delta == 0 {
            return;
        }
        let target = frame.rotated(delta);
        let (width, height) = target.displayed_size();
        self.points = self
            .points
            .iter()
            .map(|point| {
                let (x, y) = rotate_point(f64::from(point.x), f64::from(point.y), frame, target);
                PdfPoint {
                    x: clamp(x, width) as f32,
                    y: clamp(y, height) as f32,
                }
            })
            .collect();
    }
}

/// Carries every mark onto the output page (or pages) that carry its source page.
///
/// Returns the marks in output order and how many were skipped because the plan left
/// their page out. A page the plan repeats appears more than once, so its marks are
/// copied once per occurrence.
fn map_marks<M: PageMark + Clone>(
    marks: &[M],
    assembly: &Assembly,
    sources: &[SourceDoc],
) -> Result<(Vec<M>, usize), ExportError> {
    let main = main_source(sources)?;
    let main_pages = main.pages.len();
    let places = placements(assembly, main_pages);
    let mut mapped = Vec::with_capacity(marks.len());
    let mut skipped = 0_usize;

    for mark in marks {
        let page_index = mark.source_page();
        if page_index >= main_pages {
            return Err(ExportError::PageOutOfRange(page_index));
        }
        let Some(spots) = places.get(&page_index) else {
            skipped += 1;
            continue;
        };
        let frame = main
            .frames
            .get(page_index)
            .copied()
            .ok_or(ExportError::PageOutOfRange(page_index))?;
        for spot in spots {
            let mut copy = mark.clone();
            copy.carry_to(spot.output_index, frame, spot.delta);
            mapped.push(copy);
        }
    }

    Ok((mapped, skipped))
}

/// A point in the displayed space of `from` to the displayed space of `to`.
fn rotate_point(x_d: f64, y_d: f64, from: PageFrame, to: PageFrame) -> (f64, f64) {
    let (x_u, y_u) = from.unrotated_point(x_d, y_d);
    to.displayed_point(x_u, y_u)
}

/// A box in the displayed space of `frame` to the displayed space after `delta` degrees.
///
/// Rotations are multiples of 90, so the four corners map to the four corners of an
/// axis-aligned box: the result is exact, not an approximation.
fn rotate_bbox(bbox: &BBox, frame: PageFrame, delta: i32) -> BBox {
    if delta == 0 {
        return *bbox;
    }
    let target = frame.rotated(delta);
    let (width, height) = target.displayed_size();
    let corners = [
        (f64::from(bbox.x0), f64::from(bbox.y0)),
        (f64::from(bbox.x1), f64::from(bbox.y0)),
        (f64::from(bbox.x0), f64::from(bbox.y1)),
        (f64::from(bbox.x1), f64::from(bbox.y1)),
    ];

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (x, y) in corners {
        let (x_d, y_d) = rotate_point(x, y, frame, target);
        let x_d = clamp(x_d, width);
        let y_d = clamp(y_d, height);
        min_x = min_x.min(x_d);
        min_y = min_y.min(y_d);
        max_x = max_x.max(x_d);
        max_y = max_y.max(y_d);
    }

    BBox {
        x0: min_x as f32,
        y0: min_y as f32,
        x1: max_x as f32,
        y1: max_y as f32,
    }
}

/// Clamps a coordinate into `0..=max`, so rounding cannot push a mark off the page.
fn clamp(value: f64, max: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    value.max(0.0).min(max.max(0.0))
}

/// The version to declare: the source's own, but never below the 1.5 a cross-reference
/// stream needs.
fn declared_version(version: &str) -> String {
    let mut parts = version.split('.');
    let major = parts.next().and_then(|part| part.trim().parse::<u32>().ok());
    let minor = parts.next().and_then(|part| part.trim().parse::<u32>().ok());
    match (major, minor) {
        (Some(major), Some(minor)) if (major, minor) >= (1, 5) => version.to_owned(),
        _ => "1.5".to_owned(),
    }
}

/// A unique scratch file that removes itself.
struct TempPdf {
    path: PathBuf,
}

impl TempPdf {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!(
            "rustynotes-assemble-{}-{}.pdf",
            std::process::id(),
            serial
        );
        Self {
            path: std::env::temp_dir().join(name),
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempPdf {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Anchor, NoteKind};
    use lopdf::StringFormat;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Result<Self, std::io::Error> {
            let serial = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "pdf_annotator_assemble_test_{}_{}_{}",
                label,
                std::process::id(),
                serial
            ));
            std::fs::create_dir_all(&dir)?;
            Ok(Self(dir))
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct PageSpec<'a> {
        media_box: [f64; 4],
        rotate: Option<i64>,
        label: &'a str,
        annots: usize,
    }

    impl<'a> PageSpec<'a> {
        fn new(label: &'a str) -> Self {
            Self {
                media_box: [0.0, 0.0, 612.0, 792.0],
                rotate: None,
                label,
                annots: 0,
            }
        }

        fn rotated(mut self, rotate: i64) -> Self {
            self.rotate = Some(rotate);
            self
        }

        fn sized(mut self, width: f64, height: f64) -> Self {
            self.media_box = [0.0, 0.0, width, height];
            self
        }

        fn annotated(mut self, count: usize) -> Self {
            self.annots = count;
            self
        }
    }

    /// A PDF whose pages each draw their label as text, so the page's identity is readable
    /// from its content stream after assembly.
    fn build_pdf(path: &Path, specs: &[PageSpec<'_>]) -> Result<(), Box<dyn std::error::Error>> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();

        let mut font = Dictionary::new();
        font.set("Type", Object::Name(b"Font".to_vec()));
        font.set("Subtype", Object::Name(b"Type1".to_vec()));
        font.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
        let font_id = doc.add_object(font);

        let mut page_ids = Vec::with_capacity(specs.len());
        for spec in specs {
            let mut page = Dictionary::new();
            page.set("Type", Object::Name(b"Page".to_vec()));
            page.set("Parent", Object::Reference(pages_id));
            page.set(
                "MediaBox",
                Object::Array(spec.media_box.iter().copied().map(Object::Real).collect()),
            );
            if let Some(rotate) = spec.rotate {
                page.set("Rotate", Object::Integer(rotate));
            }

            let mut fonts = Dictionary::new();
            fonts.set("F1", Object::Reference(font_id));
            let mut resources = Dictionary::new();
            resources.set("Font", Object::Dictionary(fonts));
            page.set("Resources", Object::Dictionary(resources));

            let content = format!("BT\n/F1 12 Tf\n72 720 Td\n({}) Tj\nET\n", spec.label);
            let content_id = doc.add_object(Stream::new(Dictionary::new(), content.into_bytes()));
            page.set("Contents", Object::Reference(content_id));

            if spec.annots > 0 {
                let mut annots = Vec::with_capacity(spec.annots);
                for number in 0..spec.annots {
                    let mut annot = Dictionary::new();
                    annot.set("Type", Object::Name(b"Annot".to_vec()));
                    annot.set("Subtype", Object::Name(b"Text".to_vec()));
                    annot.set(
                        "Rect",
                        Object::Array(vec![
                            Object::Real(10.0),
                            Object::Real(10.0),
                            Object::Real(30.0),
                            Object::Real(30.0),
                        ]),
                    );
                    annot.set(
                        "Contents",
                        Object::String(
                            format!("source annotation {number}").into_bytes(),
                            StringFormat::Literal,
                        ),
                    );
                    annots.push(Object::Reference(doc.add_object(annot)));
                }
                page.set("Annots", Object::Array(annots));
            }

            page_ids.push(doc.add_object(page));
        }

        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set(
            "Kids",
            Object::Array(page_ids.iter().copied().map(Object::Reference).collect()),
        );
        pages.set("Count", Object::Integer(page_ids.len() as i64));
        doc.objects.insert(pages_id, Object::Dictionary(pages));

        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let catalog_id = doc.add_object(catalog);
        doc.trailer.set("Root", Object::Reference(catalog_id));
        doc.trailer.set("Type", Object::Name(b"XRef".to_vec()));

        doc.save(path)?;
        Ok(())
    }

    fn plan(source: usize, page_index: usize, rotation: i32) -> PagePlan {
        PagePlan {
            source,
            page_index,
            rotation,
        }
    }

    fn assembly(pages: Vec<PagePlan>) -> Assembly {
        Assembly {
            pages,
            blank_size: None,
        }
    }

    fn make_note(page_index: usize, body: &str) -> Note {
        Note {
            id: 1,
            kind: NoteKind::Note,
            tag: None,
            body: body.to_owned(),
            anchor: Anchor {
                file_hash: "0".repeat(64),
                page_index,
                word_index: 0,
                line_index: 0,
                bbox: BBox {
                    x0: 100.0,
                    y0: 200.0,
                    x1: 150.0,
                    y1: 220.0,
                },
                word_text: "word".to_owned(),
                context_before: String::new(),
                context_after: String::new(),
            },
            created_at: 1_700_000_000,
            updated_at: 1_700_000_000,
        }
    }

    fn make_stroke(page_index: usize, points: &[(f32, f32)]) -> InkStroke {
        InkStroke {
            id: 2,
            page_index,
            points: points
                .iter()
                .map(|&(x, y)| PdfPoint { x, y })
                .collect(),
            color: [0x10, 0x20, 0x30],
            width: 2.0,
            kind: crate::marks::StrokeKind::Pen,
            alpha: 1.0,
            created_at: 1_700_000_000,
            updated_at: 1_700_000_000,
        }
    }

    fn make_box(page_index: usize, text: &str) -> TextBox {
        TextBox {
            id: 3,
            page_index,
            bbox: BBox {
                x0: 200.0,
                y0: 300.0,
                x1: 320.0,
                y1: 360.0,
            },
            text: text.to_owned(),
            color: [0, 0, 0],
            font_size: 11.0,
            created_at: 1_700_000_000,
            updated_at: 1_700_000_000,
        }
    }

    fn make_rect(page_index: usize) -> RectMark {
        RectMark {
            id: 4,
            page_index,
            bbox: BBox {
                x0: 72.0,
                y0: 500.0,
                x1: 240.0,
                y1: 540.0,
            },
            color: [0x1f, 0x2a, 0x37],
            created_at: 1_700_000_000,
            updated_at: 1_700_000_000,
        }
    }

    /// A real 2x2 RGBA PNG, the same bytes the store's tests use.
    const PNG_RGBA_2X2_HEX: &str = "\
    89504e470d0a1a0a0000000d494844520000000200000002080600000072b60d\
    240000001749444154789c05c101010000008220a6f7dc402443550e43d30879\
    2e42a5360000000049454e44ae426082";

    fn png_bytes() -> Vec<u8> {
        (0..PNG_RGBA_2X2_HEX.len())
            .step_by(2)
            .map(|start| {
                u8::from_str_radix(&PNG_RGBA_2X2_HEX[start..start + 2], 16)
                    .expect("the test PNG is valid hex")
            })
            .collect()
    }

    fn make_image(page_index: usize) -> ImageMark {
        ImageMark {
            id: 5,
            page_index,
            bbox: BBox {
                x0: 100.0,
                y0: 200.0,
                x1: 300.0,
                y1: 400.0,
            },
            data: png_bytes(),
            created_at: 1_700_000_000,
            updated_at: 1_700_000_000,
        }
    }

    fn page_ids(doc: &Document) -> Vec<ObjectId> {
        doc.get_pages().into_values().collect()
    }

    fn page_dict(doc: &Document, index: usize) -> Result<Dictionary, Box<dyn std::error::Error>> {
        let ids = page_ids(doc);
        Ok(doc.get_dictionary(ids[index])?.clone())
    }

    fn page_content(doc: &Document, index: usize) -> String {
        let ids = page_ids(doc);
        let bytes = doc.get_page_content(ids[index]);
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn page_annots(
        doc: &Document,
        index: usize,
    ) -> Result<Vec<Dictionary>, Box<dyn std::error::Error>> {
        let dict = page_dict(doc, index)?;
        if !dict.has(b"Annots") {
            return Ok(Vec::new());
        }
        let array = match resolve_object(doc, dict.get(b"Annots")?)? {
            Object::Array(items) => items.clone(),
            other => return Err(format!("expected /Annots array, got {other:?}").into()),
        };
        let mut out = Vec::with_capacity(array.len());
        for item in &array {
            match resolve_object(doc, item)? {
                Object::Dictionary(annot) => out.push(annot.clone()),
                other => return Err(format!("expected annot dictionary, got {other:?}").into()),
            }
        }
        Ok(out)
    }

    fn decode_pdf_text(object: &Object) -> Result<String, Box<dyn std::error::Error>> {
        let bytes = match object {
            Object::String(bytes, _) => bytes,
            other => return Err(format!("expected PDF string, got {other:?}").into()),
        };
        if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
            let units: Vec<u16> = rest
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            return Ok(String::from_utf16(&units)?);
        }
        Ok(String::from_utf8(bytes.clone())?)
    }

    fn decode_f64_array(object: &Object) -> Result<Vec<f64>, Box<dyn std::error::Error>> {
        let array = match object {
            Object::Array(items) => items,
            other => return Err(format!("expected array, got {other:?}").into()),
        };
        let mut out = Vec::with_capacity(array.len());
        for item in array {
            out.push(match item {
                Object::Real(value) => *value,
                Object::Integer(value) => *value as f64,
                other => return Err(format!("expected number, got {other:?}").into()),
            });
        }
        Ok(out)
    }

    fn rotate_of(doc: &Document, index: usize) -> Result<i64, Box<dyn std::error::Error>> {
        let dict = page_dict(doc, index)?;
        match dict.get(b"Rotate") {
            Ok(Object::Integer(value)) => Ok(*value),
            Ok(other) => Err(format!("/Rotate is not an integer: {other:?}").into()),
            Err(_) => Ok(0),
        }
    }

    /// The page size as displayed: the media box, swapped for a quarter turn.
    fn displayed_size(
        doc: &Document,
        index: usize,
    ) -> Result<(f64, f64), Box<dyn std::error::Error>> {
        let dict = page_dict(doc, index)?;
        let media = decode_f64_array(dict.get(b"MediaBox")?)?;
        let width = media[2] - media[0];
        let height = media[3] - media[1];
        Ok(match rotate_of(doc, index)? {
            90 | 270 => (height, width),
            _ => (width, height),
        })
    }

    fn assert_close(actual: &[f64], expected: &[f64], tolerance: f64) {
        assert_eq!(actual.len(), expected.len(), "slice length mismatch");
        for (a, e) in actual.iter().zip(expected.iter()) {
            assert!(
                (a - e).abs() <= tolerance,
                "expected {expected:?}, got {actual:?}"
            );
        }
    }

    #[test]
    fn reorder_puts_the_second_page_first() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("reorder")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(
            &input,
            &[
                PageSpec::new("Page one"),
                PageSpec::new("Page two").sized(400.0, 500.0),
            ],
        )?;

        // A stroke and a text box on the second page must follow it to the front.
        let strokes = vec![make_stroke(1, &[(100.0, 200.0), (140.0, 240.0)])];
        let boxes = vec![make_box(1, "drawn on page two")];
        let plan = assembly(vec![plan(0, 1, 0), plan(0, 0, 0)]);

        let report = assemble_pdf(&input, &[], &plan, &[], &strokes, &boxes,
        &[],
        &[], &output)?;
        assert_eq!(report.annotations.strokes_written, 1);
        assert_eq!(report.annotations.boxes_written, 1);
        assert_eq!(report.annotations.skipped_strokes, 0);
        assert_eq!(report.annotations.skipped_boxes, 0);

        let doc = Document::load(&output)?;
        assert_eq!(page_ids(&doc).len(), 2);
        assert!(
            page_content(&doc, 0).contains("Page two"),
            "page 1 of the output must be what page 2 was: {:?}",
            page_content(&doc, 0)
        );
        assert!(page_content(&doc, 1).contains("Page one"));
        // The page's own size travels with it.
        assert_eq!(displayed_size(&doc, 0)?, (400.0, 500.0));

        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 2, "stroke and box land on the front page");
        assert_eq!(annots[0].get(b"Subtype")?, &Object::Name(b"Ink".to_vec()));
        assert_eq!(
            annots[1].get(b"Subtype")?,
            &Object::Name(b"FreeText".to_vec())
        );
        assert!(page_annots(&doc, 1)?.is_empty());
        Ok(())
    }

    #[test]
    fn rotate_adds_to_the_page_rotation_and_keeps_the_note_on_its_word()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("rotate")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(&input, &[PageSpec::new("Rotate me")])?;

        let notes = vec![make_note(0, "upright on the rotated page")];
        let plan = assembly(vec![plan(0, 0, 90)]);
        let report = assemble_pdf(&input, &[], &plan, &notes, &[], &[],
        &[],
        &[], &output)?;
        assert_eq!(report.annotations.annotations_written, 1);

        let doc = Document::load(&output)?;
        assert_eq!(rotate_of(&doc, 0)?, 90);
        assert_eq!(displayed_size(&doc, 0)?, (792.0, 612.0));

        // The note keeps the unrotated rect it had: same words, now on a quarter-turned
        // page, which is what the displayed-space mapping has to produce.
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 1);
        assert_close(
            &decode_f64_array(annots[0].get(b"Rect")?)?,
            &[100.0, 200.0, 150.0, 220.0],
            1e-3,
        );
        Ok(())
    }

    #[test]
    fn plan_rotation_adds_to_the_pages_own_rotation() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("rotate_sum")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(&input, &[PageSpec::new("Quarter turned").rotated(270)])?;

        let plan = assembly(vec![plan(0, 0, 180)]);
        assemble_pdf(&input, &[], &plan, &[], &[], &[],
        &[],
        &[], &output)?;

        let doc = Document::load(&output)?;
        assert_eq!(rotate_of(&doc, 0)?, 90, "270 + 180 normalises to 90");
        assert_eq!(displayed_size(&doc, 0)?, (792.0, 612.0));
        Ok(())
    }

    #[test]
    fn dropped_page_skips_its_note_and_keeps_the_rest() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("drop")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(
            &input,
            &[
                PageSpec::new("First"),
                PageSpec::new("Second"),
                PageSpec::new("Third"),
            ],
        )?;

        let notes = vec![
            make_note(0, "note on first"),
            make_note(1, "note on dropped page"),
            make_note(2, "note on third"),
        ];
        let plan = assembly(vec![plan(0, 0, 0), plan(0, 2, 0)]);

        let report = assemble_pdf(&input, &[], &plan, &notes, &[], &[],
        &[],
        &[], &output)?;
        assert_eq!(report.annotations.skipped_notes, 1, "the dropped page's note is counted");
        assert_eq!(report.annotations.annotations_written, 2);

        let doc = Document::load(&output)?;
        assert_eq!(page_ids(&doc).len(), 2);
        assert!(page_content(&doc, 0).contains("First"));
        assert!(page_content(&doc, 1).contains("Third"));

        let first = page_annots(&doc, 0)?;
        assert_eq!(first.len(), 1);
        assert_eq!(
            decode_pdf_text(first[0].get(b"Contents")?)?,
            "note on first"
        );
        let second = page_annots(&doc, 1)?;
        assert_eq!(second.len(), 1);
        assert_eq!(
            decode_pdf_text(second[0].get(b"Contents")?)?,
            "note on third"
        );
        Ok(())
    }

    #[test]
    fn blank_page_takes_blank_size_or_the_size_of_the_page_before_it()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("blank")?;
        let input = tmp.path("in.pdf");
        build_pdf(&input, &[PageSpec::new("Only page")])?;

        let sized_output = tmp.path("sized.pdf");
        let sized = Assembly {
            pages: vec![plan(0, 0, 0), plan(0, BLANK_PAGE, 0)],
            blank_size: Some((400.0, 300.0)),
        };
        let notes = vec![make_note(0, "stays on page one")];
        let report = assemble_pdf(&input, &[], &sized, &notes, &[], &[],
        &[],
        &[], &sized_output)?;
        assert_eq!(report.annotations.annotations_written, 1);

        let doc = Document::load(&sized_output)?;
        assert_eq!(page_ids(&doc).len(), 2);
        let blank = page_dict(&doc, 1)?;
        assert_close(&decode_f64_array(blank.get(b"MediaBox")?)?, &[0.0, 0.0, 400.0, 300.0], 1e-6);
        assert_eq!(displayed_size(&doc, 1)?, (400.0, 300.0));
        assert!(!blank.has(b"Annots"), "a blank page carries no annotations");
        assert!(!blank.has(b"Contents"), "a blank page has no content");
        assert!(page_annots(&doc, 1)?.is_empty());
        assert_eq!(page_annots(&doc, 0)?.len(), 1, "the note stays on page one");

        // Without a blank_size the blank matches the page it follows.
        let followed_output = tmp.path("followed.pdf");
        let followed = assembly(vec![plan(0, 0, 0), plan(0, BLANK_PAGE, 0)]);
        assemble_pdf(&input, &[], &followed, &[], &[], &[],
        &[],
        &[], &followed_output)?;
        let doc = Document::load(&followed_output)?;
        assert_eq!(displayed_size(&doc, 1)?, displayed_size(&doc, 0)?);
        Ok(())
    }

    #[test]
    fn merged_documents_contribute_pages_and_keep_their_own_annotations()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("merge")?;
        let main = tmp.path("main.pdf");
        let extra = tmp.path("extra.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(&main, &[PageSpec::new("Main page")])?;
        build_pdf(
            &extra,
            &[
                PageSpec::new("Merged one").annotated(1),
                PageSpec::new("Merged two"),
            ],
        )?;

        let notes = vec![make_note(0, "main note")];
        let plan = assembly(vec![plan(0, 0, 0), plan(1, 0, 0), plan(1, 1, 0)]);
        let report = assemble_pdf(&main, std::slice::from_ref(&extra), &plan, &notes, &[], &[],
        &[],
        &[], &output)?;
        assert_eq!(report.annotations.annotations_written, 1);

        let doc = Document::load(&output)?;
        assert_eq!(page_ids(&doc).len(), 3, "one main page plus two merged pages");
        assert!(page_content(&doc, 0).contains("Main page"));
        assert!(page_content(&doc, 1).contains("Merged one"));
        assert!(page_content(&doc, 2).contains("Merged two"));

        // The open document's note lands on the output page carrying its source page.
        let main_annots = page_annots(&doc, 0)?;
        assert_eq!(main_annots.len(), 1);
        assert_eq!(
            decode_pdf_text(main_annots[0].get(b"Contents")?)?,
            "main note"
        );

        // The merged document's own annotation came along on its page.
        let merged_annots = page_annots(&doc, 1)?;
        assert_eq!(merged_annots.len(), 1);
        assert_eq!(
            decode_pdf_text(merged_annots[0].get(b"Contents")?)?,
            "source annotation 0"
        );
        assert!(page_annots(&doc, 2)?.is_empty());
        Ok(())
    }

    #[test]
    fn inputs_are_never_modified_and_same_paths_are_rejected()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("inputs")?;
        let main = tmp.path("main.pdf");
        let extra = tmp.path("extra.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(&main, &[PageSpec::new("Main"), PageSpec::new("Main two")])?;
        build_pdf(&extra, &[PageSpec::new("Extra")])?;
        let main_before = std::fs::read(&main)?;
        let extra_before = std::fs::read(&extra)?;

        let plan = assembly(vec![plan(0, 1, 0), plan(0, 0, 0), plan(1, 0, 0)]);
        let notes = vec![make_note(0, "kept")];
        assemble_pdf(&main, std::slice::from_ref(&extra), &plan, &notes, &[], &[],
        &[],
        &[], &output)?;

        assert_eq!(std::fs::read(&main)?, main_before, "main is read only");
        assert_eq!(std::fs::read(&extra)?, extra_before, "merged is read only");
        let output_bytes = std::fs::read(&output)?;
        assert_ne!(output_bytes, main_before, "the output is a new document");
        assert!(Document::load(&output).is_ok());

        // Same-path output is refused, for the open document and for a merged one.
        for bad_output in [&main, &extra] {
            let err = assemble_pdf(&main, std::slice::from_ref(&extra), &plan, &notes, &[], &[],
        &[],
        &[], bad_output);
            assert!(matches!(err, Err(ExportError::SamePath)), "{bad_output:?}");
        }
        assert_eq!(std::fs::read(&main)?, main_before);
        assert_eq!(std::fs::read(&extra)?, extra_before);
        Ok(())
    }

    #[test]
    fn invalid_plans_are_rejected_before_anything_is_written()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("invalid")?;
        let input = tmp.path("in.pdf");
        build_pdf(&input, &[PageSpec::new("One"), PageSpec::new("Two")])?;

        let cases: Vec<(&str, Assembly)> = vec![
            ("empty plan", assembly(Vec::new())),
            ("missing document", assembly(vec![plan(1, 0, 0)])),
            ("page past the end", assembly(vec![plan(0, 7, 0)])),
            ("rotation not a multiple of 90", assembly(vec![plan(0, 0, 45)])),
            (
                "blank first without a size",
                assembly(vec![plan(0, BLANK_PAGE, 0)]),
            ),
            (
                "blank size that is not a page",
                Assembly {
                    pages: vec![plan(0, 0, 0), plan(0, BLANK_PAGE, 0)],
                    blank_size: Some((0.0, 300.0)),
                },
            ),
        ];

        for (label, plan) in &cases {
            let output = tmp.path(&format!("{}.pdf", label.replace(' ', "_")));
            let result = assemble_pdf(&input, &[], plan, &[], &[], &[],
        &[],
        &[], &output);
            assert!(
                matches!(result, Err(ExportError::InvalidPlan(_))),
                "{label} gave {result:?}"
            );
            assert!(!output.exists(), "{label} must not write an output");
        }

        // A note on a page the open document does not have is a typed error too.
        let output = tmp.path("note_out_of_range.pdf");
        let plan = assembly(vec![plan(0, 0, 0)]);
        let notes = vec![make_note(9, "nowhere")];
        let result = assemble_pdf(&input, &[], &plan, &notes, &[], &[],
        &[],
        &[], &output);
        assert!(matches!(result, Err(ExportError::PageOutOfRange(9))));
        assert!(!output.exists());
        Ok(())
    }

    #[test]
    fn a_repeated_page_carries_its_notes_each_time() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("repeat")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(&input, &[PageSpec::new("Twice"), PageSpec::new("Other")])?;

        let notes = vec![make_note(0, "appears twice")];
        let plan = assembly(vec![plan(0, 0, 0), plan(0, 1, 0), plan(0, 0, 0)]);
        let report = assemble_pdf(&input, &[], &plan, &notes, &[], &[],
        &[],
        &[], &output)?;
        assert_eq!(report.annotations.annotations_written, 2);

        let doc = Document::load(&output)?;
        assert_eq!(page_ids(&doc).len(), 3);
        assert_eq!(page_annots(&doc, 0)?.len(), 1);
        assert!(page_annots(&doc, 1)?.is_empty());
        assert_eq!(page_annots(&doc, 2)?.len(), 1, "each copy has its own note");
        Ok(())
    }

    #[test]
    fn rects_and_images_follow_their_page_to_the_front() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("rect_image_reorder")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(
            &input,
            &[PageSpec::new("Page one"), PageSpec::new("Page two")],
        )?;

        let rects = vec![make_rect(1)];
        let images = vec![make_image(1)];
        let plan = assembly(vec![plan(0, 1, 0), plan(0, 0, 0)]);
        let report = assemble_pdf(
            &input,
            &[],
            &plan,
            &[],
            &[],
            &[],
            &rects,
            &images,
            &output,
        )?;

        assert_eq!(report.rects_written, 1);
        assert_eq!(report.images_written, 1);
        assert_eq!(report.annotations.skipped_rects, 0);
        assert_eq!(report.annotations.skipped_images, 0);
        assert!(report.image_failures.is_empty());

        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 2, "the cover and the picture moved with the page");
        assert_eq!(annots[0].get(b"Subtype")?, &Object::Name(b"Square".to_vec()));
        assert_eq!(annots[1].get(b"Subtype")?, &Object::Name(b"Stamp".to_vec()));
        assert_close(
            &decode_f64_array(annots[0].get(b"Rect")?)?,
            &[72.0, 500.0, 240.0, 540.0],
            1e-3,
        );
        assert_close(
            &decode_f64_array(annots[1].get(b"Rect")?)?,
            &[100.0, 200.0, 300.0, 400.0],
            1e-3,
        );
        assert!(page_annots(&doc, 1)?.is_empty());
        Ok(())
    }

    #[test]
    fn rects_and_images_rotate_with_their_page() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("rect_image_rotate")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(&input, &[PageSpec::new("Turn me")])?;

        // The same page twice: upright, then a quarter turn.
        let rects = vec![make_rect(0)];
        let images = vec![make_image(0)];
        let plan = assembly(vec![plan(0, 0, 0), plan(0, 0, 90)]);
        let report = assemble_pdf(
            &input,
            &[],
            &plan,
            &[],
            &[],
            &[],
            &rects,
            &images,
            &output,
        )?;

        assert_eq!(report.rects_written, 2, "one cover on each copy");
        assert_eq!(report.images_written, 2, "one picture on each copy");

        let doc = Document::load(&output)?;
        assert_eq!(rotate_of(&doc, 0)?, 0);
        assert_eq!(rotate_of(&doc, 1)?, 90);
        assert_eq!(displayed_size(&doc, 1)?, (792.0, 612.0));

        // The cover and the picture keep the unrotated rectangle they had on the page, so
        // they still cover the same content and are drawn upright on the turned page.
        for index in [0, 1] {
            let annots = page_annots(&doc, index)?;
            assert_eq!(annots.len(), 2, "page {index}");
            assert_eq!(annots[0].get(b"Subtype")?, &Object::Name(b"Square".to_vec()));
            assert_eq!(annots[1].get(b"Subtype")?, &Object::Name(b"Stamp".to_vec()));
            assert_close(
                &decode_f64_array(annots[0].get(b"Rect")?)?,
                &[72.0, 500.0, 240.0, 540.0],
                1e-3,
            );
            assert_close(
                &decode_f64_array(annots[1].get(b"Rect")?)?,
                &[100.0, 200.0, 300.0, 400.0],
                1e-3,
            );
        }
        Ok(())
    }

    #[test]
    fn dropped_page_skips_its_rect_and_image() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("rect_image_drop")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(
            &input,
            &[
                PageSpec::new("First"),
                PageSpec::new("Second"),
                PageSpec::new("Third"),
            ],
        )?;

        let rects = vec![make_rect(0), make_rect(1)];
        let images = vec![make_image(1)];
        let plan = assembly(vec![plan(0, 0, 0), plan(0, 2, 0)]);
        let report = assemble_pdf(
            &input,
            &[],
            &plan,
            &[],
            &[],
            &[],
            &rects,
            &images,
            &output,
        )?;

        assert_eq!(
            report.annotations.skipped_rects, 1,
            "the dropped page's cover is counted, not lost"
        );
        assert_eq!(report.annotations.skipped_images, 1);
        assert_eq!(report.rects_written, 1, "the kept page's cover still exports");
        assert_eq!(report.images_written, 0);

        let doc = Document::load(&output)?;
        assert_eq!(page_ids(&doc).len(), 2);
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 1);
        assert_eq!(annots[0].get(b"Subtype")?, &Object::Name(b"Square".to_vec()));
        assert!(page_annots(&doc, 1)?.is_empty());
        Ok(())
    }

    #[test]
    fn repeated_page_carries_its_rects_and_images_each_time()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("rect_image_repeat")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(&input, &[PageSpec::new("Twice"), PageSpec::new("Other")])?;

        let rects = vec![make_rect(0)];
        let images = vec![make_image(0)];
        let plan = assembly(vec![plan(0, 0, 0), plan(0, 1, 0), plan(0, 0, 0)]);
        let report = assemble_pdf(
            &input,
            &[],
            &plan,
            &[],
            &[],
            &[],
            &rects,
            &images,
            &output,
        )?;

        assert_eq!(report.rects_written, 2);
        assert_eq!(report.images_written, 2);

        let doc = Document::load(&output)?;
        assert_eq!(page_annots(&doc, 0)?.len(), 2);
        assert!(page_annots(&doc, 1)?.is_empty());
        assert_eq!(
            page_annots(&doc, 2)?.len(),
            2,
            "each copy carries its own cover and picture"
        );
        Ok(())
    }

    #[test]
    fn an_unreadable_image_is_reported_not_swallowed() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("image_failure")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(&input, &[PageSpec::new("Only page")])?;

        let mut broken = make_image(0);
        broken.data = b"neither a png nor a jpeg".to_vec();
        let rects = vec![make_rect(0)];
        let report = assemble_pdf(
            &input,
            &[],
            &assembly(vec![plan(0, 0, 0)]),
            &[],
            &[],
            &[],
            &rects,
            &[broken],
            &output,
        )?;

        // The picture could not be placed, and the caller is told which one and where.
        assert_eq!(report.images_written, 0);
        assert_eq!(report.image_failures.len(), 1);
        assert_eq!(report.image_failures[0].page_index, 0);
        // Everything else still exported.
        assert_eq!(report.rects_written, 1);
        let doc = Document::load(&output)?;
        assert_eq!(page_ids(&doc).len(), 1);
        assert_eq!(page_annots(&doc, 0)?.len(), 1);
        Ok(())
    }

    #[test]
    fn output_is_a_typed_cross_reference_stream() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("xref")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf(&input, &[PageSpec::new("One")])?;

        assemble_pdf(&input, &[], &assembly(vec![plan(0, 0, 0)]), &[], &[], &[],
        &[],
        &[], &output)?;

        // A cross-reference stream without `/Type /XRef` is not a readable cross-reference:
        // qpdf reports the file as damaged, even though lenient viewers open it.
        let doc = Document::load(&output)?;
        assert_eq!(
            doc.trailer.get(b"Type")?,
            &Object::Name(b"XRef".to_vec()),
            "the trailer doubles as the cross-reference stream dictionary"
        );
        assert_eq!(doc.get_pages().len(), 1);

        assert_eq!(declared_version("1.4"), "1.5");
        assert_eq!(declared_version("1.7"), "1.7");
        assert_eq!(declared_version("2.0"), "2.0");
        assert_eq!(declared_version("nonsense"), "1.5");
        Ok(())
    }

    #[test]
    fn real_handout_assembly_if_configured() -> Result<(), Box<dyn std::error::Error>> {
        let Ok(path) = std::env::var("PDF_TEXT_TEST_FILE") else {
            eprintln!("skipping real_handout_assembly_if_configured: PDF_TEXT_TEST_FILE is not set");
            return Ok(());
        };
        let input = PathBuf::from(path);
        let tmp = TempDir::new("real_handout")?;
        let output = tmp.path("handout_assembled.pdf");

        let before = std::fs::read(&input)?;
        let source = Document::load(&input)?;
        let source_pages = page_ids(&source);
        if source_pages.len() < 2 {
            eprintln!("skipping real_handout_assembly_if_configured: fewer than two pages");
            return Ok(());
        }
        let second_page = source.get_page_content(source_pages[1]);

        // Swap the first two pages, quarter-turn the first one, and add a blank after it.
        let plan = assembly(vec![
            plan(0, 1, 0),
            plan(0, 0, 90),
            plan(0, BLANK_PAGE, 0),
        ]);
        let notes = vec![make_note(0, "handout note")];
        let report = assemble_pdf(&input, &[], &plan, &notes, &[], &[],
        &[],
        &[], &output)?;
        assert_eq!(report.annotations.annotations_written, 1);
        assert_eq!(report.annotations.skipped_notes, 0);

        let doc = Document::load(&output)?;
        assert_eq!(page_ids(&doc).len(), 3);
        let first_page = doc.get_page_content(page_ids(&doc)[0]);
        assert_eq!(
            first_page, second_page,
            "the handout's second page is the output's first page"
        );

        let (width_first, height_first) = displayed_size(&doc, 0)?;
        let (width_second, height_second) = displayed_size(&doc, 1)?;
        assert_eq!(
            (width_second, height_second),
            (height_first, width_first),
            "the quarter turn swaps the displayed size"
        );
        assert_eq!(
            displayed_size(&doc, 2)?,
            (width_second, height_second),
            "the blank matches the page before it"
        );
        assert_eq!(page_annots(&doc, 1)?.len(), 1);
        assert_eq!(std::fs::read(&input)?, before, "the handout is untouched");
        Ok(())
    }
}
