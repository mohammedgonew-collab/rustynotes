//! Editing the objects a page is drawn from, through PDFium's own object model.
//!
//! A page is a list of objects painted in order: filled paths, pictures, text
//! runs, shadings and forms. This module addresses that list by position, so a
//! click can land on the thing under the pointer and move, remove, copy or add
//! to it, and the whole file is written once at the end by
//! [`PdfDocument::save_to_bytes`].
//!
//! Two rules shape what is refused:
//!
//! * A form (an `XObject` with its own content stream) can be drawn by several
//!   pages at once. Moving or removing it would move or remove it everywhere, so
//!   it is refused rather than silently edited in the wrong place.
//! * An object inside a clip is refused, because moving it draws it outside the
//!   shape it was clipped to and changes what the page shows in a way nothing on
//!   screen explains.
//!
//! Every mutation checks that the object at the index still covers the point the
//! caller was looking at. Indices shift when an object is added or removed, and
//! this is what stops a stale index from editing a neighbour.

use pdfium_render::prelude::*;
use serde::Serialize;
use thiserror::Error;

use crate::model::BBox;
use crate::pdf::text::{transform_bbox_for_rotation, unrotated_dimensions};

/// What kind of thing a page object is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ObjectKind {
    /// A filled or stroked vector shape.
    Path,
    /// A bitmapped picture.
    Image,
    /// A run of text.
    Text,
    /// A gradient or other colour function.
    Shading,
    /// An `XObject` form, which is a page fragment another page may share.
    Form,
    /// Something PDFium itself does not model.
    Unsupported,
}

impl ObjectKind {
    fn of(object: &PdfPageObject<'_>) -> Self {
        match object.object_type() {
            PdfPageObjectType::Path => Self::Path,
            PdfPageObjectType::Image => Self::Image,
            PdfPageObjectType::Text => Self::Text,
            PdfPageObjectType::Shading => Self::Shading,
            PdfPageObjectType::XObjectForm => Self::Form,
            PdfPageObjectType::Unsupported => Self::Unsupported,
        }
    }
}

/// One object on a page, as the editor sees it.
#[derive(Debug, Clone, Serialize)]
pub struct PageObject {
    /// Position in the page's own object list, painted in this order.
    pub index: usize,
    pub kind: ObjectKind,
    /// Bounds in displayed page points, origin bottom-left, rotation applied.
    pub bbox: BBox,
    /// Why this object cannot be edited, when it cannot.
    pub refusal: Option<String>,
}

/// Errors from editing a page's objects.
#[derive(Debug, Error)]
pub enum ObjectEditError {
    /// The edit was not made, and the message says why in words for the user.
    #[error("{0}")]
    Refused(String),
    #[error("pdfium: {0}")]
    Pdfium(String),
    #[error("page {0} out of range")]
    PageOutOfRange(usize),
}

impl From<pdfium_render::prelude::PdfiumError> for ObjectEditError {
    fn from(err: pdfium_render::prelude::PdfiumError) -> Self {
        Self::Pdfium(err.to_string())
    }
}

/// How far a point may sit outside an object's box and still count as on it, in
/// points. Half a point covers rounding without stealing a neighbour's clicks.
const HIT_SLOP: f32 = 0.5;

/// The objects on one page, in painting order.
///
/// # Errors
///
/// Returns [`ObjectEditError::PageOutOfRange`] for a bad page index and
/// [`ObjectEditError::Pdfium`] when PDFium cannot read the page.
pub fn objects_on_page(
    doc: &PdfDocument<'static>,
    page_index: usize,
) -> Result<Vec<PageObject>, ObjectEditError> {
    let page = open_page(doc, page_index)?;
    let rotation = page.rotation()?;
    let (raw_width, raw_height) = raw_dimensions(&page, rotation);

    let objects = page.objects();
    let mut found = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        let kind = ObjectKind::of(&object);
        let Some(raw) = raw_bbox(&object) else {
            // An object PDFium cannot put a box around cannot be clicked, so it
            // is left out rather than offered with a box that would be a guess.
            continue;
        };
        let bbox = transform_bbox_for_rotation(raw, raw_width, raw_height, rotation);
        found.push(PageObject {
            index,
            kind,
            bbox,
            refusal: refusal_for(&object, kind),
        });
    }
    Ok(found)
}

/// The object under a point in displayed page points.
///
/// The topmost object wins, because that is the one he can see there. Among
/// objects that cover the point, a later one is painted over an earlier one; at
/// equal depth the smaller box wins, so a label on a panel picks the label.
#[must_use]
pub fn hit_object(objects: &[PageObject], x: f32, y: f32) -> Option<&PageObject> {
    objects
        .iter()
        .filter(|object| object.refusal.is_none())
        .filter(|object| {
            let b = object.bbox;
            x >= b.x0 - HIT_SLOP && x <= b.x1 + HIT_SLOP && y >= b.y0 - HIT_SLOP && y <= b.y1 + HIT_SLOP
        })
        .min_by(|a, b| {
            let area = |o: &PageObject| (o.bbox.x1 - o.bbox.x0) * (o.bbox.y1 - o.bbox.y0);
            b.index
                .cmp(&a.index)
                .then(area(a).partial_cmp(&area(b)).unwrap_or(std::cmp::Ordering::Equal))
        })
}


/// Moves an object by a translation measured on the page.
///
/// `PdfPageObject::transform` composes in the object's own space, so on a picture
/// or a run whose matrix carries a flip or a rotation a "translate" arrives
/// rotated: a drag to the right came out as a diagonal. The matrix is edited
/// directly instead - a translation in page space only ever changes the matrix's
/// e and f - which is true for every object whatever its own matrix does.
fn translate_object(object: &mut PdfPageObject<'_>, dx: f32, dy: f32) -> Result<(), ObjectEditError> {
    let matrix = object.matrix()?;
    let (a, b, c, d, e, f) = (matrix.a(), matrix.b(), matrix.c(), matrix.d(), matrix.e(), matrix.f());
    object.reset_matrix(PdfMatrix::new(a, b, c, d, e + dx, f + dy))?;
    Ok(())
}

/// Moves one object by a delta in displayed page points, and returns the whole
/// file's new bytes.
///
/// # Errors
///
/// Returns [`ObjectEditError::Refused`] when the object is one of the kinds this
/// editor will not touch, when its index no longer names the object that was
/// clicked, or when the move would take it off the page.
pub fn move_object(
    doc: &PdfDocument<'static>,
    page_index: usize,
    index: usize,
    anchor: (f32, f32),
    dx: f32,
    dy: f32,
    keep_frame: bool,
) -> Result<Vec<u8>, ObjectEditError> {
    if !dx.is_finite() || !dy.is_finite() {
        return Err(ObjectEditError::Refused(
            "[bad_move] that move is not a number".to_string(),
        ));
    }
    if dx.abs() < 0.01 && dy.abs() < 0.01 {
        return Ok(doc.save_to_bytes()?);
    }
    let page = open_page(doc, page_index)?;
    let rotation = page.rotation()?;
    let (raw_width, raw_height) = raw_dimensions(&page, rotation);
    let (page_width, page_height) = (page.width().value, page.height().value);

    let mut object = object_at(&page, index, anchor, rotation, raw_width, raw_height)?;
    let kind = ObjectKind::of(&object);
    if let Some(reason) = refusal_for(&object, kind) {
        return Err(ObjectEditError::Refused(reason));
    }

    let raw = raw_bbox(&object).ok_or_else(|| {
        ObjectEditError::Refused("[no_bounds] that object has no box to move".to_string())
    })?;
    let shown = transform_bbox_for_rotation(raw, raw_width, raw_height, rotation);
    let (rdx, rdy) = delta_to_raw(rotation, dx, dy);
    let moved = BBox {
        x0: shown.x0 + dx,
        y0: shown.y0 + dy,
        x1: shown.x1 + dx,
        y1: shown.y1 + dy,
    };
    if moved.x1 < 0.0 || moved.y1 < 0.0 || moved.x0 > page_width || moved.y0 > page_height {
        return Err(ObjectEditError::Refused(format!(
            "[off_page] that move would take it off the page, which is {page_width:.0} by {page_height:.0} points"
        )));
    }
    // The destination is checked in the page's own frame, where the clip lives.
    let raw_moved = unrotate_bbox(moved, raw_width, raw_height, rotation);
    if let Some(reason) = clip_refusal(&object, raw_moved) {
        /* A picture framed by a clip the same size as itself cannot be moved with
           its frame: PDFium has no way to set a clip, only to read one. So the
           picture is rebuilt at the destination instead - a fresh image object
           with the same pixels and the same transform, moved over - and the framed
           original is removed. What he gets is the picture where he put it, drawn
           whole: the frame it used to be cropped by does not come with it. That is
           the honest trade, and it is better than a refusal he would hit every
           time he touched a picture. */
        if kind == ObjectKind::Image {
            if keep_frame {
                /* He has asked for the crop to be kept, and this editor cannot move
                   a frame. The caller moves it through the picture path instead,
                   which can; this message is what he sees if it could not. */
                return Err(ObjectEditError::Refused(
                    "[framed] this picture sits in a frame, and the setting says to keep the crop: move it from the Pictures panel, or change the picture setting"
                        .to_string(),
                ));
            }
            return replace_image_at(doc, page, index, &object, rdx, rdy);
        }
        return Err(ObjectEditError::Refused(reason));
    }

    translate_object(&mut object, rdx, rdy)?;
    Ok(doc.save_to_bytes()?)
}


/// Rebuilds a framed picture at a new place and removes the original.
///
/// The new object carries the same pixels and the same transform, moved by
/// `(rdx, rdy)` in the page's own frame, and it is drawn without the clip the
/// original had. Returns the file's new bytes.
fn replace_image_at(
    doc: &PdfDocument<'static>,
    page: pdfium_render::prelude::PdfPage<'static>,
    index: usize,
    object: &PdfPageObject<'static>,
    rdx: f32,
    rdy: f32,
) -> Result<Vec<u8>, ObjectEditError> {
    let source = object.as_image_object().ok_or_else(|| {
        ObjectEditError::Refused("[unsupported] that picture could not be read".to_string())
    })?;
    let picture = source.get_raw_image()?;
    let matrix = object.matrix()?;
    let mut made = PdfPageImageObject::new(doc, &picture)?;
    // A translation on the page only ever changes a matrix's e and f, whatever
    // else the object's own matrix does.
    made.reset_matrix(PdfMatrix::new(
        matrix.a(),
        matrix.b(),
        matrix.c(),
        matrix.d(),
        matrix.e() + rdx,
        matrix.f() + rdy,
    ))?;
    let mut page = page;
    let mut objects = page.objects_mut();
    objects.add_image_object(made)?;
    let removed = objects.remove_object_at_index(index)?;
    // The wrapper frees the object it removed while the page still owns it; the
    // handle is leaked on purpose, as in delete_object.
    std::mem::forget(removed);
    Ok(doc.save_to_bytes()?)
}

/// Removes one object and returns the whole file's new bytes.
///
/// # Errors
///
/// As [`move_object`].
pub fn delete_object(
    doc: &PdfDocument<'static>,
    page_index: usize,
    index: usize,
    anchor: (f32, f32),
) -> Result<Vec<u8>, ObjectEditError> {
    let page = open_page(doc, page_index)?;
    let rotation = page.rotation()?;
    let (raw_width, raw_height) = raw_dimensions(&page, rotation);
    let object = object_at(&page, index, anchor, rotation, raw_width, raw_height)?;
    let kind = ObjectKind::of(&object);
    if let Some(reason) = refusal_for(&object, kind) {
        return Err(ObjectEditError::Refused(reason));
    }
    drop(object);
    let mut page = page;
    let removed = page.objects_mut().remove_object_at_index(index)?;
    // `remove_object_at_index` hands the object back and the wrapper frees it on
    // drop, while PDFium still owns the page's copy: that double free crashes the
    // process on the next save, which is what this file did until it was found.
    //
    // So the wrapper is leaked on purpose. What leaks is the wrapper's handle, not
    // the PDFium object: from here the object belongs to the page and the document
    // and is released when they are. The cost is bounded by the document's life -
    // a session that deletes a thousand objects holds a thousand handles until the
    // file is closed, and then none - so do not "fix" this back into a drop.
    std::mem::forget(removed);
    Ok(doc.save_to_bytes()?)
}

/// Copies one object and returns the whole file's new bytes.
///
/// The copy lands directly above the original in the painting order and is then
/// moved by the given delta, so a copy made with no delta sits exactly on top of
/// what it copies and can be dragged away.
///
/// # Errors
///
/// As [`move_object`], and a refusal for kinds whose copy this editor cannot
/// rebuild faithfully.
pub fn duplicate_object(
    doc: &PdfDocument<'static>,
    page_index: usize,
    index: usize,
    anchor: (f32, f32),
    dx: f32,
    dy: f32,
) -> Result<Vec<u8>, ObjectEditError> {
    let mut page = open_page(doc, page_index)?;
    let rotation = page.rotation()?;
    let (raw_width, raw_height) = raw_dimensions(&page, rotation);
    let (page_width, page_height) = (page.width().value, page.height().value);

    let object = object_at(&page, index, anchor, rotation, raw_width, raw_height)?;
    let kind = ObjectKind::of(&object);
    if let Some(reason) = refusal_for(&object, kind) {
        return Err(ObjectEditError::Refused(reason));
    }
    let raw = raw_bbox(&object).ok_or_else(|| {
        ObjectEditError::Refused("[no_bounds] that object has no box to copy".to_string())
    })?;
    let shown = transform_bbox_for_rotation(raw, raw_width, raw_height, rotation);
    let moved = BBox {
        x0: shown.x0 + dx,
        y0: shown.y0 + dy,
        x1: shown.x1 + dx,
        y1: shown.y1 + dy,
    };
    if moved.x1 < 0.0 || moved.y1 < 0.0 || moved.x0 > page_width || moved.y0 > page_height {
        return Err(ObjectEditError::Refused(format!(
            "[off_page] that copy would land off the page, which is {page_width:.0} by {page_height:.0} points"
        )));
    }
    let raw_moved = unrotate_bbox(moved, raw_width, raw_height, rotation);
    if let Some(reason) = clip_refusal(&object, raw_moved) {
        return Err(ObjectEditError::Refused(reason));
    }

    let matrix = object.matrix()?;
    let (rdx, rdy) = delta_to_raw(rotation, dx, dy);

    let copy = match kind {
        ObjectKind::Path => {
            let path = object.as_path_object().ok_or_else(|| {
                ObjectEditError::Refused("[unsupported] that shape could not be read".to_string())
            })?;
            let fill = object.fill_color().ok();
            let stroke = object.stroke_color().ok();
            let width = object.stroke_width().ok();
            let mut made = PdfPagePathObject::new(
                doc,
                PdfPoints::ZERO,
                PdfPoints::ZERO,
                stroke,
                width,
                fill,
            )?;
            let segments: Vec<(PdfPathSegmentType, PdfPoints, PdfPoints, bool)> = path
                .segments()
                .iter()
                .map(|segment| {
                    let (x, y) = segment.point();
                    (segment.segment_type(), x, y, segment.is_close())
                })
                .collect();
            let mut cursor = 0;
            while cursor < segments.len() {
                let (kind, x, y, close) = segments[cursor];
                let (x, y) = matrix.apply_to_points(x, y);
                match kind {
                    PdfPathSegmentType::MoveTo => made.move_to(x, y)?,
                    PdfPathSegmentType::LineTo => made.line_to(x, y)?,
                    PdfPathSegmentType::BezierTo => {
                        let mut points = vec![(x, y)];
                        while points.len() < 3 && cursor + 1 < segments.len() {
                            cursor += 1;
                            let (_, nx, ny, _) = segments[cursor];
                            points.push(matrix.apply_to_points(nx, ny));
                        }
                        if points.len() == 3 {
                            made.bezier_to(
                                points[0].0,
                                points[0].1,
                                points[1].0,
                                points[1].1,
                                points[2].0,
                                points[2].1,
                            )?;
                        }
                    }
                    PdfPathSegmentType::Unknown => {}
                }
                if close {
                    made.close_path()?;
                }
                cursor += 1;
            }
            page.objects_mut().add_path_object(made)?
        }
        ObjectKind::Image => {
            let source = object.as_image_object().ok_or_else(|| {
                ObjectEditError::Refused("[unsupported] that picture could not be read".to_string())
            })?;
            let picture = source.get_raw_image()?;
            let mut made = PdfPageImageObject::new(doc, &picture)?;
            made.reset_matrix(matrix)?;
            page.objects_mut().add_image_object(made)?
        }
        other => {
            return Err(ObjectEditError::Refused(format!(
                "[copy_kind] a {} cannot be copied yet: move it, or add a new shape instead",
                kind_name(other)
            )))
        }
    };

    let copy = copy;
    if dx.abs() > 0.001 || dy.abs() > 0.001 {
        let mut copy = copy;
        translate_object(&mut copy, rdx, rdy)?;
    }
    Ok(doc.save_to_bytes()?)
}

/// Adds a filled rectangle to a page and returns the whole file's new bytes.
///
/// # Errors
///
/// Returns [`ObjectEditError::Refused`] when the box has no area, is not a
/// number, or falls entirely outside the page.
pub fn add_rect(
    doc: &PdfDocument<'static>,
    page_index: usize,
    bbox: BBox,
    rgb: [u8; 3],
) -> Result<Vec<u8>, ObjectEditError> {
    let mut page = open_page(doc, page_index)?;
    let rotation = page.rotation()?;
    let (raw_width, raw_height) = raw_dimensions(&page, rotation);
    let (page_width, page_height) = (page.width().value, page.height().value);

    if !bbox.x0.is_finite() || !bbox.y0.is_finite() || !bbox.x1.is_finite() || !bbox.y1.is_finite()
    {
        return Err(ObjectEditError::Refused(
            "[bad_box] that rectangle is not a number".to_string(),
        ));
    }
    let (x0, x1) = (bbox.x0.min(bbox.x1), bbox.x0.max(bbox.x1));
    let (y0, y1) = (bbox.y0.min(bbox.y1), bbox.y0.max(bbox.y1));
    if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
        return Err(ObjectEditError::Refused(
            "[too_small] a rectangle needs a box at least one point across".to_string(),
        ));
    }
    if x1 < 0.0 || y1 < 0.0 || x0 > page_width || y0 > page_height {
        return Err(ObjectEditError::Refused(format!(
            "[off_page] that rectangle is not on the page, which is {page_width:.0} by {page_height:.0} points"
        )));
    }

    // The box arrives in displayed space; PDFium draws in the page's own frame.
    let raw = unrotate_bbox(BBox { x0, y0, x1, y1 }, raw_width, raw_height, rotation);
    let colour = PdfColor::new(rgb[0], rgb[1], rgb[2], 255);
    // Built segment by segment rather than through the rect helper: the helper
    // takes a rect in a different corner order, and a rectangle that lands
    // somewhere other than where it was drawn is worse than one that is missing.
    let mut shape = PdfPagePathObject::new(
        doc,
        PdfPoints::new(raw.x0),
        PdfPoints::new(raw.y0),
        None,
        None,
        Some(colour),
    )?;
    shape.rect_to(PdfPoints::new(raw.x1), PdfPoints::new(raw.y1))?;
    page.objects_mut().add_path_object(shape)?;
    Ok(doc.save_to_bytes()?)
}

/// Why an object cannot be edited, in words for the user, or `None`.
fn refusal_for(object: &PdfPageObject<'_>, kind: ObjectKind) -> Option<String> {
    if kind == ObjectKind::Form {
        return Some(
            "[shared_form] that is a form: the same drawing is used by other pages, so changing it here would change it there too"
                .to_string(),
        );
    }
    if kind == ObjectKind::Unsupported {
        return Some(
            "[unsupported] that object is one PDFium does not model, so it cannot be changed safely"
                .to_string(),
        );
    }
    match raw_bbox(object) {
        Some(box_) => clip_refusal(object, box_),
        None => None,
    }
}

/// Why an object at a given box cannot be edited, when its clip forbids it.
///
/// His decks clip the whole page: every object on them sits inside a clip path,
/// so a blanket refusal would leave nothing editable. What actually breaks a
/// page is drawing *outside* the clip, so the test is whether the box stays
/// inside it.
fn clip_refusal(object: &PdfPageObject<'_>, box_: BBox) -> Option<String> {
    let clip = clip_bbox(object)?;
    if clip.x1 - clip.x0 < 0.5 || clip.y1 - clip.y0 < 0.5 {
        return None;
    }
    let inside = |b: BBox| {
        b.x0 >= clip.x0 - 1.0
            && b.x1 <= clip.x1 + 1.0
            && b.y0 >= clip.y0 - 1.0
            && b.y1 <= clip.y1 + 1.0
    };
    /* A picture cropped by a frame is already drawn outside its clip, and the
       clip is what crops it. Moving it is what he is asking for, and the crop
       goes on cropping, so that case is allowed: only a move that takes a
       drawing that was wholly inside its clip out of it is refused. */
    let Some(own) = raw_bbox(object) else {
        return None;
    };
    if inside(box_) || !inside(own) {
        None
    } else {
        Some(
            "[clipped] that drawing is framed by a clip the same size as itself, and this editor cannot move the frame with it: move a picture in the Pictures panel instead"
                .to_string(),
        )
    }
}

/// The box a clip path covers, from its own segments, or `None` when the object
/// is not clipped at all.
fn clip_bbox(object: &PdfPageObject<'_>) -> Option<BBox> {
    let clip = object.get_clip_path()?;
    let mut box_: Option<BBox> = None;
    for index in 0..clip.len() {
        let Ok(path) = clip.get(index) else {
            continue;
        };
        for segment in path.iter() {
            let (x, y) = segment.point();
            let (x, y) = (x.value, y.value);
            if !x.is_finite() || !y.is_finite() {
                continue;
            }
            box_ = Some(match box_ {
                None => BBox { x0: x, y0: y, x1: x, y1: y },
                Some(b) => BBox {
                    x0: b.x0.min(x),
                    y0: b.y0.min(y),
                    x1: b.x1.max(x),
                    y1: b.y1.max(y),
                },
            });
        }
    }
    box_
}

fn kind_name(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Path => "shape",
        ObjectKind::Image => "picture",
        ObjectKind::Text => "text run",
        ObjectKind::Shading => "shading",
        ObjectKind::Form => "form",
        ObjectKind::Unsupported => "object",
    }
}

/// The object at `index`, provided it still covers the point that was clicked.
fn object_at(
    page: &pdfium_render::prelude::PdfPage<'static>,
    index: usize,
    anchor: (f32, f32),
    rotation: PdfPageRenderRotation,
    raw_width: f32,
    raw_height: f32,
) -> Result<PdfPageObject<'static>, ObjectEditError> {
    let objects = page.objects();
    let object = objects.get(index).map_err(|_| {
        ObjectEditError::Refused(
            "[stale] that object is not on the page any more; click it again".to_string(),
        )
    })?;
    let raw = raw_bbox(&object).ok_or_else(|| {
        ObjectEditError::Refused("[no_bounds] that object has no box to work from".to_string())
    })?;
    let shown = transform_bbox_for_rotation(raw, raw_width, raw_height, rotation);
    let inside = anchor.0 >= shown.x0 - 1.0
        && anchor.0 <= shown.x1 + 1.0
        && anchor.1 >= shown.y0 - 1.0
        && anchor.1 <= shown.y1 + 1.0;
    if !inside {
        return Err(ObjectEditError::Refused(
            "[stale] the object at that position is not the one that was picked; click it again"
                .to_string(),
        ));
    }
    Ok(object)
}

fn open_page(
    doc: &PdfDocument<'static>,
    page_index: usize,
) -> Result<pdfium_render::prelude::PdfPage<'static>, ObjectEditError> {
    if page_index >= usize::from(doc.pages().len()) {
        return Err(ObjectEditError::PageOutOfRange(page_index));
    }
    let index = u16::try_from(page_index).map_err(|_| ObjectEditError::PageOutOfRange(page_index))?;
    doc.pages().get(index).map_err(ObjectEditError::from)
}

fn raw_dimensions(
    page: &pdfium_render::prelude::PdfPage<'static>,
    rotation: PdfPageRenderRotation,
) -> (f32, f32) {
    unrotated_dimensions(page.width().value, page.height().value, rotation)
}

/// An object's own box, unrotated, in page points with the origin bottom-left.
fn raw_bbox(object: &PdfPageObject<'_>) -> Option<BBox> {
    let bounds = object.bounds().ok()?;
    let bbox = BBox {
        x0: bounds.left().value,
        y0: bounds.bottom().value,
        x1: bounds.right().value,
        y1: bounds.top().value,
    };
    if !bbox.x0.is_finite() || !bbox.y0.is_finite() || !bbox.x1.is_finite() || !bbox.y1.is_finite()
    {
        return None;
    }
    Some(BBox {
        x0: bbox.x0.min(bbox.x1),
        y0: bbox.y0.min(bbox.y1),
        x1: bbox.x0.max(bbox.x1),
        y1: bbox.y0.max(bbox.y1),
    })
}

/// A drag in displayed points, as a translation in the page's own frame.
fn delta_to_raw(rotation: PdfPageRenderRotation, dx: f32, dy: f32) -> (f32, f32) {
    match rotation {
        PdfPageRenderRotation::None => (dx, dy),
        // displayed x = raw y, displayed y = raw width - raw x
        PdfPageRenderRotation::Degrees90 => (-dy, dx),
        PdfPageRenderRotation::Degrees180 => (-dx, -dy),
        // displayed x = raw height - raw y, displayed y = raw x
        PdfPageRenderRotation::Degrees270 => (dy, -dx),
    }
}

/// A box in displayed points, as a box in the page's own frame.
fn unrotate_bbox(
    bbox: BBox,
    raw_width: f32,
    raw_height: f32,
    rotation: PdfPageRenderRotation,
) -> BBox {
    let (x0, y0, x1, y1) = match rotation {
        PdfPageRenderRotation::None => (bbox.x0, bbox.y0, bbox.x1, bbox.y1),
        // Inverse of transform_bbox_for_rotation's Degrees90 arm.
        PdfPageRenderRotation::Degrees90 => (
            raw_width - bbox.y1,
            bbox.x0,
            raw_width - bbox.y0,
            bbox.x1,
        ),
        PdfPageRenderRotation::Degrees180 => (
            raw_width - bbox.x1,
            raw_height - bbox.y1,
            raw_width - bbox.x0,
            raw_height - bbox.y0,
        ),
        PdfPageRenderRotation::Degrees270 => (
            bbox.y0,
            raw_height - bbox.x1,
            bbox.y1,
            raw_height - bbox.x0,
        ),
    };
    BBox {
        x0: x0.min(x1),
        y0: y0.min(y1),
        x1: x0.max(x1),
        y1: y0.max(y1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_turns_into_the_page_frame_on_a_quarter_turn() {
        // A page turned 90 degrees clockwise: dragging right on screen is a move
        // up the page's own y axis.
        let (dx, dy) = delta_to_raw(PdfPageRenderRotation::Degrees90, 10.0, 0.0);
        assert!((dx - 0.0).abs() < 0.001, "x was {dx}");
        assert!((dy - 10.0).abs() < 0.001, "y was {dy}");
        let (dx, dy) = delta_to_raw(PdfPageRenderRotation::Degrees270, 10.0, 0.0);
        assert!((dx - 0.0).abs() < 0.001, "x was {dx}");
        assert!((dy + 10.0).abs() < 0.001, "y was {dy}");
        let (dx, dy) = delta_to_raw(PdfPageRenderRotation::Degrees180, 3.0, -4.0);
        assert!((dx + 3.0).abs() < 0.001 && (dy - 4.0).abs() < 0.001);
    }

    #[test]
    fn a_box_survives_a_turn_and_comes_back() {
        let raw = BBox { x0: 10.0, y0: 20.0, x1: 40.0, y1: 60.0 };
        for rotation in [
            PdfPageRenderRotation::None,
            PdfPageRenderRotation::Degrees90,
            PdfPageRenderRotation::Degrees180,
            PdfPageRenderRotation::Degrees270,
        ] {
            let (w, h) = (612.0, 792.0);
            let shown = transform_bbox_for_rotation(raw, w, h, rotation);
            let back = unrotate_bbox(shown, w, h, rotation);
            assert!((back.x0 - raw.x0).abs() < 0.01, "{rotation:?} x0 {}", back.x0);
            assert!((back.y0 - raw.y0).abs() < 0.01, "{rotation:?} y0 {}", back.y0);
            assert!((back.x1 - raw.x1).abs() < 0.01, "{rotation:?} x1 {}", back.x1);
            assert!((back.y1 - raw.y1).abs() < 0.01, "{rotation:?} y1 {}", back.y1);
        }
    }

    #[test]
    fn the_topmost_object_wins_and_a_refused_one_never_does() {
        let objects = vec![
            PageObject {
                index: 0,
                kind: ObjectKind::Path,
                bbox: BBox { x0: 0.0, y0: 0.0, x1: 500.0, y1: 700.0 },
                refusal: None,
            },
            PageObject {
                index: 1,
                kind: ObjectKind::Image,
                bbox: BBox { x0: 100.0, y0: 100.0, x1: 200.0, y1: 200.0 },
                refusal: None,
            },
            PageObject {
                index: 2,
                kind: ObjectKind::Form,
                bbox: BBox { x0: 100.0, y0: 100.0, x1: 200.0, y1: 200.0 },
                refusal: Some("shared".to_string()),
            },
        ];
        let hit = hit_object(&objects, 150.0, 150.0).expect("a hit");
        assert_eq!(hit.index, 1, "the form is refused, so the picture under it wins");
        let hit = hit_object(&objects, 400.0, 400.0).expect("a hit");
        assert_eq!(hit.index, 0, "only the big shape covers that point");
        assert!(hit_object(&objects, 900.0, 900.0).is_none());
    }
}
