//! Export notes and page marks into a copy of a PDF as standard PDF annotations.
//!
//! - [`NoteKind::Note`] and [`NoteKind::Question`] export as sticky `/Text`
//!   annotations with `/Name /Comment` and `/Open false`.
//! - [`NoteKind::Highlight`] exports as a `/Highlight` annotation with
//!   `/QuadPoints` covering the word bounding box.
//! - [`crate::marks::InkStroke`] exports as an `/Ink` annotation with `/InkList`.
//! - [`crate::marks::TextBox`] exports as a `/FreeText` annotation with `/Contents`.
//! - [`crate::marks::RectMark`] exports as a `/Square` annotation whose appearance fills
//!   the rectangle, so a cover really covers what is under it.
//! - [`crate::marks::ImageMark`] exports as a `/Stamp` annotation whose appearance draws
//!   an image XObject: JPEG bytes go in as `DCTDecode` untouched, PNG is decoded and
//!   written as `FlateDecode`, with an `/SMask` when the PNG carries alpha.
//!
//! Covers and images are annotations rather than edits to the page content stream: the
//! module already appends annotations and preserves the ones a PDF arrived with, an
//! annotation can still be moved or removed in a viewer afterwards, and drawing into the
//! content would mean decompressing and rewriting streams this module never touches.
//!
//! Every annotation carries an appearance stream (`/AP /N`). Without one a viewer is free
//! to draw nothing: Acrobat and Edge both show the mark only because the appearance
//! stream is there. Ink strokes are stroked as a real polyline; text boxes are drawn with
//! Helvetica (base-14, never embedded) wrapped at the box width and clipped to its height.
//!
//! Mark coordinates are in *displayed* page space, exactly as the UI holds them. The
//! appearance stream is drawn in that same space and its `/Matrix` carries the inverse page
//! rotation, so a mark lands where the user drew it on a rotated page and reads upright
//! there.
//!
//! This module does not read the SQLite sidecar, UI state, or pdfium. The caller passes
//! values and receives an [`ExportReport`].

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};

use crate::marks::{self, ImageFormat, ImageMark, InkStroke, MarkId, RectMark, TextBox};
use crate::model::{BBox, Note, NoteKind};

/// RGB colour token for [`NoteKind::Note`] (teal), matching the UI palette.
pub const KIND_COLOR_NOTE: [f64; 3] = [0.08, 0.58, 0.55];
/// RGB colour token for [`NoteKind::Highlight`] (yellow), matching the UI palette.
pub const KIND_COLOR_HIGHLIGHT: [f64; 3] = [0.98, 0.85, 0.20];
/// RGB colour token for [`NoteKind::Question`] (blue), matching the UI palette.
pub const KIND_COLOR_QUESTION: [f64; 3] = [0.20, 0.45, 0.85];

/// Single named colour table shared with UI tokens (`0.0..=1.0` DeviceRGB).
pub const KIND_COLORS: [(NoteKind, [f64; 3]); 3] = [
    (NoteKind::Note, KIND_COLOR_NOTE),
    (NoteKind::Highlight, KIND_COLOR_HIGHLIGHT),
    (NoteKind::Question, KIND_COLOR_QUESTION),
];

/// PDF annotation flag bit 3 (value 4): Print annotation with page.
const ANNOT_FLAG_PRINT: i64 = 4;

/// Minimum width and height (in PDF user-space points) enforced on `/Rect`.
const MIN_RECT_SIDE: f64 = 1.0;

/// Padding inside a text box, in PDF points, on every side.
const TEXT_PADDING: f64 = 2.0;

/// Helvetica's leading as a multiple of the font size.
const TEXT_LEADING_FACTOR: f64 = 1.2;

/// How far below the box top the first baseline sits, as a multiple of the font size.
const TEXT_FIRST_BASELINE_FACTOR: f64 = 0.8;

/// Resource name of the Helvetica font inside a text appearance stream and `/DR`.
const HELVETICA_RESOURCE_NAME: &str = "Helv";

/// Guard against cycles in malformed indirect object reference chains.
const MAX_REF_DEPTH: usize = 64;

/// Guard against cycles in malformed `/Pages` parent trees.
const MAX_PARENT_DEPTH: usize = 64;

/// Resource name of the image inside an image mark's appearance stream.
const IMAGE_RESOURCE_NAME: &str = "Im0";
/// The graphics-state name a translucent appearance draws with.
const ALPHA_STATE_NAME: &str = "GS0";

/// Largest pixel count the exporter will decode from one PNG. A small file can still
/// decompress to gigabytes, and a page does not need more than this.
const MAX_IMAGE_PIXELS: u64 = 40_000_000;

/// The page marks to export, in one bundle.
///
/// A struct rather than more positional arguments: the exporter gains mark kinds over
/// time, and a caller that only has ink should not have to spell out two empty slices.
#[derive(Debug, Clone, Copy, Default)]
pub struct PageMarkSet<'a> {
    /// Free-hand ink strokes.
    pub strokes: &'a [InkStroke],
    /// User text placed on the page.
    pub boxes: &'a [TextBox],
    /// Opaque covers.
    pub rects: &'a [RectMark],
    /// Placed images.
    pub images: &'a [ImageMark],
}

/// Summary of an annotation export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExportReport {
    /// Notes written, which is every entry in `notes`.
    pub annotations_written: usize,
    /// Distinct pages that received at least one annotation.
    pub pages_touched: usize,
    /// Ink strokes written.
    pub strokes_written: usize,
    /// Text boxes written.
    pub boxes_written: usize,
    /// Notes whose page the plan left out.
    pub skipped_notes: usize,
    /// Ink strokes whose page the plan left out.
    pub skipped_strokes: usize,
    /// Text boxes whose page the plan left out.
    pub skipped_boxes: usize,
    /// Cover rectangles whose page the plan left out.
    pub skipped_rects: usize,
    /// Images whose page the plan left out.
    pub skipped_images: usize,
}

/// Summary of an export that also carried covers and images.
#[derive(Debug)]
pub struct FullExportReport {
    /// Notes, strokes and boxes, counted exactly as
    /// [`export_annotated_pdf_with_marks`] counts them.
    pub annotations: ExportReport,
    /// Cover rectangles written.
    pub rects_written: usize,
    /// Images written as XObjects.
    pub images_written: usize,
    /// Images that were skipped because their bytes could not be used. Everything else in
    /// the export was still written.
    pub image_failures: Vec<ImageFailure>,
}

/// One image mark that was not written, and why.
#[derive(Debug)]
pub struct ImageFailure {
    pub id: MarkId,
    pub page_index: usize,
    pub error: marks::MarksError,
}

/// Typed errors returned by [`export_annotated_pdf`] and
/// [`export_annotated_pdf_with_marks`].
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("could not read input PDF: {0}")]
    Read(#[from] std::io::Error),
    #[error("could not parse input PDF: {0}")]
    Parse(String),
    #[error("note is on page {0}, which the PDF does not have")]
    PageOutOfRange(usize),
    #[error("output path must differ from input path")]
    SamePath,
    #[error("could not write output PDF: {0}")]
    Write(String),
    /// A copy of the file at the output path could not be kept, so nothing was written.
    #[error("{0}")]
    Backup(#[from] crate::safety::BackupError),
    #[error("mark could not be exported: {0}")]
    Marks(#[from] marks::MarksError),
    #[error("invalid page plan: {0}")]
    InvalidPlan(String),
}

/// Resolved unrotated page geometry needed to convert displayed bboxes.
#[derive(Debug, Clone, Copy)]
struct PageGeometry {
    box_x0: f64,
    box_y0: f64,
    w_u: f64,
    h_u: f64,
    rotation: i64,
}

impl PageGeometry {
    /// Width and height of the page as the user sees it, after rotation.
    fn displayed_size(&self) -> (f64, f64) {
        match self.rotation {
            90 | 270 => (self.h_u, self.w_u),
            _ => (self.w_u, self.h_u),
        }
    }
}

/// Pre-validated unrotated annotation geometry ready to write.
#[derive(Debug, Clone, Copy)]
struct AnnotationGeometry {
    rect: [f64; 4],
    quad_points: [f64; 8],
}

/// A mark planned against its page but not yet written.
struct PlannedNote {
    page_id: ObjectId,
    geom: AnnotationGeometry,
}

/// A stroke planned against its page but not yet written.
struct PlannedInk {
    page_id: ObjectId,
    geom: AnnotationGeometry,
    appearance: Appearance,
    /// Points in unrotated page space, for `/InkList`.
    ink_points: Vec<[f64; 2]>,
}

/// A text box planned against its page but not yet written.
struct PlannedBox {
    page_id: ObjectId,
    geom: AnnotationGeometry,
    appearance: Appearance,
}

/// A cover rectangle planned against its page but not yet written.
struct PlannedRect {
    page_id: ObjectId,
    geom: AnnotationGeometry,
    appearance: Appearance,
}

/// An image planned against its page, decoded and ready to become an XObject.
struct PlannedImage<'a> {
    page_id: ObjectId,
    geom: AnnotationGeometry,
    page_geom: PageGeometry,
    image: &'a ImageMark,
    decoded: DecodedImage,
}

/// Export `notes` into a copy of the PDF at `input`, writing the result to `output`.
///
/// The input file is never modified. All notes and target pages are validated
/// before any annotation is added or any output file is written.
///
/// This is [`export_annotated_pdf_with_marks`] with no marks.
///
/// # Errors
///
/// Returns the matching [`ExportError`] variant.
pub fn export_annotated_pdf(
    input: &Path,
    output: &Path,
    notes: &[Note],
) -> Result<ExportReport, ExportError> {
    export_annotated_pdf_with_marks(input, output, notes, &[], &[])
}

/// Export `notes`, `strokes` and `boxes` into a copy of the PDF at `input`.
///
/// This is [`export_annotated_pdf_with_all_marks`] with no cover rectangles and no images;
/// it keeps the signature the ink and text-box callers already use.
///
/// # Errors
///
/// Returns the same errors as [`export_annotated_pdf_with_all_marks`].
pub fn export_annotated_pdf_with_marks(
    input: &Path,
    output: &Path,
    notes: &[Note],
    strokes: &[InkStroke],
    boxes: &[TextBox],
) -> Result<ExportReport, ExportError> {
    export_annotated_pdf_with_all_marks(
        input,
        output,
        notes,
        PageMarkSet {
            strokes,
            boxes,
            ..PageMarkSet::default()
        },
    )
    .map(|report| report.annotations)
}

/// Export `notes` and every kind of page mark into a copy of the PDF at `input`.
///
/// The input file is never modified, existing annotations on every page are kept (direct
/// and indirect `/Annots` alike), and nothing is written unless every note and mark passed
/// validation against its page.
///
/// One exception, on purpose: an image mark whose bytes cannot be used is skipped and
/// reported in [`FullExportReport::image_failures`], and the rest of the export still
/// happens. Losing one picture must not cost the user every other mark on the document.
///
/// # Errors
///
/// Returns [`ExportError::SamePath`] if `output` is `input`, [`ExportError::PageOutOfRange`]
/// if a note or mark names a page the PDF does not have, [`ExportError::Marks`] if a mark
/// fails validation, and [`ExportError::Parse`] or [`ExportError::Write`] for a PDF this
/// module cannot handle.
pub fn export_annotated_pdf_with_all_marks(
    input: &Path,
    output: &Path,
    notes: &[Note],
    page_marks: PageMarkSet<'_>,
) -> Result<FullExportReport, ExportError> {
    if paths_refer_to_same_file(input, output) {
        return Err(ExportError::SamePath);
    }

    let input_bytes = std::fs::read(input)?;
    let mut doc = Document::load_mem(&input_bytes)
        .map_err(|e| ExportError::Parse(e.to_string()))?;

    let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let PageMarkSet {
        strokes,
        boxes,
        rects,
        images,
    } = page_marks;

    // Validate every note and mark and precompute its unrotated geometry before mutating
    // the document. Nothing below the plan can fail for a bad input.
    let mut planned_notes = Vec::with_capacity(notes.len());
    for note in notes {
        let page_index = note.anchor.page_index;
        let page_id = *page_ids
            .get(page_index)
            .ok_or(ExportError::PageOutOfRange(page_index))?;
        let page_geom = resolve_page_geometry(&doc, page_id, page_index)?;
        let geom = build_annotation_geometry(&note.anchor.bbox, page_geom)?;
        validate_page_annots_shape(&doc, page_id, page_index)?;
        planned_notes.push(PlannedNote { page_id, geom });
    }

    let mut planned_strokes = Vec::with_capacity(strokes.len());
    for stroke in strokes {
        let page_index = stroke.page_index;
        let page_id = *page_ids
            .get(page_index)
            .ok_or(ExportError::PageOutOfRange(page_index))?;
        let page_geom = resolve_page_geometry(&doc, page_id, page_index)?;
        let (page_w, page_h) = page_geom.displayed_size();
        marks::validate_stroke(stroke, page_w as f32, page_h as f32)?;
        let geom = build_annotation_geometry(&stroke_bounds(stroke), page_geom)?;
        validate_page_annots_shape(&doc, page_id, page_index)?;
        planned_strokes.push(PlannedInk {
            page_id,
            geom,
            appearance: build_ink_appearance(stroke, page_geom),
            ink_points: stroke_points_in_page_space(stroke, page_geom),
        });
    }

    let mut planned_boxes = Vec::with_capacity(boxes.len());
    for text_box in boxes {
        let page_index = text_box.page_index;
        let page_id = *page_ids
            .get(page_index)
            .ok_or(ExportError::PageOutOfRange(page_index))?;
        let page_geom = resolve_page_geometry(&doc, page_id, page_index)?;
        let (page_w, page_h) = page_geom.displayed_size();
        marks::validate_box(text_box, page_w as f32, page_h as f32)?;
        let geom = build_annotation_geometry(&text_box.bbox, page_geom)?;
        validate_page_annots_shape(&doc, page_id, page_index)?;
        planned_boxes.push(PlannedBox {
            page_id,
            geom,
            appearance: build_text_appearance(text_box, page_geom),
        });
    }

    let mut planned_rects = Vec::with_capacity(rects.len());
    for rect in rects {
        let page_index = rect.page_index;
        let page_id = *page_ids
            .get(page_index)
            .ok_or(ExportError::PageOutOfRange(page_index))?;
        let page_geom = resolve_page_geometry(&doc, page_id, page_index)?;
        let (page_w, page_h) = page_geom.displayed_size();
        marks::validate_rect(rect, page_w as f32, page_h as f32)?;
        let geom = build_annotation_geometry(&rect.bbox, page_geom)?;
        validate_page_annots_shape(&doc, page_id, page_index)?;
        planned_rects.push(PlannedRect {
            page_id,
            geom,
            appearance: build_rect_appearance(rect, page_geom),
        });
    }

    // An image's geometry is validated like any other mark, but its bytes are not: a
    // picture that cannot be decoded is a per-image failure, not a failed export.
    let mut planned_images = Vec::with_capacity(images.len());
    let mut image_failures = Vec::new();
    for image in images {
        let page_index = image.page_index;
        let page_id = *page_ids
            .get(page_index)
            .ok_or(ExportError::PageOutOfRange(page_index))?;
        let page_geom = resolve_page_geometry(&doc, page_id, page_index)?;
        let (page_w, page_h) = page_geom.displayed_size();
        marks::validate_image(image, page_w as f32, page_h as f32)?;
        let geom = build_annotation_geometry(&image.bbox, page_geom)?;
        validate_page_annots_shape(&doc, page_id, page_index)?;
        match decode_image(image) {
            Ok(decoded) => planned_images.push(PlannedImage {
                page_id,
                geom,
                page_geom,
                image,
                decoded,
            }),
            Err(error) => image_failures.push(ImageFailure {
                id: image.id,
                page_index,
                error,
            }),
        }
    }

    let helvetica_id = if planned_boxes.is_empty() {
        None
    } else {
        Some(add_helvetica_font(&mut doc))
    };

    let mut pages_touched = BTreeSet::new();

    for (note, planned) in notes.iter().zip(planned_notes) {
        let annot_dict = build_annotation_dict(note, planned.page_id, planned.geom);
        let annot_id = doc.add_object(annot_dict);
        append_annotation(&mut doc, planned.page_id, annot_id, note.anchor.page_index)?;
        pages_touched.insert(note.anchor.page_index);
    }

    for (stroke, planned) in strokes.iter().zip(planned_strokes) {
        let ap_id = doc.add_object(planned.appearance.into_object(helvetica_id));
        let annot_dict = build_ink_annotation_dict(
            stroke,
            planned.page_id,
            planned.geom,
            ap_id,
            &planned.ink_points,
        );
        let annot_id = doc.add_object(annot_dict);
        append_annotation(&mut doc, planned.page_id, annot_id, stroke.page_index)?;
        pages_touched.insert(stroke.page_index);
    }

    for (text_box, planned) in boxes.iter().zip(planned_boxes) {
        let ap_id = doc.add_object(planned.appearance.into_object(helvetica_id));
        let annot_dict =
            build_free_text_annotation_dict(text_box, planned.page_id, planned.geom, ap_id, helvetica_id);
        let annot_id = doc.add_object(annot_dict);
        append_annotation(&mut doc, planned.page_id, annot_id, text_box.page_index)?;
        pages_touched.insert(text_box.page_index);
    }

    for (rect, planned) in rects.iter().zip(planned_rects) {
        let ap_id = doc.add_object(planned.appearance.into_object(None));
        let annot_dict = build_rect_annotation_dict(rect, planned.page_id, planned.geom, ap_id);
        let annot_id = doc.add_object(annot_dict);
        append_annotation(&mut doc, planned.page_id, annot_id, rect.page_index)?;
        pages_touched.insert(rect.page_index);
    }

    let images_written = planned_images.len();
    for planned in planned_images {
        let image = planned.image;
        let smask_id = planned
            .decoded
            .alpha
            .clone()
            .map(|alpha| doc.add_object(build_alpha_xobject(&planned.decoded, alpha)));
        let image_id = doc.add_object(build_image_xobject(&planned.decoded, smask_id));
        let appearance = build_image_appearance(image, planned.page_geom);
        let ap_id = doc.add_object(appearance.into_object_with(None, Some(image_id)));
        let annot_dict =
            build_image_annotation_dict(image, planned.page_id, planned.geom, ap_id);
        let annot_id = doc.add_object(annot_dict);
        append_annotation(&mut doc, planned.page_id, annot_id, image.page_index)?;
        pages_touched.insert(image.page_index);
    }

    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)
        .map_err(|e| ExportError::Write(e.to_string()))?;
    // The export is a new file, but the path the user picked may already hold one:
    // the version store copies whatever is there aside before this replaces it.
    crate::safety::replace_file(output, &bytes)?;

    Ok(FullExportReport {
        annotations: ExportReport {
            annotations_written: notes.len() + strokes.len() + boxes.len() + rects.len() + images_written,
            pages_touched: pages_touched.len(),
            strokes_written: strokes.len(),
            boxes_written: boxes.len(),
            skipped_notes: 0,
            skipped_strokes: 0,
            skipped_boxes: 0,
            skipped_rects: 0,
            skipped_images: 0,
        },
        rects_written: rects.len(),
        images_written,
        image_failures,
    })
}

/// A form XObject ready to become an annotation's `/AP /N`.
struct Appearance {
    /// Bounding box in the appearance's own space, which is displayed page space.
    bbox: [f64; 4],
    /// Maps the appearance's space into unrotated page space.
    matrix: [f64; 6],
    /// The content stream.
    content: String,
    /// Whether the content stream draws text and needs a font resource.
    uses_font: bool,
    /// Opacity of everything the stream draws, `1.0` for fully opaque.
    alpha: f32,
}

impl Appearance {
    /// Builds the form XObject, with `font` wired into `/Resources /Font` when the
    /// content draws text.
    fn into_object(self, font: Option<ObjectId>) -> Object {
        self.into_object_with(font, None)
    }

    /// Builds the form XObject, wiring `font` into `/Resources /Font` when the content
    /// draws text and `image` into `/Resources /XObject` when it draws an image.
    fn into_object_with(self, font: Option<ObjectId>, image: Option<ObjectId>) -> Object {
        let mut resources = Dictionary::new();
        if self.uses_font {
            if let Some(font_id) = font {
                let mut fonts = Dictionary::new();
                fonts.set(HELVETICA_RESOURCE_NAME, Object::Reference(font_id));
                resources.set("Font", Object::Dictionary(fonts));
            }
        }
        if let Some(image_id) = image {
            let mut xobjects = Dictionary::new();
            xobjects.set(IMAGE_RESOURCE_NAME, Object::Reference(image_id));
            resources.set("XObject", Object::Dictionary(xobjects));
        }
        // A translucent mark carries its opacity in a graphics state, which both
        // strokes (`CA`) and fills (`ca`) honour, so the text under a highlighter
        // stays readable in every viewer.
        let translucent = self.alpha < 1.0;
        let mut content = self.content;
        if translucent {
            let mut state = Dictionary::new();
            state.set("Type", Object::Name(b"ExtGState".to_vec()));
            state.set("ca", Object::Real(f64::from(self.alpha)));
            state.set("CA", Object::Real(f64::from(self.alpha)));
            let mut states = Dictionary::new();
            states.set(ALPHA_STATE_NAME, Object::Dictionary(state));
            resources.set("ExtGState", Object::Dictionary(states));
            content.insert_str(0, &format!("/{ALPHA_STATE_NAME} gs\n"));
        }

        let content = content.into_bytes();
        let mut dict = Dictionary::new();
        dict.set("Type", Object::Name(b"XObject".to_vec()));
        dict.set("Subtype", Object::Name(b"Form".to_vec()));
        dict.set("FormType", Object::Integer(1));
        dict.set("BBox", rect_to_pdf_array(self.bbox));
        dict.set(
            "Matrix",
            Object::Array(self.matrix.into_iter().map(Object::Real).collect()),
        );
        dict.set("Resources", Object::Dictionary(resources));
        dict.set("Length", Object::Integer(content.len() as i64));

        Object::Stream(Stream::new(dict, content))
    }
}

/// The map from displayed page space into unrotated page space, as a PDF `/Matrix`.
///
/// This is the inverse of [`displayed_to_unrotated_point`], written as an affine matrix so
/// an appearance stream can be drawn in the coordinates the user drew in and still land in
/// the right place, upright, on a rotated page.
fn appearance_matrix(geom: PageGeometry) -> [f64; 6] {
    match geom.rotation {
        90 => [0.0, 1.0, -1.0, 0.0, geom.box_x0 + geom.w_u, geom.box_y0],
        180 => [-1.0, 0.0, 0.0, -1.0, geom.box_x0 + geom.w_u, geom.box_y0 + geom.h_u],
        270 => [0.0, -1.0, 1.0, 0.0, geom.box_x0, geom.box_y0 + geom.h_u],
        _ => [1.0, 0.0, 0.0, 1.0, geom.box_x0, geom.box_y0],
    }
}

/// The displayed-space bounding box of a stroke, padded by half its width so the caps and
/// joins are not clipped by `/Rect`.
fn stroke_bounds(stroke: &InkStroke) -> BBox {
    let pad = f64::from(stroke.width) * 0.5 + 0.5;
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for point in &stroke.points {
        let x = f64::from(point.x);
        let y = f64::from(point.y);
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    if !min_x.is_finite() || !max_x.is_finite() || !min_y.is_finite() || !max_y.is_finite() {
        // Validation rejects this before it reaches here; a degenerate box is the safe
        // fallback, and `ensure_min_rect` widens it to the minimum side.
        return BBox {
            x0: 0.0,
            y0: 0.0,
            x1: 0.0,
            y1: 0.0,
        };
    }
    BBox {
        x0: (min_x - pad) as f32,
        y0: (min_y - pad) as f32,
        x1: (max_x + pad) as f32,
        y1: (max_y + pad) as f32,
    }
}

/// The stroke's points in unrotated page space, for `/InkList`.
fn stroke_points_in_page_space(stroke: &InkStroke, geom: PageGeometry) -> Vec<[f64; 2]> {
    stroke
        .points
        .iter()
        .map(|point| {
            let (x, y) =
                displayed_to_unrotated_point(f64::from(point.x), f64::from(point.y), geom);
            [x, y]
        })
        .collect()
}

/// Builds the `/AP /N` content for an ink stroke: the polyline stroked in its own colour
/// and width, with round caps and joins.
fn build_ink_appearance(stroke: &InkStroke, geom: PageGeometry) -> Appearance {
    let bounds = stroke_bounds(stroke);
    let bbox = [
        f64::from(bounds.x0),
        f64::from(bounds.y0),
        f64::from(bounds.x1),
        f64::from(bounds.y1),
    ];
    let [red, green, blue] = color_components(stroke.color);

    let mut content = String::with_capacity(96 + stroke.points.len() * 24);
    content.push_str("q\n");
    content.push_str(&format!(
        "{} {} {} RG\n",
        num(red),
        num(green),
        num(blue)
    ));
    content.push_str(&format!("{} w\n", num(f64::from(stroke.width))));
    content.push_str("1 J\n1 j\n");
    for (index, point) in stroke.points.iter().enumerate() {
        let operator = if index == 0 { "m" } else { "l" };
        content.push_str(&format!(
            "{} {} {}\n",
            num(f64::from(point.x)),
            num(f64::from(point.y)),
            operator
        ));
    }
    content.push_str("S\nQ\n");

    Appearance {
        bbox,
        matrix: appearance_matrix(geom),
        content,
        uses_font: false,
        alpha: stroke.alpha,
    }
}

/// Builds the `/AP /N` content for a text box: the text wrapped at the box width, drawn
/// with Helvetica at its font size, clipped to the box.
///
/// Characters Helvetica cannot show are drawn as `?`. The full text still goes into the
/// annotation's `/Contents`, so nothing is lost for a viewer that renders text itself.
fn build_text_appearance(text_box: &TextBox, geom: PageGeometry) -> Appearance {
    let bbox = [
        f64::from(text_box.bbox.x0),
        f64::from(text_box.bbox.y0),
        f64::from(text_box.bbox.x1),
        f64::from(text_box.bbox.y1),
    ];
    let font_size = f64::from(text_box.font_size);
    let leading = font_size * TEXT_LEADING_FACTOR;
    let width = (bbox[2] - bbox[0]).max(1.0);
    let height = (bbox[3] - bbox[1]).max(1.0);
    let lines = wrap_text(&text_box.text, width - 2.0 * TEXT_PADDING, font_size);
    let [red, green, blue] = color_components(text_box.color);

    let mut content = String::with_capacity(160 + lines.len() * 48);
    content.push_str("q\n");
    content.push_str(&format!(
        "{} {} {} {} re W n\n",
        num(bbox[0]),
        num(bbox[1]),
        num(width),
        num(height)
    ));
    content.push_str("BT\n");
    content.push_str(&format!("/{HELVETICA_RESOURCE_NAME} {} Tf\n", num(font_size)));
    content.push_str(&format!(
        "{} {} {} rg\n",
        num(red),
        num(green),
        num(blue)
    ));

    let mut baseline = bbox[3] - TEXT_PADDING - font_size * TEXT_FIRST_BASELINE_FACTOR;
    for (index, line) in lines.iter().enumerate() {
        if index > 0 && baseline + font_size * 0.25 < bbox[1] {
            break;
        }
        if index == 0 {
            content.push_str(&format!(
                "1 0 0 1 {} {} Tm\n",
                num(bbox[0] + TEXT_PADDING),
                num(baseline)
            ));
        } else {
            content.push_str(&format!("0 {} Td\n", num(-leading)));
        }
        content.push_str(&format!("({}) Tj\n", escape_pdf_literal(line)));
        baseline -= leading;
    }
    content.push_str("ET\nQ\n");

    Appearance {
        bbox,
        matrix: appearance_matrix(geom),
        content,
        uses_font: true,
        alpha: 1.0,
    }
}

/// Builds the `/AP /N` content for a cover: the rectangle filled with the mark's colour,
/// drawn in displayed page space with no border at all.
fn build_rect_appearance(rect: &RectMark, geom: PageGeometry) -> Appearance {
    let bbox = [
        f64::from(rect.bbox.x0),
        f64::from(rect.bbox.y0),
        f64::from(rect.bbox.x1),
        f64::from(rect.bbox.y1),
    ];
    let [red, green, blue] = color_components(rect.color);
    let width = (bbox[2] - bbox[0]).max(MIN_RECT_SIDE);
    let height = (bbox[3] - bbox[1]).max(MIN_RECT_SIDE);

    let mut content = String::with_capacity(80);
    content.push_str("q\n");
    content.push_str(&format!("{} {} {} rg\n", num(red), num(green), num(blue)));
    content.push_str(&format!(
        "{} {} {} {} re f\n",
        num(bbox[0]),
        num(bbox[1]),
        num(width),
        num(height)
    ));
    content.push_str("Q\n");

    Appearance {
        bbox,
        matrix: appearance_matrix(geom),
        content,
        uses_font: false,
        alpha: 1.0,
    }
}

/// Builds the `/AP /N` content for a placed image: the image XObject scaled to fill the
/// mark's bbox, drawn in displayed page space so the `/Matrix` rotation carries it.
fn build_image_appearance(image: &ImageMark, geom: PageGeometry) -> Appearance {
    let bbox = [
        f64::from(image.bbox.x0),
        f64::from(image.bbox.y0),
        f64::from(image.bbox.x1),
        f64::from(image.bbox.y1),
    ];
    let width = (bbox[2] - bbox[0]).max(MIN_RECT_SIDE);
    let height = (bbox[3] - bbox[1]).max(MIN_RECT_SIDE);

    let mut content = String::with_capacity(64);
    content.push_str("q\n");
    content.push_str(&format!(
        "{} 0 0 {} {} {} cm\n",
        num(width),
        num(height),
        num(bbox[0]),
        num(bbox[1])
    ));
    content.push_str(&format!("/{IMAGE_RESOURCE_NAME} Do\n"));
    content.push_str("Q\n");

    Appearance {
        bbox,
        matrix: appearance_matrix(geom),
        content,
        uses_font: false,
        alpha: 1.0,
    }
}

/// The Helvetica base-14 font, referenced by every text appearance and by `/DR`.
fn add_helvetica_font(doc: &mut Document) -> ObjectId {
    let mut font = Dictionary::new();
    font.set("Type", Object::Name(b"Font".to_vec()));
    font.set("Subtype", Object::Name(b"Type1".to_vec()));
    font.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
    font.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
    doc.add_object(font)
}

/// Wraps `text` to `max_width` at `font_size`, breaking on spaces and hard-splitting a
/// single word that is wider than the box. Explicit newlines start a new line.
fn wrap_text(text: &str, max_width: f64, font_size: f64) -> Vec<String> {
    let limit = max_width.max(font_size * 0.5);
    let space_width = measure_text(" ", font_size);
    let mut lines: Vec<String> = Vec::new();

    for paragraph in text.split('\n') {
        let mut current = String::new();
        let mut current_width = 0.0_f64;

        for word in paragraph.split_whitespace() {
            let word: String = word.chars().filter_map(drawable_char).collect();
            if word.is_empty() {
                continue;
            }
            let word_width = measure_text(&word, font_size);

            if !current.is_empty() {
                if current_width + space_width + word_width <= limit {
                    current.push(' ');
                    current.push_str(&word);
                    current_width += space_width + word_width;
                    continue;
                }
                lines.push(std::mem::take(&mut current));
                current_width = 0.0;
            }

            let mut rest = word.as_str();
            loop {
                let rest_width = measure_text(rest, font_size);
                if rest_width <= limit {
                    current.push_str(rest);
                    current_width = rest_width;
                    break;
                }
                let split = longest_prefix(rest, limit, font_size);
                if split == 0 {
                    current.push_str(rest);
                    current_width = rest_width;
                    break;
                }
                let (head, tail) = rest.split_at(split);
                lines.push(head.to_owned());
                rest = tail;
            }
        }
        lines.push(current);
    }

    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// The byte length of the longest prefix of `text` that fits in `limit`.
fn longest_prefix(text: &str, limit: f64, font_size: f64) -> usize {
    let mut width = 0.0;
    let mut end = 0;
    for (index, ch) in text.char_indices() {
        let next = width + width_of(ch) * font_size / 1000.0;
        if next > limit && end > 0 {
            break;
        }
        width = next;
        end = index + ch.len_utf8();
    }
    end
}

/// The characters a Helvetica base-14 font is guaranteed to draw here: printable ASCII,
/// with tabs as spaces and everything else as `?`.
fn drawable_char(ch: char) -> Option<char> {
    match ch {
        '\t' => Some(' '),
        '\u{20}'..='\u{7e}' => Some(ch),
        _ => Some('?'),
    }
}

fn measure_text(text: &str, font_size: f64) -> f64 {
    text.chars()
        .map(|ch| width_of(ch) * font_size / 1000.0)
        .sum()
}

/// Helvetica advance widths for ASCII 32..=126, in 1/1000 em, from the base-14 metrics.
fn width_of(ch: char) -> f64 {
    const HELVETICA_WIDTHS: [u16; 95] = [
        278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556,
        556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722,
        722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722,
        667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556,
        556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500,
        500, 334, 260, 334, 584,
    ];
    let code = ch as u32;
    let index = if (0x20..=0x7e).contains(&code) {
        code - 0x20
    } else {
        u32::from(b'?') - 0x20
    };
    f64::from(HELVETICA_WIDTHS[index as usize])
}

/// Escapes `(` , `)` and `\` for a PDF literal string.
fn escape_pdf_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for ch in text.chars() {
        match ch {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Formats a number for a content stream: at most four decimals, no trailing zeros.
fn num(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_owned();
    }
    let mut text = format!("{value:.4}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" {
        return "0".to_owned();
    }
    text
}

/// An `[u8; 3]` colour as `0.0..=1.0` DeviceRGB components.
fn color_components(color: [u8; 3]) -> [f64; 3] {
    [
        f64::from(color[0]) / 255.0,
        f64::from(color[1]) / 255.0,
        f64::from(color[2]) / 255.0,
    ]
}

/// A mark colour as the `/C` array.
fn color_to_pdf_array(color: [u8; 3]) -> Object {
    Object::Array(
        color_components(color)
            .into_iter()
            .map(Object::Real)
            .collect(),
    )
}

/// `/AP << /N ap_id 0 R >>`.
fn appearance_reference(ap_id: ObjectId) -> Object {
    let mut ap = Dictionary::new();
    ap.set("N", Object::Reference(ap_id));
    Object::Dictionary(ap)
}

/// Builds the `/Ink` annotation dictionary for `stroke`.
fn build_ink_annotation_dict(
    stroke: &InkStroke,
    page_id: ObjectId,
    geom: AnnotationGeometry,
    ap_id: ObjectId,
    ink_points: &[[f64; 2]],
) -> Dictionary {
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"Annot".to_vec()));
    dict.set("Subtype", Object::Name(b"Ink".to_vec()));
    dict.set("P", Object::Reference(page_id));
    dict.set("Rect", rect_to_pdf_array(geom.rect));

    let mut ink_list = Vec::with_capacity(ink_points.len() * 2);
    for [x, y] in ink_points {
        ink_list.push(Object::Real(*x));
        ink_list.push(Object::Real(*y));
    }
    dict.set("InkList", Object::Array(vec![Object::Array(ink_list)]));

    dict.set("C", color_to_pdf_array(stroke.color));

    let mut border = Dictionary::new();
    border.set("S", Object::Name(b"S".to_vec()));
    border.set("W", Object::Real(f64::from(stroke.width)));
    dict.set("BS", Object::Dictionary(border));

    dict.set("F", Object::Integer(ANNOT_FLAG_PRINT));
    if stroke.updated_at > 0 {
        dict.set("M", encode_pdf_text(&format_pdf_date(stroke.updated_at)));
    }
    dict.set("AP", appearance_reference(ap_id));

    dict
}

/// Builds the `/FreeText` annotation dictionary for `text_box`.
fn build_free_text_annotation_dict(
    text_box: &TextBox,
    page_id: ObjectId,
    geom: AnnotationGeometry,
    ap_id: ObjectId,
    font: Option<ObjectId>,
) -> Dictionary {
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"Annot".to_vec()));
    dict.set("Subtype", Object::Name(b"FreeText".to_vec()));
    dict.set("P", Object::Reference(page_id));
    dict.set("Rect", rect_to_pdf_array(geom.rect));

    dict.set("Contents", encode_pdf_text(&text_box.text));
    dict.set("C", color_to_pdf_array(text_box.color));
    dict.set(
        "DA",
        encode_pdf_text(&format!(
            "/{HELVETICA_RESOURCE_NAME} {} Tf 0 g",
            num(f64::from(text_box.font_size))
        )),
    );
    dict.set("Q", Object::Integer(0));

    if let Some(font_id) = font {
        let mut fonts = Dictionary::new();
        fonts.set(HELVETICA_RESOURCE_NAME, Object::Reference(font_id));
        let mut resources = Dictionary::new();
        resources.set("Font", Object::Dictionary(fonts));
        dict.set("DR", Object::Dictionary(resources));
    }

    dict.set("F", Object::Integer(ANNOT_FLAG_PRINT));
    if text_box.updated_at > 0 {
        dict.set("M", encode_pdf_text(&format_pdf_date(text_box.updated_at)));
    }
    dict.set("AP", appearance_reference(ap_id));

    dict
}
/// Builds the `/Square` annotation dictionary for a cover.
///
/// `/Square` is the standard "rectangle" annotation, `/IC` is its interior colour, and a
/// zero-width `/BS` keeps a viewer from drawing a border around the white-out. The fill
/// itself comes from the appearance stream, which is what viewers actually paint.
fn build_rect_annotation_dict(
    rect: &RectMark,
    page_id: ObjectId,
    geom: AnnotationGeometry,
    ap_id: ObjectId,
) -> Dictionary {
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"Annot".to_vec()));
    dict.set("Subtype", Object::Name(b"Square".to_vec()));
    dict.set("P", Object::Reference(page_id));
    dict.set("Rect", rect_to_pdf_array(geom.rect));
    dict.set("IC", color_to_pdf_array(rect.color));

    let mut border = Dictionary::new();
    border.set("S", Object::Name(b"S".to_vec()));
    border.set("W", Object::Real(0.0));
    dict.set("BS", Object::Dictionary(border));

    dict.set("F", Object::Integer(ANNOT_FLAG_PRINT));
    if rect.updated_at > 0 {
        dict.set("M", encode_pdf_text(&format_pdf_date(rect.updated_at)));
    }
    dict.set("AP", appearance_reference(ap_id));

    dict
}

/// Builds the `/Stamp` annotation dictionary for a placed image.
///
/// A stamp is the standard subtype for a picture dropped onto a page, and its appearance
/// stream is what draws the image XObject.
fn build_image_annotation_dict(
    image: &ImageMark,
    page_id: ObjectId,
    geom: AnnotationGeometry,
    ap_id: ObjectId,
) -> Dictionary {
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"Annot".to_vec()));
    dict.set("Subtype", Object::Name(b"Stamp".to_vec()));
    dict.set("P", Object::Reference(page_id));
    dict.set("Rect", rect_to_pdf_array(geom.rect));
    dict.set("F", Object::Integer(ANNOT_FLAG_PRINT));
    if image.updated_at > 0 {
        dict.set("M", encode_pdf_text(&format_pdf_date(image.updated_at)));
    }
    dict.set("AP", appearance_reference(ap_id));

    dict
}

/// An image ready to become a PDF image XObject.
pub(crate) struct DecodedImage {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// `/DeviceRGB`, `/DeviceGray` or `/DeviceCMYK`.
    color_space: &'static [u8],
    /// `/DCTDecode` for a JPEG passed through, `/FlateDecode` for decoded PNG samples.
    filter: &'static [u8],
    /// The bytes of the image stream, already in the filter's format.
    data: Vec<u8>,
    /// 8-bit alpha samples, already zlib-compressed, for an `/SMask`.
    pub(crate) alpha: Option<Vec<u8>>,
    /// Whether the samples need the inverted `/Decode` an Adobe CMYK JPEG carries.
    invert_cmyk: bool,
}

/// Turns an image mark's bytes into the stream data a PDF image XObject needs.
///
/// # Errors
///
/// Returns [`marks::MarksError::EmptyImage`], [`marks::MarksError::ImageTooLarge`] or
/// [`marks::MarksError::InvalidImage`] when the bytes cannot be used. The exporter records
/// that as an [`ImageFailure`] instead of failing the whole export.
/// Turns raw image bytes into the stream data an image XObject needs.
///
/// The same path an image mark takes at export, so a picture being replaced in
/// place goes through the same decoding, the same size limit and the same
/// `/SMask` handling as a picture the user placed.
pub(crate) fn decode_image_bytes(data: &[u8], id: MarkId) -> Result<DecodedImage, marks::MarksError> {
    let image = ImageMark {
        id,
        page_index: 0,
        bbox: BBox {
            x0: 0.0,
            y0: 0.0,
            x1: 1.0,
            y1: 1.0,
        },
        data: data.to_vec(),
        created_at: 0,
        updated_at: 0,
    };
    decode_image(&image)
}

fn decode_image(image: &ImageMark) -> Result<DecodedImage, marks::MarksError> {
    marks::validate_image_data(image)?;
    match marks::image_format(&image.data) {
        Some(ImageFormat::Jpeg) => decode_jpeg(image),
        Some(ImageFormat::Png) => decode_png(image),
        None => Err(invalid_image(
            image.id,
            "the bytes carry neither a PNG nor a JPEG header".to_owned(),
        )),
    }
}

/// A JPEG goes into the PDF exactly as it arrived: `DCTDecode` is the same codec, so the
/// exporter only reads the frame header to learn the size and colour layout.
fn decode_jpeg(image: &ImageMark) -> Result<DecodedImage, marks::MarksError> {
    let header = parse_jpeg(&image.data).map_err(|detail| invalid_image(image.id, detail))?;
    let color_space: &'static [u8] = match header.components {
        1 => b"DeviceGray",
        3 => b"DeviceRGB",
        4 => b"DeviceCMYK",
        other => {
            return Err(invalid_image(
                image.id,
                format!("the JPEG frame has {other} colour components"),
            ));
        }
    };
    Ok(DecodedImage {
        width: header.width,
        height: header.height,
        color_space,
        filter: b"DCTDecode",
        data: image.data.clone(),
        alpha: None,
        invert_cmyk: header.components == 4 && header.adobe,
    })
}

/// What the exporter needs from a JPEG's header: its size and its colour layout.
struct JpegHeader {
    width: u32,
    height: u32,
    components: u8,
    /// Whether an Adobe APP14 marker is present, which marks an inverted CMYK file.
    adobe: bool,
}

/// Walks a JPEG's markers up to its frame header.
///
/// The compressed data is never touched: a JPEG is copied into the PDF verbatim, so all
/// the exporter needs is the width, the height and the number of colour components.
fn parse_jpeg(data: &[u8]) -> Result<JpegHeader, String> {
    if data.len() < 4 {
        return Err("the file is shorter than a JPEG header".to_owned());
    }
    let mut pos = 2; // past the SOI marker
    let mut adobe = false;
    while pos + 3 < data.len() {
        if data[pos] != 0xff {
            return Err(format!("expected a JPEG marker at byte {pos}"));
        }
        let marker = data[pos + 1];
        pos += 2;
        if marker == 0xff {
            // Fill byte before a marker: step back one and read it again.
            pos -= 1;
            continue;
        }
        match marker {
            // Standalone markers carry no length field.
            0xd8 | 0x01 => continue,
            // End of image, or start of scan: the frame header is behind us.
            0xd9 | 0xda => break,
            _ => {}
        }
        if pos + 2 > data.len() {
            return Err("a JPEG segment runs past the end of the file".to_owned());
        }
        let length = usize::from(u16::from_be_bytes([data[pos], data[pos + 1]]));
        if length < 2 || pos + length > data.len() {
            return Err("a JPEG segment length does not fit the file".to_owned());
        }
        let segment = &data[pos + 2..pos + length];
        match marker {
            0xee => adobe = segment.starts_with(b"Adobe"),
            // SOF0..SOF15, minus DHT (C4), JPG (C8) and DAC (CC).
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                if segment.len() < 6 {
                    return Err("the JPEG frame header is truncated".to_owned());
                }
                let height = u32::from(u16::from_be_bytes([segment[1], segment[2]]));
                let width = u32::from(u16::from_be_bytes([segment[3], segment[4]]));
                let components = segment[5];
                if width == 0 || height == 0 {
                    return Err("the JPEG frame header has a zero side".to_owned());
                }
                return Ok(JpegHeader {
                    width,
                    height,
                    components,
                    adobe,
                });
            }
            _ => {}
        }
        pos += length;
    }
    Err("the JPEG has no frame header".to_owned())
}

/// A PNG is decoded to plain 8-bit samples and re-compressed as `FlateDecode`, which is
/// what a PDF image XObject holds. Alpha becomes a separate `/SMask` image.
fn decode_png(image: &ImageMark) -> Result<DecodedImage, marks::MarksError> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(image.data.as_slice()));
    // Palettes expand to RGB(A) and 16-bit samples drop to 8-bit, so what comes out is
    // always the 8-bit samples a PDF image XObject wants.
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|err| invalid_image(image.id, format!("png header: {err}")))?;

    let (width, height) = {
        let info = reader.info();
        (info.width, info.height)
    };
    if width == 0 || height == 0 {
        return Err(invalid_image(
            image.id,
            "the png has a zero side".to_owned(),
        ));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_IMAGE_PIXELS {
        return Err(invalid_image(
            image.id,
            format!("the png is {pixels} pixels, over the {MAX_IMAGE_PIXELS} limit"),
        ));
    }

    let mut buffer = vec![0_u8; reader.output_buffer_size()];
    let frame = reader
        .next_frame(&mut buffer)
        .map_err(|err| invalid_image(image.id, format!("png pixels: {err}")))?;
    if frame.bit_depth != png::BitDepth::Eight {
        return Err(invalid_image(
            image.id,
            format!("the png samples are {:?}", frame.bit_depth),
        ));
    }
    let samples = buffer.get(..frame.buffer_size()).ok_or_else(|| {
        invalid_image(
            image.id,
            "the png frame is shorter than its buffer".to_owned(),
        )
    })?;

    let (rgb, alpha) = match frame.color_type {
        png::ColorType::Rgb => (samples.to_vec(), None),
        png::ColorType::Rgba => {
            let mut rgb = Vec::with_capacity(samples.len() / 4 * 3);
            let mut alpha = Vec::with_capacity(samples.len() / 4);
            for pixel in samples.chunks_exact(4) {
                rgb.extend_from_slice(&pixel[..3]);
                alpha.push(pixel[3]);
            }
            (rgb, Some(alpha))
        }
        png::ColorType::Grayscale => {
            let mut rgb = Vec::with_capacity(samples.len() * 3);
            for &gray in samples {
                rgb.extend_from_slice(&[gray, gray, gray]);
            }
            (rgb, None)
        }
        png::ColorType::GrayscaleAlpha => {
            let mut rgb = Vec::with_capacity(samples.len() / 2 * 3);
            let mut alpha = Vec::with_capacity(samples.len() / 2);
            for pixel in samples.chunks_exact(2) {
                rgb.extend_from_slice(&[pixel[0], pixel[0], pixel[0]]);
                alpha.push(pixel[1]);
            }
            (rgb, Some(alpha))
        }
        png::ColorType::Indexed => {
            return Err(invalid_image(
                image.id,
                "the png palette survived expansion".to_owned(),
            ));
        }
    };

    Ok(DecodedImage {
        width,
        height,
        color_space: b"DeviceRGB",
        filter: b"FlateDecode",
        data: zlib_stored(&rgb),
        alpha: alpha.map(|samples| zlib_stored(&samples)),
        invert_cmyk: false,
    })
}

/// The image XObject: the samples under their filter, with the `/SMask` that carries
/// transparency when the PNG had an alpha channel.
pub(crate) fn build_image_xobject(decoded: &DecodedImage, smask: Option<ObjectId>) -> Object {
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"XObject".to_vec()));
    dict.set("Subtype", Object::Name(b"Image".to_vec()));
    dict.set("Width", Object::Integer(i64::from(decoded.width)));
    dict.set("Height", Object::Integer(i64::from(decoded.height)));
    dict.set("ColorSpace", Object::Name(decoded.color_space.to_vec()));
    dict.set("BitsPerComponent", Object::Integer(8));
    dict.set("Filter", Object::Name(decoded.filter.to_vec()));
    if decoded.invert_cmyk {
        // Adobe writes CMYK JPEGs inverted; the image dictionary has to undo that.
        dict.set(
            "Decode",
            Object::Array(
                [1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0]
                    .into_iter()
                    .map(Object::Real)
                    .collect(),
            ),
        );
    }
    if let Some(mask_id) = smask {
        dict.set("SMask", Object::Reference(mask_id));
    }
    dict.set("Length", Object::Integer(decoded.data.len() as i64));

    Object::Stream(Stream::new(dict, decoded.data.clone()))
}

/// The `/SMask` image: one 8-bit grey sample per pixel, 0 fully transparent.
pub(crate) fn build_alpha_xobject(decoded: &DecodedImage, alpha: Vec<u8>) -> Object {
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"XObject".to_vec()));
    dict.set("Subtype", Object::Name(b"Image".to_vec()));
    dict.set("Width", Object::Integer(i64::from(decoded.width)));
    dict.set("Height", Object::Integer(i64::from(decoded.height)));
    dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
    dict.set("BitsPerComponent", Object::Integer(8));
    dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    dict.set("Length", Object::Integer(alpha.len() as i64));

    Object::Stream(Stream::new(dict, alpha))
}

/// Wraps `data` in a zlib stream of stored (uncompressed) deflate blocks.
///
/// PDF's `FlateDecode` wants zlib, and this module carries no compression crate of its
/// own: stored blocks are valid zlib that every reader inflates. Swapping in a real
/// compressor later changes nothing outside this function.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 65_535 * 5 + 16);
    out.push(0x78); // deflate, 32 KiB window
    out.push(0x01); // no preset dictionary, check bits consistent with 0x78
    if data.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
    } else {
        let mut chunks = data.chunks(65_535).peekable();
        while let Some(chunk) = chunks.next() {
            let last = chunks.peek().is_none();
            out.push(u8::from(last));
            let length = chunk.len() as u16;
            out.extend_from_slice(&length.to_le_bytes());
            out.extend_from_slice(&(!length).to_le_bytes());
            out.extend_from_slice(chunk);
        }
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

/// The zlib Adler-32 checksum of `data`.
fn adler32(data: &[u8]) -> u32 {
    const MODULUS: u32 = 65_521;
    const CHUNK: usize = 5_552; // largest n with 255n(n+1)/2 + (n+1) < 2^32 - 1

    let mut low: u32 = 1;
    let mut high: u32 = 0;
    for chunk in data.chunks(CHUNK) {
        for &byte in chunk {
            low += u32::from(byte);
            high += low;
        }
        low %= MODULUS;
        high %= MODULUS;
    }
    (high << 16) | low
}

/// A typed "these bytes are not a usable image" error.
fn invalid_image(id: MarkId, detail: String) -> marks::MarksError {
    marks::MarksError::InvalidImage { id, detail }
}

fn color_for_kind(kind: NoteKind) -> [f64; 3] {
    match kind {
        NoteKind::Note => KIND_COLOR_NOTE,
        NoteKind::Highlight => KIND_COLOR_HIGHLIGHT,
        NoteKind::Question => KIND_COLOR_QUESTION,
    }
}

fn build_annotation_dict(note: &Note, page_id: ObjectId, geom: AnnotationGeometry) -> Dictionary {
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"Annot".to_vec()));
    dict.set("P", Object::Reference(page_id));
    dict.set("Rect", rect_to_pdf_array(geom.rect));

    let contents = if note.body.is_empty() {
        note.anchor.word_text.as_str()
    } else {
        note.body.as_str()
    };
    dict.set("Contents", encode_pdf_text(contents));
    dict.set("T", encode_pdf_text(&format_title(note)));

    let rgb = color_for_kind(note.kind);
    dict.set(
        "C",
        Object::Array(vec![
            Object::Real(rgb[0]),
            Object::Real(rgb[1]),
            Object::Real(rgb[2]),
        ]),
    );
    dict.set("F", Object::Integer(ANNOT_FLAG_PRINT));

    if note.updated_at > 0 {
        dict.set("M", encode_pdf_text(&format_pdf_date(note.updated_at)));
    }

    match note.kind {
        NoteKind::Note | NoteKind::Question => {
            dict.set("Subtype", Object::Name(b"Text".to_vec()));
            dict.set("Name", Object::Name(b"Comment".to_vec()));
            dict.set("Open", Object::Boolean(false));
        }
        NoteKind::Highlight => {
            dict.set("Subtype", Object::Name(b"Highlight".to_vec()));
            dict.set(
                "QuadPoints",
                Object::Array(geom.quad_points.into_iter().map(Object::Real).collect()),
            );
        }
    }

    dict
}

fn format_title(note: &Note) -> String {
    match note.tag.as_deref() {
        Some(tag) if !tag.is_empty() => format!("{} \u{00B7} {tag}", note.kind.as_str()),
        _ => note.kind.as_str().to_owned(),
    }
}

fn rect_to_pdf_array(rect: [f64; 4]) -> Object {
    Object::Array(rect.into_iter().map(Object::Real).collect())
}

/// Encodes text as a printable ASCII literal string when safe, or UTF-16BE
/// with a `FE FF` BOM otherwise (preserving Arabic and non-ASCII characters).
fn encode_pdf_text(text: &str) -> Object {
    let is_safe_ascii = text
        .bytes()
        .all(|b| (0x20..=0x7E).contains(&b) || matches!(b, b'\n' | b'\r' | b'\t'));
    if is_safe_ascii {
        Object::String(text.as_bytes().to_vec(), StringFormat::Literal)
    } else {
        let mut bytes = Vec::with_capacity(2 + text.len() * 2);
        bytes.extend_from_slice(&[0xFE, 0xFF]);
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        Object::String(bytes, StringFormat::Hexadecimal)
    }
}

/// Converts Unix seconds UTC into PDF date format `D:YYYYMMDDHHmmSSZ`.
fn format_pdf_date(unix_secs: i64) -> String {
    let secs = unix_secs.max(0);
    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);

    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's civil_from_days (proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };

    format!("D:{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}Z")
}

fn bbox_to_f64(bbox: &BBox) -> Result<[f64; 4], ExportError> {
    let coords = [
        f64::from(bbox.x0),
        f64::from(bbox.y0),
        f64::from(bbox.x1),
        f64::from(bbox.y1),
    ];
    if coords.iter().any(|v| !v.is_finite()) {
        return Err(ExportError::Write(
            "annotation bbox contains a non-finite coordinate".to_owned(),
        ));
    }
    Ok(coords)
}

fn ensure_min_rect(coords: [f64; 4]) -> [f64; 4] {
    let mut x0 = coords[0].min(coords[2]);
    let mut y0 = coords[1].min(coords[3]);
    let mut x1 = coords[0].max(coords[2]);
    let mut y1 = coords[1].max(coords[3]);

    if x1 - x0 < MIN_RECT_SIDE {
        let mid = (x0 + x1) * 0.5;
        x0 = mid - MIN_RECT_SIDE * 0.5;
        x1 = mid + MIN_RECT_SIDE * 0.5;
    }
    if y1 - y0 < MIN_RECT_SIDE {
        let mid = (y0 + y1) * 0.5;
        y0 = mid - MIN_RECT_SIDE * 0.5;
        y1 = mid + MIN_RECT_SIDE * 0.5;
    }

    [x0, y0, x1, y1]
}

fn displayed_to_unrotated_point(x_d: f64, y_d: f64, geom: PageGeometry) -> (f64, f64) {
    let h_d = match geom.rotation {
        90 | 270 => geom.w_u,
        _ => geom.h_u,
    };
    let (rx, ry) = match geom.rotation {
        0 => (x_d, y_d),
        90 => (h_d - y_d, x_d),
        180 => (geom.w_u - x_d, geom.h_u - y_d),
        270 => (y_d, geom.h_u - x_d),
        _ => (x_d, y_d),
    };
    (geom.box_x0 + rx, geom.box_y0 + ry)
}

fn build_annotation_geometry(
    bbox: &BBox,
    geom: PageGeometry,
) -> Result<AnnotationGeometry, ExportError> {
    let [dx0, dy0, dx1, dy1] = ensure_min_rect(bbox_to_f64(bbox)?);

    // PDF QuadPoints order: top-left, top-right, bottom-left, bottom-right.
    let tl = displayed_to_unrotated_point(dx0, dy1, geom);
    let tr = displayed_to_unrotated_point(dx1, dy1, geom);
    let bl = displayed_to_unrotated_point(dx0, dy0, geom);
    let br = displayed_to_unrotated_point(dx1, dy0, geom);

    let xs = [tl.0, tr.0, bl.0, br.0];
    let ys = [tl.1, tr.1, bl.1, br.1];

    let x0 = xs.into_iter().fold(f64::INFINITY, f64::min);
    let x1 = xs.into_iter().fold(f64::NEG_INFINITY, f64::max);
    let y0 = ys.into_iter().fold(f64::INFINITY, f64::min);
    let y1 = ys.into_iter().fold(f64::NEG_INFINITY, f64::max);

    Ok(AnnotationGeometry {
        rect: [x0, y0, x1, y1],
        quad_points: [tl.0, tl.1, tr.0, tr.1, bl.0, bl.1, br.0, br.1],
    })
}

fn resolve_object<'a>(doc: &'a Document, obj: &'a Object) -> Result<&'a Object, ExportError> {
    let mut current = obj;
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
        "indirect object reference chain exceeded depth limit".to_owned(),
    ))
}

fn obj_as_f64(obj: &Object) -> Option<f64> {
    match obj {
        Object::Real(v) => Some(*v),
        Object::Integer(v) => Some(*v as f64),
        _ => None,
    }
}

fn parse_pdf_box(doc: &Document, obj: &Object, label: &str) -> Result<[f64; 4], ExportError> {
    let arr = match resolve_object(doc, obj)? {
        Object::Array(items) => items,
        other => {
            return Err(ExportError::Parse(format!(
                "{label} is not an array: {other:?}"
            )));
        }
    };
    if arr.len() != 4 {
        return Err(ExportError::Parse(format!(
            "{label} must have 4 elements, found {}",
            arr.len()
        )));
    }
    let mut vals = [0.0; 4];
    for (slot, item) in vals.iter_mut().zip(arr.iter()) {
        let resolved = resolve_object(doc, item)?;
        let num = obj_as_f64(resolved).ok_or_else(|| {
            ExportError::Parse(format!("{label} element is not numeric: {resolved:?}"))
        })?;
        if !num.is_finite() {
            return Err(ExportError::Parse(format!(
                "{label} contains non-finite coordinate"
            )));
        }
        *slot = num;
    }
    Ok([
        vals[0].min(vals[2]),
        vals[1].min(vals[3]),
        vals[0].max(vals[2]),
        vals[1].max(vals[3]),
    ])
}

fn resolve_page_geometry(
    doc: &Document,
    page_id: ObjectId,
    page_index: usize,
) -> Result<PageGeometry, ExportError> {
    let mut crop_box: Option<[f64; 4]> = None;
    let mut media_box: Option<[f64; 4]> = None;
    let mut rotation: Option<i64> = None;

    let mut current_id = Some(page_id);
    let mut visited = HashSet::new();

    for _ in 0..MAX_PARENT_DEPTH {
        let Some(id) = current_id else {
            break;
        };
        if !visited.insert(id) {
            return Err(ExportError::Parse(format!(
                "cycle in /Pages tree on page {page_index}"
            )));
        }
        let dict = doc
            .get_dictionary(id)
            .map_err(|e| ExportError::Parse(e.to_string()))?;

        if crop_box.is_none() {
            if let Ok(obj) = dict.get(b"CropBox") {
                crop_box = Some(parse_pdf_box(doc, obj, "/CropBox")?);
            }
        }
        if media_box.is_none() {
            if let Ok(obj) = dict.get(b"MediaBox") {
                media_box = Some(parse_pdf_box(doc, obj, "/MediaBox")?);
            }
        }
        if rotation.is_none() {
            if let Ok(obj) = dict.get(b"Rotate") {
                let resolved = resolve_object(doc, obj)?;
                let raw = match resolved {
                    Object::Integer(v) => *v,
                    Object::Real(v) => v.round() as i64,
                    other => {
                        return Err(ExportError::Parse(format!(
                            "/Rotate on page {page_index} is not numeric: {other:?}"
                        )));
                    }
                };
                rotation = Some(raw);
            }
        }

        if crop_box.is_some() && media_box.is_some() && rotation.is_some() {
            break;
        }

        current_id = match dict.get(b"Parent") {
            Ok(Object::Reference(parent_id)) => Some(*parent_id),
            _ => None,
        };
    }

    let eff_box = crop_box.or(media_box).ok_or_else(|| {
        ExportError::Parse(format!("page {page_index} is missing /MediaBox"))
    })?;
    let w_u = eff_box[2] - eff_box[0];
    let h_u = eff_box[3] - eff_box[1];
    if w_u <= 0.0 || h_u <= 0.0 {
        return Err(ExportError::Parse(format!(
            "page {page_index} has degenerate page box"
        )));
    }

    let norm_rot = ((rotation.unwrap_or(0) % 360) + 360) % 360;
    if !matches!(norm_rot, 0 | 90 | 180 | 270) {
        return Err(ExportError::Parse(format!(
            "page {page_index} has unsupported /Rotate value {norm_rot}"
        )));
    }

    Ok(PageGeometry {
        box_x0: eff_box[0],
        box_y0: eff_box[1],
        w_u,
        h_u,
        rotation: norm_rot,
    })
}

fn validate_page_annots_shape(
    doc: &Document,
    page_id: ObjectId,
    page_index: usize,
) -> Result<(), ExportError> {
    let page_dict = doc
        .get_dictionary(page_id)
        .map_err(|e| ExportError::Parse(e.to_string()))?;
    if !page_dict.has(b"Annots") {
        return Ok(());
    }
    let annots_obj = page_dict
        .get(b"Annots")
        .map_err(|e| ExportError::Parse(e.to_string()))?;
    match annots_obj {
        Object::Array(_) => Ok(()),
        Object::Reference(ref_id) => match doc
            .get_object(*ref_id)
            .map_err(|e| ExportError::Parse(e.to_string()))?
        {
            Object::Array(_) => Ok(()),
            other => Err(ExportError::Parse(format!(
                "indirect /Annots on page {page_index} is not an array: {other:?}"
            ))),
        },
        other => Err(ExportError::Parse(format!(
            "/Annots on page {page_index} is not an array or reference: {other:?}"
        ))),
    }
}

fn append_annotation(
    doc: &mut Document,
    page_id: ObjectId,
    annot_id: ObjectId,
    page_index: usize,
) -> Result<(), ExportError> {
    let existing = {
        let page_dict = doc
            .get_dictionary(page_id)
            .map_err(|e| ExportError::Parse(e.to_string()))?;
        if !page_dict.has(b"Annots") {
            None
        } else {
            match page_dict
                .get(b"Annots")
                .map_err(|e| ExportError::Parse(e.to_string()))?
            {
                Object::Reference(ref_id) => Some(Some(*ref_id)),
                Object::Array(_) => Some(None),
                other => {
                    return Err(ExportError::Parse(format!(
                        "/Annots on page {page_index} is not an array or reference: {other:?}"
                    )));
                }
            }
        }
    };

    match existing {
        None => {
            let page_dict = doc
                .get_dictionary_mut(page_id)
                .map_err(|e| ExportError::Parse(e.to_string()))?;
            page_dict.set("Annots", Object::Array(vec![Object::Reference(annot_id)]));
        }
        Some(None) => {
            let page_dict = doc
                .get_dictionary_mut(page_id)
                .map_err(|e| ExportError::Parse(e.to_string()))?;
            match page_dict
                .get_mut(b"Annots")
                .map_err(|e| ExportError::Parse(e.to_string()))?
            {
                Object::Array(arr) => arr.push(Object::Reference(annot_id)),
                other => {
                    return Err(ExportError::Parse(format!(
                        "/Annots on page {page_index} is not an array: {other:?}"
                    )));
                }
            }
        }
        Some(Some(annots_ref_id)) => {
            // Mutate the referenced array in place so the page continues pointing
            // to the exact same object ID holding old and new annotations together.
            match doc
                .get_object_mut(annots_ref_id)
                .map_err(|e| ExportError::Parse(e.to_string()))?
            {
                Object::Array(arr) => arr.push(Object::Reference(annot_id)),
                other => {
                    return Err(ExportError::Parse(format!(
                        "indirect /Annots on page {page_index} is not an array: {other:?}"
                    )));
                }
            }
        }
    }

    Ok(())
}

pub(crate) fn paths_refer_to_same_file(input: &Path, output: &Path) -> bool {
    if paths_equal(input, output) {
        return true;
    }
    match (resolve_path(input), resolve_path(output)) {
        (Some(a), Some(b)) => paths_equal(&a, &b),
        _ => false,
    }
}

fn resolve_path(path: &Path) -> Option<PathBuf> {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return Some(canon);
    }
    let file_name = path.file_name()?;
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let canon_parent = std::fs::canonicalize(parent).ok()?;
    Some(canon_parent.join(file_name))
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::marks::DEFAULT_COVER_COLOR;
    use crate::model::{Anchor, NoteId, PdfPoint};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Result<Self, std::io::Error> {
            let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "pdf_annotator_export_test_{}_{}_{}",
                label,
                std::process::id(),
                n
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

    #[derive(Clone, Copy)]
    struct PageSpec {
        media_box: [f64; 4],
        rotate: Option<i64>,
    }

    fn build_pdf_with_pages(
        path: &Path,
        specs: &[PageSpec],
    ) -> Result<Vec<ObjectId>, Box<dyn std::error::Error>> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut page_ids = Vec::with_capacity(specs.len());

        for spec in specs {
            let mut page = Dictionary::new();
            page.set("Type", Object::Name(b"Page".to_vec()));
            page.set("Parent", Object::Reference(pages_id));
            page.set(
                "MediaBox",
                Object::Array(spec.media_box.into_iter().map(Object::Real).collect()),
            );
            if let Some(rot) = spec.rotate {
                page.set("Rotate", Object::Integer(rot));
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
        doc.trailer.set("Root", catalog_id);

        doc.save(path)?;
        Ok(page_ids)
    }

    fn build_two_page_pdf(path: &Path) -> Result<Vec<ObjectId>, Box<dyn std::error::Error>> {
        build_pdf_with_pages(
            path,
            &[
                PageSpec {
                    media_box: [0.0, 0.0, 612.0, 792.0],
                    rotate: None,
                },
                PageSpec {
                    media_box: [0.0, 0.0, 612.0, 792.0],
                    rotate: None,
                },
            ],
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn make_note(
        id: NoteId,
        kind: NoteKind,
        tag: Option<&str>,
        body: &str,
        page_index: usize,
        word_text: &str,
        bbox: BBox,
        updated_at: i64,
    ) -> Note {
        Note {
            id,
            kind,
            tag: tag.map(str::to_owned),
            body: body.to_owned(),
            anchor: Anchor {
                file_hash: "0".repeat(64),
                page_index,
                word_index: 0,
                line_index: 0,
                bbox,
                word_text: word_text.to_owned(),
                context_before: String::new(),
                context_after: String::new(),
            },
            created_at: updated_at,
            updated_at,
        }
    }

    fn page_annots(
        doc: &Document,
        page_index: usize,
    ) -> Result<Vec<Dictionary>, Box<dyn std::error::Error>> {
        let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let page_id = page_ids[page_index];
        let page_dict = doc.get_dictionary(page_id)?;
        let annots_obj = page_dict.get(b"Annots")?;
        let arr = match resolve_object(doc, annots_obj)? {
            Object::Array(a) => a,
            other => return Err(format!("expected /Annots array, got {other:?}").into()),
        };
        let mut out = Vec::with_capacity(arr.len());
        for entry in arr {
            match resolve_object(doc, entry)? {
                Object::Dictionary(d) => out.push(d.clone()),
                other => return Err(format!("expected annot dict, got {other:?}").into()),
            }
        }
        Ok(out)
    }

    fn decode_pdf_text(obj: &Object) -> Result<String, Box<dyn std::error::Error>> {
        let bytes = match obj {
            Object::String(bytes, _) => bytes,
            other => return Err(format!("expected PDF string, got {other:?}").into()),
        };
        if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
            if rest.len() % 2 != 0 {
                return Err("odd UTF-16BE byte length".into());
            }
            let units: Vec<u16> = rest
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            Ok(String::from_utf16(&units)?)
        } else {
            Ok(String::from_utf8(bytes.clone())?)
        }
    }

    fn decode_f64_array(obj: &Object) -> Result<Vec<f64>, Box<dyn std::error::Error>> {
        let arr = match obj {
            Object::Array(a) => a,
            other => return Err(format!("expected array, got {other:?}").into()),
        };
        arr.iter()
            .map(|item| {
                obj_as_f64(item).ok_or_else(|| format!("non-numeric item: {item:?}").into())
            })
            .collect()
    }

    fn assert_close(actual: &[f64], expected: &[f64], tol: f64) {
        assert_eq!(actual.len(), expected.len(), "slice length mismatch");
        for (a, e) in actual.iter().zip(expected.iter()) {
            assert!(
                (a - e).abs() <= tol,
                "expected {expected:?}, got {actual:?} (diff {} > {tol})",
                (a - e).abs()
            );
        }
    }

    #[test]
    fn two_pages_one_note_each() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("two_pages")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let notes = vec![
            make_note(
                1,
                NoteKind::Note,
                None,
                "First page note",
                0,
                "alpha",
                BBox { x0: 50.0, y0: 100.0, x1: 120.0, y1: 118.0 },
                1_700_000_000,
            ),
            make_note(
                2,
                NoteKind::Question,
                Some("midterm"),
                "Check this proof",
                1,
                "theorem",
                BBox { x0: 72.0, y0: 500.0, x1: 160.0, y1: 520.0 },
                1_700_000_100,
            ),
        ];

        let report = export_annotated_pdf(&input, &output, &notes)?;
        assert_eq!(
            report,
            ExportReport {
                annotations_written: 2,
                pages_touched: 2,
                strokes_written: 0,
                boxes_written: 0,
                skipped_notes: 0,
                skipped_strokes: 0,
                skipped_boxes: 0,
            skipped_rects: 0,
            skipped_images: 0,
            }
        );

        let doc = Document::load(&output)?;
        for (idx, note) in notes.iter().enumerate() {
            let annots = page_annots(&doc, idx)?;
            assert_eq!(annots.len(), 1);
            let a = &annots[0];
            assert_eq!(a.get(b"Subtype")?, &Object::Name(b"Text".to_vec()));
            assert_eq!(a.get(b"Name")?, &Object::Name(b"Comment".to_vec()));
            assert_eq!(a.get(b"Open")?, &Object::Boolean(false));
            assert_eq!(a.get(b"F")?, &Object::Integer(ANNOT_FLAG_PRINT));
            assert_eq!(decode_pdf_text(a.get(b"Contents")?)?, note.body);
            let rect = decode_f64_array(a.get(b"Rect")?)?;
            assert_close(
                &rect,
                &[
                    f64::from(note.anchor.bbox.x0),
                    f64::from(note.anchor.bbox.y0),
                    f64::from(note.anchor.bbox.x1),
                    f64::from(note.anchor.bbox.y1),
                ],
                1e-3,
            );
        }

        Ok(())
    }

    #[test]
    fn arabic_contents_and_tag_round_trip() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("arabic")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let arabic_body = "هذه ملاحظة مهمة عن المحاضرة الأولى — راجع التعريف!";
        let arabic_word = "المحاضرة";
        let arabic_tag = "امتحان";
        let notes = vec![
            make_note(
                1,
                NoteKind::Note,
                Some(arabic_tag),
                arabic_body,
                0,
                arabic_word,
                BBox { x0: 100.0, y0: 200.0, x1: 180.0, y1: 220.0 },
                1_700_000_000,
            ),
            make_note(
                2,
                NoteKind::Highlight,
                None,
                "",
                0,
                arabic_word,
                BBox { x0: 200.0, y0: 200.0, x1: 260.0, y1: 220.0 },
                1_700_000_000,
            ),
        ];

        export_annotated_pdf(&input, &output, &notes)?;
        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 2);

        assert_eq!(decode_pdf_text(annots[0].get(b"Contents")?)?, arabic_body);
        assert_eq!(
            decode_pdf_text(annots[0].get(b"T")?)?,
            format!("note \u{00B7} {arabic_tag}")
        );
        assert_eq!(decode_pdf_text(annots[1].get(b"Contents")?)?, arabic_word);

        Ok(())
    }

    #[test]
    fn highlight_uses_quadpoints_and_word_text_when_body_empty() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("highlight")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let notes = vec![make_note(
            1,
            NoteKind::Highlight,
            None,
            "",
            0,
            "eigenvalue",
            BBox { x0: 100.0, y0: 200.0, x1: 150.0, y1: 220.0 },
            0,
        )];

        export_annotated_pdf(&input, &output, &notes)?;
        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 1);
        let a = &annots[0];

        assert_eq!(a.get(b"Subtype")?, &Object::Name(b"Highlight".to_vec()));
        assert!(!a.has(b"Name"));
        assert!(!a.has(b"Open"));
        assert!(!a.has(b"M"));
        assert_eq!(decode_pdf_text(a.get(b"Contents")?)?, "eigenvalue");

        let quads = decode_f64_array(a.get(b"QuadPoints")?)?;
        assert_close(
            &quads,
            &[100.0, 220.0, 150.0, 220.0, 100.0, 200.0, 150.0, 200.0],
            1e-3,
        );

        let colour = decode_f64_array(a.get(b"C")?)?;
        assert_close(
            &colour,
            &[
                KIND_COLOR_HIGHLIGHT[0],
                KIND_COLOR_HIGHLIGHT[1],
                KIND_COLOR_HIGHLIGHT[2],
            ],
            1e-4,
        );

        Ok(())
    }

    #[test]
    fn preserves_existing_direct_annotation() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("existing_direct")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        let page_ids = build_two_page_pdf(&input)?;

        // Add an existing annotation directly in page 0's /Annots array.
        let mut doc = Document::load(&input)?;
        let mut existing = Dictionary::new();
        existing.set("Type", Object::Name(b"Annot".to_vec()));
        existing.set("Subtype", Object::Name(b"Text".to_vec()));
        existing.set(
            "Rect",
            Object::Array(vec![
                Object::Real(10.0),
                Object::Real(10.0),
                Object::Real(30.0),
                Object::Real(30.0),
            ]),
        );
        existing.set(
            "Contents",
            Object::String(b"Original note".to_vec(), StringFormat::Literal),
        );
        let existing_id = doc.add_object(existing);
        doc.get_dictionary_mut(page_ids[0])?
            .set("Annots", Object::Array(vec![Object::Reference(existing_id)]));
        doc.save(&input)?;

        let notes = vec![make_note(
            1,
            NoteKind::Note,
            None,
            "Appended note",
            0,
            "word",
            BBox { x0: 100.0, y0: 100.0, x1: 140.0, y1: 120.0 },
            1_700_000_000,
        )];

        export_annotated_pdf(&input, &output, &notes)?;
        let out_doc = Document::load(&output)?;
        let annots = page_annots(&out_doc, 0)?;
        assert_eq!(annots.len(), 2);
        assert_eq!(decode_pdf_text(annots[0].get(b"Contents")?)?, "Original note");
        assert_eq!(decode_pdf_text(annots[1].get(b"Contents")?)?, "Appended note");

        Ok(())
    }

    #[test]
    fn preserves_indirect_annots_object_id() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("existing_indirect")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        let page_ids = build_two_page_pdf(&input)?;

        let mut doc = Document::load(&input)?;
        let mut existing = Dictionary::new();
        existing.set("Type", Object::Name(b"Annot".to_vec()));
        existing.set("Subtype", Object::Name(b"Text".to_vec()));
        existing.set(
            "Rect",
            Object::Array(vec![
                Object::Real(12.0),
                Object::Real(12.0),
                Object::Real(28.0),
                Object::Real(28.0),
            ]),
        );
        existing.set(
            "Contents",
            Object::String(b"Pre-existing indirect".to_vec(), StringFormat::Literal),
        );
        let existing_id = doc.add_object(existing);
        let annots_array_id = doc.add_object(Object::Array(vec![Object::Reference(existing_id)]));
        doc.get_dictionary_mut(page_ids[0])?
            .set("Annots", Object::Reference(annots_array_id));
        doc.save(&input)?;

        let notes = vec![make_note(
            1,
            NoteKind::Note,
            None,
            "New note on indirect array",
            0,
            "item",
            BBox { x0: 80.0, y0: 90.0, x1: 120.0, y1: 110.0 },
            1_700_000_000,
        )];

        export_annotated_pdf(&input, &output, &notes)?;
        let out_doc = Document::load(&output)?;
        let out_page_id = *out_doc.get_pages().values().next().ok_or("missing page")?;
        let annots_ref = out_doc.get_dictionary(out_page_id)?.get(b"Annots")?;
        assert_eq!(
            annots_ref,
            &Object::Reference(annots_array_id),
            "page /Annots must keep pointing to the same indirect object ID"
        );

        let annots_arr = out_doc.get_object(annots_array_id)?.as_array()?;
        assert_eq!(annots_arr.len(), 2);

        let annots = page_annots(&out_doc, 0)?;
        assert_eq!(
            decode_pdf_text(annots[0].get(b"Contents")?)?,
            "Pre-existing indirect"
        );
        assert_eq!(
            decode_pdf_text(annots[1].get(b"Contents")?)?,
            "New note on indirect array"
        );

        Ok(())
    }

    #[test]
    fn rotated_pages_exact_rects() -> Result<(), Box<dyn std::error::Error>> {
        let cases: &[(i64, [f64; 4])] = &[
            (90, [392.0, 100.0, 412.0, 150.0]),
            (180, [462.0, 572.0, 512.0, 592.0]),
            (270, [200.0, 642.0, 220.0, 692.0]),
        ];

        let bbox = BBox {
            x0: 100.0,
            y0: 200.0,
            x1: 150.0,
            y1: 220.0,
        };

        for &(rot, expected_rect) in cases {
            let tmp = TempDir::new(&format!("rot_{rot}"))?;
            let input = tmp.path("in.pdf");
            let output = tmp.path("out.pdf");
            build_pdf_with_pages(
                &input,
                &[PageSpec {
                    media_box: [0.0, 0.0, 612.0, 792.0],
                    rotate: Some(rot),
                }],
            )?;

            let notes = vec![make_note(
                1,
                NoteKind::Note,
                None,
                "Rotated note",
                0,
                "rot",
                bbox,
                1_700_000_000,
            )];

            export_annotated_pdf(&input, &output, &notes)?;
            let doc = Document::load(&output)?;
            let annots = page_annots(&doc, 0)?;
            assert_eq!(annots.len(), 1);
            let rect = decode_f64_array(annots[0].get(b"Rect")?)?;
            assert_close(&rect, &expected_rect, 1e-3);

            // Round-trip Rotate 90 back to displayed coordinates to confirm exact match.
            if rot == 90 {
                let h_d = 612.0;
                let (x0, y0) = (rect[1], h_d - rect[2]);
                let (x1, y1) = (rect[3], h_d - rect[0]);
                assert_close(&[x0, y0, x1, y1], &[100.0, 200.0, 150.0, 220.0], 1e-3);
            }
        }

        Ok(())
    }

    #[test]
    fn rotated_page_with_nonzero_mediabox_origin() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("rot_offset")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf_with_pages(
            &input,
            &[PageSpec {
                media_box: [50.0, 100.0, 662.0, 892.0],
                rotate: Some(90),
            }],
        )?;

        let notes = vec![make_note(
            1,
            NoteKind::Note,
            None,
            "Offset box",
            0,
            "box",
            BBox { x0: 100.0, y0: 200.0, x1: 150.0, y1: 220.0 },
            1_700_000_000,
        )];

        export_annotated_pdf(&input, &output, &notes)?;
        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        let rect = decode_f64_array(annots[0].get(b"Rect")?)?;
        // Unrotated [392, 100, 412, 150] shifted by MediaBox origin (+50, +100).
        assert_close(&rect, &[442.0, 200.0, 462.0, 250.0], 1e-3);

        Ok(())
    }

    #[test]
    fn enforces_minimum_rect_area() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("min_rect")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let notes = vec![make_note(
            1,
            NoteKind::Note,
            None,
            "Tiny bbox",
            0,
            "|",
            BBox { x0: 100.0, y0: 200.0, x1: 100.1, y1: 200.0 },
            1_700_000_000,
        )];

        export_annotated_pdf(&input, &output, &notes)?;
        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        let rect = decode_f64_array(annots[0].get(b"Rect")?)?;
        let width = rect[2] - rect[0];
        let height = rect[3] - rect[1];
        assert!(width >= MIN_RECT_SIDE - 1e-3, "width {width} < {MIN_RECT_SIDE}");
        assert!(height >= MIN_RECT_SIDE - 1e-3, "height {height} < {MIN_RECT_SIDE}");
        assert!(width * height >= 1.0 - 1e-3);

        Ok(())
    }

    #[test]
    fn input_unchanged_and_same_path_rejected() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("same_path")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;
        let before_bytes = std::fs::read(&input)?;

        let notes = vec![make_note(
            1,
            NoteKind::Note,
            None,
            "Do not alter input",
            0,
            "safe",
            BBox { x0: 10.0, y0: 20.0, x1: 40.0, y1: 35.0 },
            1_700_000_000,
        )];

        let err = export_annotated_pdf(&input, &input, &notes);
        assert!(matches!(err, Err(ExportError::SamePath)));
        assert_eq!(std::fs::read(&input)?, before_bytes);

        export_annotated_pdf(&input, &output, &notes)?;
        assert_eq!(std::fs::read(&input)?, before_bytes);

        Ok(())
    }

    #[test]
    fn page_out_of_range_creates_no_output() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("oor")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("should_not_exist.pdf");
        build_two_page_pdf(&input)?;

        let notes = vec![make_note(
            1,
            NoteKind::Note,
            None,
            "Bad page",
            5,
            "ghost",
            BBox { x0: 10.0, y0: 20.0, x1: 40.0, y1: 35.0 },
            1_700_000_000,
        )];

        let err = export_annotated_pdf(&input, &output, &notes);
        assert!(matches!(err, Err(ExportError::PageOutOfRange(5))));
        assert!(!output.exists(), "no output file should be written on error");

        Ok(())
    }

    #[test]
    fn empty_notes_writes_valid_copy() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("empty")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let report = export_annotated_pdf(&input, &output, &[])?;
        assert_eq!(
            report,
            ExportReport {
                annotations_written: 0,
                pages_touched: 0,
                strokes_written: 0,
                boxes_written: 0,
                skipped_notes: 0,
                skipped_strokes: 0,
                skipped_boxes: 0,
            skipped_rects: 0,
            skipped_images: 0,
            }
        );

        let doc = Document::load(&output)?;
        assert_eq!(doc.get_pages().len(), 2);

        Ok(())
    }

    #[test]
    fn title_and_modification_date_fields() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("title_date")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let notes = vec![
            make_note(
                1,
                NoteKind::Question,
                Some("exam"),
                "Verify formula",
                0,
                "sum",
                BBox { x0: 20.0, y0: 40.0, x1: 80.0, y1: 55.0 },
                1_741_147_629, // 2025-03-05 04:07:09Z
            ),
            make_note(
                2,
                NoteKind::Note,
                None,
                "No date",
                0,
                "zero",
                BBox { x0: 20.0, y0: 80.0, x1: 80.0, y1: 95.0 },
                0,
            ),
        ];

        export_annotated_pdf(&input, &output, &notes)?;
        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 2);

        assert_eq!(
            decode_pdf_text(annots[0].get(b"T")?)?,
            "question \u{00B7} exam"
        );
        assert_eq!(decode_pdf_text(annots[0].get(b"M")?)?, "D:20250305040709Z");

        assert_eq!(decode_pdf_text(annots[1].get(b"T")?)?, "note");
        assert!(!annots[1].has(b"M"));

        Ok(())
    }

    #[test]
    fn pdf_date_known_values() {
        // Epoch itself.
        assert_eq!(format_pdf_date(0), "D:19700101000000Z");
        // Leap day 2028-02-29 12:34:56Z.
        assert_eq!(format_pdf_date(1_835_440_496), "D:20280229123456Z");
        // Single-digit month, day, hour, minute, second for zero-padding.
        assert_eq!(format_pdf_date(1_741_147_629), "D:20250305040709Z");
    }

    #[test]
    fn real_handout_export_if_configured() -> Result<(), Box<dyn std::error::Error>> {
        let Ok(path_str) = std::env::var("PDF_TEXT_TEST_FILE") else {
            eprintln!("skipping real_handout_export_if_configured: PDF_TEXT_TEST_FILE is not set");
            return Ok(());
        };
        let input = PathBuf::from(path_str);
        let tmp = TempDir::new("real_handout")?;
        let output = tmp.path("handout_annotated.pdf");

        let before_doc = Document::load(&input)?;
        let before_count = page_annots(&before_doc, 0).map(|a| a.len()).unwrap_or(0);

        let notes = vec![make_note(
            1,
            NoteKind::Note,
            Some("check"),
            "Sample export verification note",
            0,
            "lecture",
            BBox { x0: 72.0, y0: 700.0, x1: 140.0, y1: 716.0 },
            1_741_147_629,
        )];

        let report = export_annotated_pdf(&input, &output, &notes)?;
        assert_eq!(
            report,
            ExportReport {
                annotations_written: 1,
                pages_touched: 1,
                strokes_written: 0,
                boxes_written: 0,
                skipped_notes: 0,
                skipped_strokes: 0,
                skipped_boxes: 0,
            skipped_rects: 0,
            skipped_images: 0,
            }
        );

        let after_doc = Document::load(&output)?;
        let after_annots = page_annots(&after_doc, 0)?;
        assert_eq!(after_annots.len(), before_count + 1);

        Ok(())
    }

    fn make_stroke(
        page_index: usize,
        points: &[(f32, f32)],
        color: [u8; 3],
        width: f32,
        updated_at: i64,
    ) -> InkStroke {
        InkStroke {
            id: 1,
            page_index,
            points: points
                .iter()
                .map(|&(x, y)| PdfPoint { x, y })
                .collect(),
            color,
            width,
            kind: crate::marks::StrokeKind::Pen,
            alpha: 1.0,
            created_at: updated_at,
            updated_at,
        }
    }

    fn make_text_box(
        page_index: usize,
        bbox: BBox,
        text: &str,
        color: [u8; 3],
        font_size: f32,
        updated_at: i64,
    ) -> TextBox {
        TextBox {
            id: 2,
            page_index,
            bbox,
            text: text.to_owned(),
            color,
            font_size,
            created_at: updated_at,
            updated_at,
        }
    }

    /// The `/AP /N` form XObject of `annot`: its dictionary and its decoded content.
    fn appearance_stream(
        doc: &Document,
        annot: &Dictionary,
    ) -> Result<(Dictionary, String), Box<dyn std::error::Error>> {
        let ap = match annot.get(b"AP")? {
            Object::Dictionary(dict) => dict,
            other => return Err(format!("/AP is not a dictionary: {other:?}").into()),
        };
        let stream = match resolve_object(doc, ap.get(b"N")?)? {
            Object::Stream(stream) => stream,
            other => return Err(format!("/AP /N is not a stream: {other:?}").into()),
        };
        Ok((
            stream.dict.clone(),
            String::from_utf8(stream.content.clone())?,
        ))
    }

    fn apply_matrix(matrix: &[f64], x: f64, y: f64) -> (f64, f64) {
        (
            matrix[0] * x + matrix[2] * y + matrix[4],
            matrix[1] * x + matrix[3] * y + matrix[5],
        )
    }

    #[test]
    fn a_translucent_stroke_carries_its_opacity_into_the_pdf()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("alpha")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let mut highlighter = make_stroke(
            0,
            &[(100.0, 200.0), (140.0, 210.0)],
            [0xff, 0xeb, 0x00],
            14.0,
            1_700_000_000,
        );
        highlighter.kind = crate::marks::StrokeKind::Highlighter;
        highlighter.alpha = 0.4;

        let strokes = vec![highlighter];
        export_annotated_pdf_with_marks(&input, &output, &[], &strokes, &[])?;

        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 1);
        let (dict, content) = appearance_stream(&doc, &annots[0])?;

        // The stream sets the graphics state before it draws, and the resources carry
        // the state it names.
        assert!(content.starts_with("/GS0 gs\n"), "content was {content:?}");
        assert!(content.contains("14 w"), "content was {content:?}");

        let resources = match dict.get(b"Resources")? {
            Object::Dictionary(resources) => resources,
            other => return Err(format!("/Resources is not a dictionary: {other:?}").into()),
        };
        let states = match resources.get(b"ExtGState")? {
            Object::Dictionary(states) => states,
            other => return Err(format!("/ExtGState is not a dictionary: {other:?}").into()),
        };
        let state = match states.get(b"GS0")? {
            Object::Dictionary(state) => state,
            other => return Err(format!("/GS0 is not a dictionary: {other:?}").into()),
        };
        assert_eq!(state.get(b"Type")?, &Object::Name(b"ExtGState".to_vec()));
        let ca = obj_as_f64(state.get(b"ca")?)
            .ok_or("/ca is not a number")?;
        let capital_ca = obj_as_f64(state.get(b"CA")?)
            .ok_or("/CA is not a number")?;
        assert_close(&[ca], &[0.4], 1e-6);
        assert_close(&[capital_ca], &[0.4], 1e-6);
        Ok(())
    }

    #[test]
    fn ink_and_text_box_become_annotations_with_appearance_streams()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("marks")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;
        let before_bytes = std::fs::read(&input)?;

        let strokes = vec![make_stroke(
            0,
            &[(100.0, 200.0), (120.0, 230.0), (140.0, 210.0)],
            [0x1a, 0x2b, 0x3c],
            2.5,
            1_700_000_000,
        )];
        let boxes = vec![make_text_box(
            1,
            BBox {
                x0: 100.0,
                y0: 200.0,
                x1: 220.0,
                y1: 260.0,
            },
            "Beta blockers reduce mortality",
            [0, 0, 0],
            11.0,
            1_700_000_100,
        )];

        let report = export_annotated_pdf_with_marks(&input, &output, &[], &strokes, &boxes)?;
        assert_eq!(
            report,
            ExportReport {
                annotations_written: 2,
                pages_touched: 2,
                strokes_written: 1,
                boxes_written: 1,
                skipped_notes: 0,
                skipped_strokes: 0,
                skipped_boxes: 0,
            skipped_rects: 0,
            skipped_images: 0,
            }
        );

        // The input file is untouched and the output is a different, larger document.
        assert_eq!(std::fs::read(&input)?, before_bytes);
        assert_ne!(std::fs::read(&output)?, before_bytes);

        let doc = Document::load(&output)?;

        // Page 0: one ink annotation whose appearance strokes the polyline.
        let page_zero = page_annots(&doc, 0)?;
        assert_eq!(page_zero.len(), 1);
        let ink = &page_zero[0];
        assert_eq!(ink.get(b"Subtype")?, &Object::Name(b"Ink".to_vec()));
        assert_eq!(ink.get(b"F")?, &Object::Integer(ANNOT_FLAG_PRINT));
        assert_eq!(decode_pdf_text(ink.get(b"M")?)?, "D:20231114221320Z");
        // Half the width plus half a point of slack around the drawn points.
        assert_close(
            &decode_f64_array(ink.get(b"Rect")?)?,
            &[98.25, 198.25, 141.75, 231.75],
            1e-3,
        );
        assert_close(
            &decode_f64_array(ink.get(b"C")?)?,
            &[26.0 / 255.0, 43.0 / 255.0, 60.0 / 255.0],
            1e-4,
        );
        let ink_list = match ink.get(b"InkList")? {
            Object::Array(paths) => paths,
            other => return Err(format!("InkList is not an array: {other:?}").into()),
        };
        assert_eq!(ink_list.len(), 1, "one stroke, one path");
        assert_close(
            &decode_f64_array(&ink_list[0])?,
            &[100.0, 200.0, 120.0, 230.0, 140.0, 210.0],
            1e-4,
        );

        let (ink_ap_dict, ink_ap) = appearance_stream(&doc, ink)?;
        assert_eq!(ink_ap_dict.get(b"Type")?, &Object::Name(b"XObject".to_vec()));
        assert_eq!(ink_ap_dict.get(b"Subtype")?, &Object::Name(b"Form".to_vec()));
        assert_close(
            &decode_f64_array(ink_ap_dict.get(b"BBox")?)?,
            &[98.25, 198.25, 141.75, 231.75],
            1e-4,
        );
        assert_close(
            &decode_f64_array(ink_ap_dict.get(b"Matrix")?)?,
            &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            1e-9,
        );
        assert_eq!(
            ink_ap,
            "q\n0.102 0.1686 0.2353 RG\n2.5 w\n1 J\n1 j\n100 200 m\n120 230 l\n140 210 l\nS\nQ\n"
        );

        // Page 1: one free-text annotation whose appearance draws the wrapped text.
        let page_one = page_annots(&doc, 1)?;
        assert_eq!(page_one.len(), 1);
        let text = &page_one[0];
        assert_eq!(text.get(b"Subtype")?, &Object::Name(b"FreeText".to_vec()));
        assert_eq!(text.get(b"F")?, &Object::Integer(ANNOT_FLAG_PRINT));
        assert_eq!(decode_pdf_text(text.get(b"M")?)?, "D:20231114221500Z");
        assert_eq!(
            decode_pdf_text(text.get(b"Contents")?)?,
            "Beta blockers reduce mortality"
        );
        assert_eq!(decode_pdf_text(text.get(b"DA")?)?, "/Helv 11 Tf 0 g");
        assert_close(
            &decode_f64_array(text.get(b"Rect")?)?,
            &[100.0, 200.0, 220.0, 260.0],
            1e-3,
        );

        let (text_ap_dict, text_ap) = appearance_stream(&doc, text)?;
        assert_eq!(
            text_ap_dict.get(b"Subtype")?,
            &Object::Name(b"Form".to_vec())
        );
        // A font resource must be wired in, or the drawn text has nothing to set.
        let resources = match text_ap_dict.get(b"Resources")? {
            Object::Dictionary(dict) => dict,
            other => return Err(format!("Resources is not a dictionary: {other:?}").into()),
        };
        let fonts = match resources.get(b"Font")? {
            Object::Dictionary(dict) => dict,
            other => return Err(format!("/Font is not a dictionary: {other:?}").into()),
        };
        assert!(matches!(fonts.get(b"Helv")?, Object::Reference(_)));
        assert_eq!(
            text_ap,
            "q\n100 200 120 60 re W n\nBT\n/Helv 11 Tf\n0 0 0 rg\n\
             1 0 0 1 102 249.2 Tm\n(Beta blockers reduce) Tj\n0 -13.2 Td\n(mortality) Tj\nET\nQ\n"
        );

        Ok(())
    }

    #[test]
    fn marks_on_rotated_pages_use_unrotated_geometry() -> Result<(), Box<dyn std::error::Error>> {
        // (rotate, expected ink rect, expected box rect, expected appearance matrix)
        let cases: &[(i64, [f64; 4], [f64; 4], [f64; 6])] = &[
            (90, [390.5, 98.5, 413.5, 151.5], [352.0, 100.0, 412.0, 220.0], [0.0, 1.0, -1.0, 0.0, 612.0, 0.0]),
            (180, [460.5, 570.5, 513.5, 593.5], [392.0, 532.0, 512.0, 592.0], [-1.0, 0.0, 0.0, -1.0, 612.0, 792.0]),
            (270, [198.5, 640.5, 221.5, 693.5], [200.0, 572.0, 260.0, 692.0], [0.0, -1.0, 1.0, 0.0, 0.0, 792.0]),
        ];

        for &(rotation, ink_rect, box_rect, matrix) in cases {
            let tmp = TempDir::new(&format!("marks_rot_{rotation}"))?;
            let input = tmp.path("in.pdf");
            let output = tmp.path("out.pdf");
            build_pdf_with_pages(
                &input,
                &[PageSpec {
                    media_box: [0.0, 0.0, 612.0, 792.0],
                    rotate: Some(rotation),
                }],
            )?;

            let strokes = vec![make_stroke(
                0,
                &[(100.0, 200.0), (150.0, 220.0)],
                [0, 0, 0],
                2.0,
                1_700_000_000,
            )];
            let boxes = vec![make_text_box(
                0,
                BBox {
                    x0: 100.0,
                    y0: 200.0,
                    x1: 220.0,
                    y1: 260.0,
                },
                "Rotated box",
                [0, 0, 0],
                11.0,
                1_700_000_000,
            )];

            export_annotated_pdf_with_marks(&input, &output, &[], &strokes, &boxes)?;
            let doc = Document::load(&output)?;
            let annots = page_annots(&doc, 0)?;
            assert_eq!(annots.len(), 2, "rotate {rotation}");

            assert_close(
                &decode_f64_array(annots[0].get(b"Rect")?)?,
                &ink_rect,
                1e-3,
            );
            assert_close(
                &decode_f64_array(annots[1].get(b"Rect")?)?,
                &box_rect,
                1e-3,
            );

            // /InkList is in unrotated page space, so the ink still lands on the rect.
            let ink_list = match annots[0].get(b"InkList")? {
                Object::Array(paths) => paths,
                other => return Err(format!("InkList is not an array: {other:?}").into()),
            };
            let ink_points = decode_f64_array(&ink_list[0])?;
            if rotation == 90 {
                assert_close(&ink_points, &[412.0, 100.0, 392.0, 150.0], 1e-3);
            }

            // The appearance's matrix must map its own bbox exactly onto /Rect, or the
            // viewer draws the mark somewhere else.
            for annot in &annots {
                let (ap_dict, _) = appearance_stream(&doc, annot)?;
                let bbox = decode_f64_array(ap_dict.get(b"BBox")?)?;
                let ap_matrix = decode_f64_array(ap_dict.get(b"Matrix")?)?;
                assert_close(&ap_matrix, &matrix, 1e-9);

                let corners = [
                    apply_matrix(&ap_matrix, bbox[0], bbox[1]),
                    apply_matrix(&ap_matrix, bbox[2], bbox[1]),
                    apply_matrix(&ap_matrix, bbox[0], bbox[3]),
                    apply_matrix(&ap_matrix, bbox[2], bbox[3]),
                ];
                let mut min_x = f64::INFINITY;
                let mut min_y = f64::INFINITY;
                let mut max_x = f64::NEG_INFINITY;
                let mut max_y = f64::NEG_INFINITY;
                for (x, y) in corners {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
                let rect = decode_f64_array(annot.get(b"Rect")?)?;
                assert_close(&rect, &[min_x, min_y, max_x, max_y], 1e-3);
            }
        }

        Ok(())
    }

    #[test]
    fn non_ascii_text_keeps_contents_and_draws_what_it_can()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("non_ascii_box")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let arabic = "الفشل الكلوي ٣ مرات";
        let boxes = vec![make_text_box(
            0,
            BBox {
                x0: 100.0,
                y0: 300.0,
                x1: 300.0,
                y1: 360.0,
            },
            arabic,
            [0x20, 0x20, 0x20],
            12.0,
            1_700_000_000,
        )];

        let report = export_annotated_pdf_with_marks(&input, &output, &[], &[], &boxes)?;
        assert_eq!(report.boxes_written, 1);

        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 1);
        // The full text survives for anything that reads /Contents.
        assert_eq!(decode_pdf_text(annots[0].get(b"Contents")?)?, arabic);

        // The appearance draws only what Helvetica can show, and never panics or emits
        // bytes a content stream cannot carry.
        let (_, ap) = appearance_stream(&doc, &annots[0])?;
        assert!(ap.is_ascii(), "appearance stream must stay ASCII: {ap:?}");
        assert!(ap.contains('?'), "unshowable characters are drawn as ?: {ap:?}");
        assert!(ap.contains("Tj"));
        Ok(())
    }

    #[test]
    fn marks_preserve_existing_indirect_annots() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("marks_indirect")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        let page_ids = build_two_page_pdf(&input)?;

        let mut doc = Document::load(&input)?;
        let mut existing = Dictionary::new();
        existing.set("Type", Object::Name(b"Annot".to_vec()));
        existing.set("Subtype", Object::Name(b"Text".to_vec()));
        existing.set(
            "Rect",
            Object::Array(vec![
                Object::Real(12.0),
                Object::Real(12.0),
                Object::Real(28.0),
                Object::Real(28.0),
            ]),
        );
        existing.set(
            "Contents",
            Object::String(b"Pre-existing indirect".to_vec(), StringFormat::Literal),
        );
        let existing_id = doc.add_object(existing);
        let annots_array_id = doc.add_object(Object::Array(vec![Object::Reference(existing_id)]));
        doc.get_dictionary_mut(page_ids[0])?
            .set("Annots", Object::Reference(annots_array_id));
        doc.save(&input)?;

        let strokes = vec![make_stroke(
            0,
            &[(200.0, 200.0), (240.0, 240.0)],
            [0x90, 0x00, 0x00],
            3.0,
            1_700_000_000,
        )];

        export_annotated_pdf_with_marks(&input, &output, &[], &strokes, &[])?;

        let out_doc = Document::load(&output)?;
        let out_page_id = *out_doc.get_pages().values().next().ok_or("missing page")?;
        assert_eq!(
            out_doc.get_dictionary(out_page_id)?.get(b"Annots")?,
            &Object::Reference(annots_array_id),
            "page /Annots must keep pointing to the same indirect object ID"
        );
        assert_eq!(out_doc.get_object(annots_array_id)?.as_array()?.len(), 2);

        let annots = page_annots(&out_doc, 0)?;
        assert_eq!(
            decode_pdf_text(annots[0].get(b"Contents")?)?,
            "Pre-existing indirect"
        );
        assert_eq!(annots[1].get(b"Subtype")?, &Object::Name(b"Ink".to_vec()));
        Ok(())
    }

    #[test]
    fn invalid_mark_or_bad_page_writes_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("marks_invalid")?;
        let input = tmp.path("in.pdf");
        build_two_page_pdf(&input)?;
        let before_bytes = std::fs::read(&input)?;

        let bad_page = tmp.path("bad_page.pdf");
        let strokes = vec![make_stroke(
            9,
            &[(10.0, 10.0), (20.0, 20.0)],
            [0, 0, 0],
            2.0,
            1_700_000_000,
        )];
        assert!(matches!(
            export_annotated_pdf_with_marks(&input, &bad_page, &[], &strokes, &[]),
            Err(ExportError::PageOutOfRange(9))
        ));
        assert!(!bad_page.exists(), "no output on a page error");

        let one_point = tmp.path("one_point.pdf");
        let strokes = vec![make_stroke(0, &[(10.0, 10.0)], [0, 0, 0], 2.0, 1_700_000_000)];
        assert!(matches!(
            export_annotated_pdf_with_marks(&input, &one_point, &[], &strokes, &[]),
            Err(ExportError::Marks(marks::MarksError::TooFewPoints { .. }))
        ));
        assert!(!one_point.exists(), "no output for an invalid stroke");

        let not_finite = tmp.path("not_finite.pdf");
        let strokes = vec![make_stroke(
            0,
            &[(10.0, 10.0), (f32::NAN, 20.0)],
            [0, 0, 0],
            2.0,
            1_700_000_000,
        )];
        assert!(matches!(
            export_annotated_pdf_with_marks(&input, &not_finite, &[], &strokes, &[]),
            Err(ExportError::Marks(marks::MarksError::NonFinite { .. }))
        ));
        assert!(!not_finite.exists(), "no output for a NaN point");

        let outside = tmp.path("outside.pdf");
        let boxes = vec![make_text_box(
            0,
            BBox {
                x0: 100.0,
                y0: 100.0,
                x1: 900.0,
                y1: 200.0,
            },
            "off the page",
            [0, 0, 0],
            11.0,
            1_700_000_000,
        )];
        assert!(matches!(
            export_annotated_pdf_with_marks(&input, &outside, &[], &[], &boxes),
            Err(ExportError::Marks(marks::MarksError::OutsidePage { .. }))
        ));
        assert!(!outside.exists(), "no output for a box off the page");

        assert_eq!(std::fs::read(&input)?, before_bytes);
        Ok(())
    }

    #[test]
    fn text_box_wraps_long_words_and_clips_to_the_box()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("wrap")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let boxes = vec![make_text_box(
            0,
            BBox {
                x0: 100.0,
                y0: 200.0,
                x1: 220.0,
                y1: 260.0,
            },
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            [0, 0, 0],
            11.0,
            0,
        )];

        export_annotated_pdf_with_marks(&input, &output, &[], &[], &boxes)?;
        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 1);
        // No modification date when the mark carries none, exactly like notes.
        assert!(!annots[0].has(b"M"));

        let (_, ap) = appearance_stream(&doc, &annots[0])?;
        assert_eq!(ap.matches("Tj").count(), 3, "forty A's split over three lines");
        assert_eq!(
            ap,
            "q\n100 200 120 60 re W n\nBT\n/Helv 11 Tf\n0 0 0 rg\n\
             1 0 0 1 102 249.2 Tm\n(AAAAAAAAAAAAAAA) Tj\n0 -13.2 Td\n\
             (AAAAAAAAAAAAAAA) Tj\n0 -13.2 Td\n(AAAAAAAAAA) Tj\nET\nQ\n"
        );
        Ok(())
    }

    /// A real 2x2 RGBA PNG: (255,0,0,255), (0,255,0,128), (0,0,255,255), (255,255,255,0).
    const PNG_RGBA_2X2_HEX: &str = "\
    89504e470d0a1a0a0000000d494844520000000200000002080600000072b60d\
    240000001749444154789c05c101010000008220a6f7dc402443550e43d30879\
    2e42a5360000000049454e44ae426082";

    /// A real 2x2 RGB PNG: (255,0,0), (0,255,0), (0,0,255), (255,255,255).
    const PNG_RGB_2X2_HEX: &str = "\
    89504e470d0a1a0a0000000d4948445200000002000000020802000000fdd49a\
    730000001649444154789c63f8cfc0c0f09f819181e1ffffff0c001ef604fd09\
    ed343e0000000049454e44ae426082";

    /// A real 2x2 RGB JPEG from a normal encoder: SOI, JFIF, DQT, SOF0, SOS, EOI.
    const JPEG_2X2_HEX: &str = "\
    ffd8ffe000104a46494600010100000100010000ffdb004300100b0c0e0c0a10\
    0e0d0e1211101318281a181616183123251d283a333d3c3933383740485c4e40\
    4457453738506d51575f626768673e4d71797064785c656763ffdb0043011112\
    121815182f1a1a2f634238426363636363636363636363636363636363636363\
    636363636363636363636363636363636363636363636363636363636363ffc0\
    0011080002000203012200021101031101ffc4001f0000010501010101010100\
    000000000000000102030405060708090a0bffc400b510000201030302040305\
    0504040000017d01020300041105122131410613516107227114328191a10823\
    42b1c11552d1f02433627282090a161718191a25262728292a3435363738393a\
    434445464748494a535455565758595a636465666768696a737475767778797a\
    838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7\
    b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1\
    f2f3f4f5f6f7f8f9faffc4001f01000301010101010101010100000000000001\
    02030405060708090a0bffc400b5110002010204040304070504040001027700\
    0102031104052131061241510761711322328108144291a1b1c109233352f015\
    6272d10a162434e125f11718191a262728292a35363738393a43444546474849\
    4a535455565758595a636465666768696a737475767778797a82838485868788\
    898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4\
    c5c6c7c8c9cad2d3d4d5d6d7d8d9dae2e3e4e5e6e7e8e9eaf2f3f4f5f6f7f8f9\
    faffda000c03010002110311003f00eb345b5b77d12c19e08999ada324940493\
    b4514515e74fe2679353e37ea7ffd9";

    fn bytes_from_hex(hex: &str) -> Vec<u8> {
        assert_eq!(hex.len() % 2, 0, "odd number of hex digits");
        (0..hex.len())
            .step_by(2)
            .map(|start| {
                u8::from_str_radix(&hex[start..start + 2], 16).expect("test hex is valid")
            })
            .collect()
    }

    fn make_rect_mark(page_index: usize, bbox: BBox, color: [u8; 3], updated_at: i64) -> RectMark {
        RectMark {
            id: 3,
            page_index,
            bbox,
            color,
            created_at: updated_at,
            updated_at,
        }
    }

    fn make_image_mark(page_index: usize, bbox: BBox, data: Vec<u8>, updated_at: i64) -> ImageMark {
        ImageMark {
            id: 4,
            page_index,
            bbox,
            data,
            created_at: updated_at,
            updated_at,
        }
    }

    /// The `/AP /N` form XObject of `annot`.
    fn annot_appearance<'a>(
        doc: &'a Document,
        annot: &'a Dictionary,
    ) -> Result<&'a Stream, Box<dyn std::error::Error>> {
        let ap = match annot.get(b"AP")? {
            Object::Dictionary(dict) => dict,
            other => return Err(format!("/AP is not a dictionary: {other:?}").into()),
        };
        match resolve_object(doc, ap.get(b"N")?)? {
            Object::Stream(stream) => Ok(stream),
            other => return Err(format!("/AP /N is not a stream: {other:?}").into()),
        }
    }

    /// The image XObject an appearance draws under `name`.
    fn xobject_named<'a>(
        doc: &'a Document,
        form: &'a Stream,
        name: &[u8],
    ) -> Result<&'a Stream, Box<dyn std::error::Error>> {
        let resources = match form.dict.get(b"Resources")? {
            Object::Dictionary(dict) => dict,
            other => return Err(format!("/Resources is not a dictionary: {other:?}").into()),
        };
        let xobjects = match resources.get(b"XObject")? {
            Object::Dictionary(dict) => dict,
            other => return Err(format!("/XObject is not a dictionary: {other:?}").into()),
        };
        match resolve_object(doc, xobjects.get(name)?)? {
            Object::Stream(stream) => Ok(stream),
            other => return Err(format!("the image XObject is not a stream: {other:?}").into()),
        }
    }

    /// Reads back a zlib stream of stored deflate blocks, checking every header and the
    /// Adler-32 trailer on the way, so the test proves the stream really is zlib.
    fn inflate_stored_zlib(bytes: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        if bytes.len() < 6 {
            return Err("the zlib stream is too short".into());
        }
        assert_eq!(&bytes[..2], &[0x78, 0x01], "zlib header");
        let body = &bytes[2..bytes.len() - 4];
        let mut out = Vec::new();
        let mut pos = 0;
        loop {
            if pos + 5 > body.len() {
                return Err("truncated deflate block header".into());
            }
            let header = body[pos];
            assert_eq!(header & 0b110, 0, "only stored blocks are written");
            let length = u16::from_le_bytes([body[pos + 1], body[pos + 2]]);
            let complement = u16::from_le_bytes([body[pos + 3], body[pos + 4]]);
            assert_eq!(!length, complement, "stored block length check");
            let start = pos + 5;
            let end = start + usize::from(length);
            if end > body.len() {
                return Err("truncated deflate block".into());
            }
            out.extend_from_slice(&body[start..end]);
            pos = end;
            if header & 1 == 1 {
                break;
            }
        }
        assert_eq!(pos, body.len(), "trailing bytes after the last block");
        let expected = u32::from_be_bytes([
            bytes[bytes.len() - 4],
            bytes[bytes.len() - 3],
            bytes[bytes.len() - 2],
            bytes[bytes.len() - 1],
        ]);
        assert_eq!(expected, adler32(&out), "adler32 checksum");
        Ok(out)
    }

    #[test]
    fn rect_mark_becomes_a_filled_square_annotation() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("rect_mark")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let rects = vec![make_rect_mark(
            0,
            BBox {
                x0: 100.0,
                y0: 200.0,
                x1: 220.0,
                y1: 260.0,
            },
            DEFAULT_COVER_COLOR,
            1_700_000_000,
        )];

        let report = export_annotated_pdf_with_all_marks(
            &input,
            &output,
            &[],
            PageMarkSet {
                rects: &rects,
                ..PageMarkSet::default()
            },
        )?;
        assert_eq!(report.rects_written, 1);
        assert_eq!(report.images_written, 0);
        assert!(report.image_failures.is_empty());
        assert_eq!(report.annotations.pages_touched, 1);

        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 1);
        let cover = &annots[0];
        assert_eq!(cover.get(b"Subtype")?, &Object::Name(b"Square".to_vec()));
        assert_eq!(cover.get(b"F")?, &Object::Integer(ANNOT_FLAG_PRINT));
        assert_eq!(decode_pdf_text(cover.get(b"M")?)?, "D:20231114221320Z");
        assert_close(
            &decode_f64_array(cover.get(b"Rect")?)?,
            &[100.0, 200.0, 220.0, 260.0],
            1e-3,
        );
        assert_close(&decode_f64_array(cover.get(b"IC")?)?, &[1.0, 1.0, 1.0], 1e-6);

        // A zero-width border, so a viewer draws the fill and nothing else.
        let border = match cover.get(b"BS")? {
            Object::Dictionary(dict) => dict,
            other => return Err(format!("/BS is not a dictionary: {other:?}").into()),
        };
        assert_eq!(
            obj_as_f64(border.get(b"W")?).ok_or("border width is not numeric")?,
            0.0
        );

        let (ap_dict, ap) = appearance_stream(&doc, cover)?;
        assert_close(
            &decode_f64_array(ap_dict.get(b"BBox")?)?,
            &[100.0, 200.0, 220.0, 260.0],
            1e-4,
        );
        assert_close(
            &decode_f64_array(ap_dict.get(b"Matrix")?)?,
            &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            1e-9,
        );
        assert_eq!(ap, "q\n1 1 1 rg\n100 200 120 60 re f\nQ\n");
        Ok(())
    }

    #[test]
    fn png_with_alpha_becomes_a_flate_xobject_with_an_smask()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("png_alpha")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let images = vec![make_image_mark(
            1,
            BBox {
                x0: 100.0,
                y0: 200.0,
                x1: 300.0,
                y1: 400.0,
            },
            bytes_from_hex(PNG_RGBA_2X2_HEX),
            1_700_000_100,
        )];

        let report = export_annotated_pdf_with_all_marks(
            &input,
            &output,
            &[],
            PageMarkSet {
                images: &images,
                ..PageMarkSet::default()
            },
        )?;
        assert_eq!(report.images_written, 1);
        assert!(report.image_failures.is_empty());
        assert_eq!(report.annotations.pages_touched, 1);

        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 1)?;
        assert_eq!(annots.len(), 1);
        let placed = &annots[0];
        assert_eq!(placed.get(b"Subtype")?, &Object::Name(b"Stamp".to_vec()));
        assert_eq!(placed.get(b"F")?, &Object::Integer(ANNOT_FLAG_PRINT));
        assert_eq!(decode_pdf_text(placed.get(b"M")?)?, "D:20231114221500Z");
        assert_close(
            &decode_f64_array(placed.get(b"Rect")?)?,
            &[100.0, 200.0, 300.0, 400.0],
            1e-3,
        );

        let form = annot_appearance(&doc, placed)?;
        assert_eq!(
            form.content,
            b"q\n200 0 0 200 100 200 cm\n/Im0 Do\nQ\n".to_vec()
        );

        let image = xobject_named(&doc, form, b"Im0")?;
        assert_eq!(image.dict.get(b"Type")?, &Object::Name(b"XObject".to_vec()));
        assert_eq!(image.dict.get(b"Subtype")?, &Object::Name(b"Image".to_vec()));
        assert_eq!(image.dict.get(b"Width")?, &Object::Integer(2));
        assert_eq!(image.dict.get(b"Height")?, &Object::Integer(2));
        assert_eq!(
            image.dict.get(b"ColorSpace")?,
            &Object::Name(b"DeviceRGB".to_vec())
        );
        assert_eq!(image.dict.get(b"BitsPerComponent")?, &Object::Integer(8));
        assert_eq!(
            image.dict.get(b"Filter")?,
            &Object::Name(b"FlateDecode".to_vec())
        );
        assert_eq!(
            inflate_stored_zlib(&image.content)?,
            vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255],
            "the PNG's pixels, without its alpha channel"
        );

        // The alpha channel travels as a separate DeviceGray image behind /SMask.
        let smask = match image.dict.get(b"SMask")? {
            Object::Reference(id) => match doc.get_object(*id)? {
                Object::Stream(stream) => stream,
                other => return Err(format!("/SMask is not a stream: {other:?}").into()),
            },
            other => return Err(format!("/SMask is not a reference: {other:?}").into()),
        };
        assert_eq!(
            smask.dict.get(b"ColorSpace")?,
            &Object::Name(b"DeviceGray".to_vec())
        );
        assert_eq!(smask.dict.get(b"Width")?, &Object::Integer(2));
        assert_eq!(
            smask.dict.get(b"Filter")?,
            &Object::Name(b"FlateDecode".to_vec())
        );
        assert_eq!(inflate_stored_zlib(&smask.content)?, vec![255, 128, 255, 0]);
        Ok(())
    }

    #[test]
    fn png_without_alpha_gets_no_smask() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("png_opaque")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let images = vec![make_image_mark(
            0,
            BBox {
                x0: 50.0,
                y0: 50.0,
                x1: 150.0,
                y1: 150.0,
            },
            bytes_from_hex(PNG_RGB_2X2_HEX),
            0,
        )];

        export_annotated_pdf_with_all_marks(
            &input,
            &output,
            &[],
            PageMarkSet {
                images: &images,
                ..PageMarkSet::default()
            },
        )?;

        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 1);
        // No modification date when the mark carries none, exactly like notes.
        assert!(!annots[0].has(b"M"));

        let form = annot_appearance(&doc, &annots[0])?;
        let image = xobject_named(&doc, form, b"Im0")?;
        assert!(!image.dict.has(b"SMask"), "an opaque PNG needs no mask");
        assert_eq!(
            image.dict.get(b"Filter")?,
            &Object::Name(b"FlateDecode".to_vec())
        );
        assert_eq!(
            inflate_stored_zlib(&image.content)?,
            vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]
        );
        Ok(())
    }

    #[test]
    fn jpeg_goes_in_as_dctdecode_with_its_original_bytes()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("jpeg")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let jpeg = bytes_from_hex(JPEG_2X2_HEX);
        let images = vec![make_image_mark(
            0,
            BBox {
                x0: 50.0,
                y0: 50.0,
                x1: 150.0,
                y1: 150.0,
            },
            jpeg.clone(),
            1_700_000_200,
        )];

        let report = export_annotated_pdf_with_all_marks(
            &input,
            &output,
            &[],
            PageMarkSet {
                images: &images,
                ..PageMarkSet::default()
            },
        )?;
        assert_eq!(report.images_written, 1);

        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 1);
        let form = annot_appearance(&doc, &annots[0])?;
        assert_eq!(
            form.content,
            b"q\n100 0 0 100 50 50 cm\n/Im0 Do\nQ\n".to_vec()
        );

        let image = xobject_named(&doc, form, b"Im0")?;
        assert_eq!(
            image.dict.get(b"Filter")?,
            &Object::Name(b"DCTDecode".to_vec())
        );
        assert_eq!(
            image.dict.get(b"ColorSpace")?,
            &Object::Name(b"DeviceRGB".to_vec())
        );
        assert_eq!(image.dict.get(b"Width")?, &Object::Integer(2));
        assert_eq!(image.dict.get(b"Height")?, &Object::Integer(2));
        assert_eq!(image.dict.get(b"BitsPerComponent")?, &Object::Integer(8));
        assert!(!image.dict.has(b"SMask"));
        assert_eq!(image.content, jpeg, "JPEG bytes are copied, never re-encoded");
        Ok(())
    }

    #[test]
    fn rect_and_image_follow_page_rotation() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("layers_rot")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_pdf_with_pages(
            &input,
            &[PageSpec {
                media_box: [0.0, 0.0, 612.0, 792.0],
                rotate: Some(90),
            }],
        )?;

        let rects = vec![make_rect_mark(
            0,
            BBox {
                x0: 100.0,
                y0: 200.0,
                x1: 150.0,
                y1: 220.0,
            },
            [0x20, 0x40, 0x60],
            1_700_000_000,
        )];
        let images = vec![make_image_mark(
            0,
            BBox {
                x0: 100.0,
                y0: 200.0,
                x1: 220.0,
                y1: 260.0,
            },
            bytes_from_hex(JPEG_2X2_HEX),
            1_700_000_000,
        )];

        export_annotated_pdf_with_all_marks(
            &input,
            &output,
            &[],
            PageMarkSet {
                rects: &rects,
                images: &images,
                ..PageMarkSet::default()
            },
        )?;

        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 2, "the cover first, then the image");

        // Rotate 90 turns displayed (x, y) into unrotated (612 - y, x).
        assert_close(
            &decode_f64_array(annots[0].get(b"Rect")?)?,
            &[392.0, 100.0, 412.0, 150.0],
            1e-3,
        );
        assert_close(
            &decode_f64_array(annots[1].get(b"Rect")?)?,
            &[352.0, 100.0, 412.0, 220.0],
            1e-3,
        );

        // Both appearances are drawn in displayed space and carry the inverse rotation, so
        // each lands exactly on its /Rect and reads upright.
        for annot in &annots {
            let (ap_dict, _) = appearance_stream(&doc, annot)?;
            let matrix = decode_f64_array(ap_dict.get(b"Matrix")?)?;
            assert_close(&matrix, &[0.0, 1.0, -1.0, 0.0, 612.0, 0.0], 1e-9);
            let bbox = decode_f64_array(ap_dict.get(b"BBox")?)?;
            let corners = [
                apply_matrix(&matrix, bbox[0], bbox[1]),
                apply_matrix(&matrix, bbox[2], bbox[1]),
                apply_matrix(&matrix, bbox[0], bbox[3]),
                apply_matrix(&matrix, bbox[2], bbox[3]),
            ];
            let min_x = corners.iter().map(|(x, _)| *x).fold(f64::INFINITY, f64::min);
            let min_y = corners.iter().map(|(_, y)| *y).fold(f64::INFINITY, f64::min);
            let max_x = corners
                .iter()
                .map(|(x, _)| *x)
                .fold(f64::NEG_INFINITY, f64::max);
            let max_y = corners
                .iter()
                .map(|(_, y)| *y)
                .fold(f64::NEG_INFINITY, f64::max);
            assert_close(
                &decode_f64_array(annot.get(b"Rect")?)?,
                &[min_x, min_y, max_x, max_y],
                1e-3,
            );
        }

        // The image's own content stream still draws in displayed coordinates.
        let form = annot_appearance(&doc, &annots[1])?;
        assert_eq!(
            form.content,
            b"q\n120 0 0 60 100 200 cm\n/Im0 Do\nQ\n".to_vec()
        );
        Ok(())
    }

    #[test]
    fn an_unreadable_image_is_reported_and_the_rest_is_written()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("bad_image")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("out.pdf");
        build_two_page_pdf(&input)?;

        let mut broken = make_image_mark(
            0,
            BBox {
                x0: 100.0,
                y0: 400.0,
                x1: 200.0,
                y1: 500.0,
            },
            b"GIF89a, not a PNG and not a JPEG".to_vec(),
            1_700_000_000,
        );
        broken.id = 41;
        let mut good = make_image_mark(
            0,
            BBox {
                x0: 100.0,
                y0: 200.0,
                x1: 200.0,
                y1: 300.0,
            },
            bytes_from_hex(PNG_RGB_2X2_HEX),
            1_700_000_000,
        );
        good.id = 42;
        let images = vec![broken, good];
        let rects = vec![make_rect_mark(
            0,
            BBox {
                x0: 300.0,
                y0: 200.0,
                x1: 400.0,
                y1: 240.0,
            },
            [0xff, 0x00, 0x00],
            1_700_000_000,
        )];

        let report = export_annotated_pdf_with_all_marks(
            &input,
            &output,
            &[],
            PageMarkSet {
                rects: &rects,
                images: &images,
                ..PageMarkSet::default()
            },
        )?;

        assert_eq!(report.rects_written, 1);
        assert_eq!(report.images_written, 1, "the readable image still goes in");
        assert_eq!(report.image_failures.len(), 1);
        let failure = &report.image_failures[0];
        assert_eq!(failure.id, 41);
        assert_eq!(failure.page_index, 0);
        assert!(
            matches!(&failure.error, marks::MarksError::InvalidImage { id, .. } if *id == 41),
            "unexpected error: {:?}",
            failure.error
        );

        // The document was written, with the cover and the good image on it.
        let doc = Document::load(&output)?;
        let annots = page_annots(&doc, 0)?;
        assert_eq!(annots.len(), 2);
        assert_eq!(annots[0].get(b"Subtype")?, &Object::Name(b"Square".to_vec()));
        assert_eq!(annots[1].get(b"Subtype")?, &Object::Name(b"Stamp".to_vec()));
        Ok(())
    }

    #[test]
    fn an_image_off_the_page_still_fails_the_whole_export()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new("bad_image_geometry")?;
        let input = tmp.path("in.pdf");
        let output = tmp.path("should_not_exist.pdf");
        build_two_page_pdf(&input)?;

        let images = vec![make_image_mark(
            0,
            BBox {
                x0: 100.0,
                y0: 100.0,
                x1: 900.0,
                y1: 200.0,
            },
            bytes_from_hex(PNG_RGB_2X2_HEX),
            1_700_000_000,
        )];

        assert!(matches!(
            export_annotated_pdf_with_all_marks(
                &input,
                &output,
                &[],
                PageMarkSet {
                    images: &images,
                    ..PageMarkSet::default()
                },
            ),
            Err(ExportError::Marks(marks::MarksError::OutsidePage { .. }))
        ));
        assert!(!output.exists(), "no output for a mark off the page");
        Ok(())
    }
}
