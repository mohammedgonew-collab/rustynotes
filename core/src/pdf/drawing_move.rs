//! Moving a drawing by editing the page's content stream directly.
//!
//! The drawing's own operators are wrapped in `q 1 0 0 1 u v cm … Q`. Nothing
//! else is rewritten, so paint order, colours, spacing and resources stay as
//! they were. `PDFium`'s content rewrite is not used here: it drops and recolours
//! other things on the page (`docs/pdfium-rewrite-damage.md`).
//!
//! The changed stream is always written as a new object and `/Resources` is never
//! touched, so a stream or dictionary shared with another page stays as it was.
//!
//! All boxes here are in unrotated page space.

use std::fmt::Write as _;

use lopdf::{Document, Object, ObjectId, Stream};
use pdfium_render::prelude::{PdfPageObjectsCommon, PdfRenderConfig};
use thiserror::Error;

use crate::model::BBox;
use crate::pdf::pictures::{
    apply, as_dict, concat, content_entries, entry_bytes, is_form, is_image, last_six, next_token,
    page_box_key, page_id_of, page_resources, page_rotation, read_inline_image, resolve, unit_box,
    user_to_displayed, xobjects, ContentEntry, Tok, IDENTITY,
};

const OPEN: &str = "q 1 0 0 1 ";
const RENDER_WIDTH: i32 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrawingKind {
    Path,
    Image,
    InlineImage,
    Form,
}

/// One drawing as the selection read saw it, and the identity a move checks.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Drawing {
    /// Position among the page's drawings, in paint order.
    pub index: usize,
    pub kind: DrawingKind,
    pub bbox: BBox,
    /// The transform in force where it is painted.
    pub matrix: [f32; 6],
    /// Why it cannot be moved, when it cannot.
    pub refusal: Option<String>,
    #[serde(skip)]
    span: (usize, usize),
    #[serde(skip)]
    clip: Clip,
    /// How far paint can reach past `bbox`: half a stroke, rounded up.
    #[serde(skip)]
    reach: f32,
}

#[derive(Debug, Clone)]
pub struct MoveReport {
    pub warnings: Vec<String>,
    /// The drawing as it now stands: what a further move, or the undo, picks.
    pub drawing: Drawing,
}

#[derive(Debug, Error)]
pub enum DrawingError {
    #[error("{0}")]
    Refused(String),
    #[error("pdf: {0}")]
    Pdf(String),
}

fn pdf<E: std::fmt::Display>(err: E) -> DrawingError {
    DrawingError::Pdf(err.to_string())
}

fn refused<T>(why: impl Into<String>) -> Result<T, DrawingError> {
    Err(DrawingError::Refused(why.into()))
}

#[derive(Debug, Clone, Copy, Default)]
enum Clip {
    #[default]
    None,
    Rect(BBox),
    /// Not a single upright rectangle, so containment cannot be checked exactly.
    Unknown,
}

#[derive(Clone, Copy)]
struct State {
    ctm: [f32; 6],
    clip: Clip,
    line_width: f32,
    fill_pattern: bool,
    stroke_pattern: bool,
    soft_mask: bool,
    text_clips: bool,
}

#[derive(Default)]
struct Path {
    start: Option<usize>,
    points: Vec<(f32, f32)>,
    rects: usize,
    segments: usize,
    clips: bool,
    interrupted: bool,
}

fn bounds(points: &[(f32, f32)], ctm: [f32; 6]) -> BBox {
    let mut b = BBox { x0: f32::MAX, y0: f32::MAX, x1: f32::MIN, y1: f32::MIN };
    for &(x, y) in points {
        let (x, y) = apply(ctm, x, y);
        b = BBox { x0: b.x0.min(x), y0: b.y0.min(y), x1: b.x1.max(x), y1: b.y1.max(y) };
    }
    b
}

fn start_of(token: &Tok<'_>) -> usize {
    match token {
        Tok::Number { start, .. } | Tok::Name { start, .. } | Tok::Op { start, .. } | Tok::Other { start, .. } => *start,
    }
}

/// The page's streams as a reader runs them, one after another, with where each lies.
fn joined(doc: &Document, page_id: ObjectId) -> Result<(Vec<u8>, Vec<(usize, usize)>), DrawingError> {
    let mut data = Vec::new();
    let mut parts = Vec::new();
    for entry in content_entries(doc, page_id) {
        let Some(bytes) = entry_bytes(doc, &entry) else {
            return refused("[unreadable] part of this page's content could not be read");
        };
        let start = data.len();
        data.extend_from_slice(&bytes);
        parts.push((start, data.len()));
        data.push(b'\n');
    }
    Ok((data, parts))
}

fn scan(doc: &Document, page_id: ObjectId, data: &[u8]) -> Vec<Drawing> {
    let resources = page_resources(doc, page_id);
    let mut state = State {
        ctm: IDENTITY,
        clip: Clip::None,
        line_width: 1.0,
        fill_pattern: false,
        stroke_pattern: false,
        soft_mask: false,
        text_clips: false,
    };
    let mut stack = Vec::new();
    let mut operands: Vec<Tok<'_>> = Vec::new();
    let mut path = Path::default();
    let mut text_clip_pending = false;
    let mut found: Vec<Drawing> = Vec::new();
    let mut cursor = 0;
    while let Some(token) = next_token(data, &mut cursor) {
        let Tok::Op { op, start, end } = token else {
            operands.push(token);
            continue;
        };
        let first = operands.first().map_or(start, start_of);
        let n: Vec<f32> = operands
            .iter()
            .filter_map(|t| if let Tok::Number { value, .. } = t { Some(*value) } else { None })
            .collect();
        let name = operands.last().and_then(|t| if let Tok::Name { name, start, .. } = t { Some((*name, *start)) } else { None });
        let mut push = |kind, bbox, span, state: &State, reach, refusal: Option<&str>| {
            let soft = state.soft_mask.then_some("[soft_mask] a soft mask on the page is in force here, and it would stay behind");
            found.push(Drawing {
                index: found.len(),
                kind,
                bbox,
                matrix: state.ctm,
                refusal: refusal.or(soft).map(str::to_string),
                span,
                clip: state.clip,
                reach,
            });
        };
        match op {
            b"m" | b"l" | b"c" | b"v" | b"y" | b"h" | b"re" => {
                path.start.get_or_insert(first);
                if op == b"re" && n.len() >= 4 {
                    let [x, y, w, h] = [n[n.len() - 4], n[n.len() - 3], n[n.len() - 2], n[n.len() - 1]];
                    path.points.extend([(x, y), (x + w, y), (x, y + h), (x + w, y + h)]);
                    path.rects += 1;
                } else {
                    path.points.extend(n.chunks_exact(2).map(|p| (p[0], p[1])));
                    path.segments += 1;
                }
            }
            b"W" | b"W*" => path.clips = true,
            b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                let done = std::mem::take(&mut path);
                if let (Some(from), false) = (done.start, done.points.is_empty()) {
                    let bbox = bounds(&done.points, state.ctm);
                    let strokes = matches!(op, b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*");
                    let fills = !matches!(op, b"S" | b"s" | b"n");
                    let scale = state.ctm[0].hypot(state.ctm[1]).max(state.ctm[2].hypot(state.ctm[3]));
                    let reach = if strokes { state.line_width * scale } else { 0.0 };
                    if op != b"n" {
                        let why = if done.clips {
                            Some("[clip_path] this shape also clips what is drawn after it")
                        } else if done.interrupted {
                            Some("[unusual] this shape is written in a way this editor does not take apart")
                        } else if (fills && state.fill_pattern) || (strokes && state.stroke_pattern) {
                            Some("[pattern] this shape is filled with a pattern that would not move with it")
                        } else {
                            None
                        };
                        push(DrawingKind::Path, bbox, (from, end), &state, reach, why);
                    }
                    if done.clips {
                        let upright = (state.ctm[1] == 0.0 && state.ctm[2] == 0.0) || (state.ctm[0] == 0.0 && state.ctm[3] == 0.0);
                        state.clip = match (state.clip, done.rects == 1 && done.segments == 0 && upright) {
                            (Clip::None, true) => Clip::Rect(bbox),
                            (Clip::Rect(c), true) => Clip::Rect(BBox {
                                x0: c.x0.max(bbox.x0),
                                y0: c.y0.max(bbox.y0),
                                x1: c.x1.min(bbox.x1),
                                y1: c.y1.min(bbox.y1),
                            }),
                            _ => Clip::Unknown,
                        };
                    }
                }
            }
            _ => {
                if path.start.is_some() {
                    path.interrupted = true;
                }
                match op {
                    b"q" => stack.push(state),
                    b"Q" => state = stack.pop().unwrap_or(state),
                    b"cm" => {
                        if let Some(matrix) = last_six(&operands) {
                            state.ctm = concat(matrix, state.ctm);
                        }
                    }
                    b"w" => state.line_width = n.last().copied().unwrap_or(state.line_width),
                    b"g" | b"rg" | b"k" | b"cs" => state.fill_pattern = false,
                    b"G" | b"RG" | b"K" | b"CS" => state.stroke_pattern = false,
                    b"scn" => state.fill_pattern = name.is_some(),
                    b"SCN" => state.stroke_pattern = name.is_some(),
                    b"gs" => {
                        let gs = name.zip(resources).and_then(|((name, _), r)| {
                            let states = as_dict(doc, r.get(b"ExtGState").ok()?)?;
                            as_dict(doc, states.get(name).ok()?)
                        });
                        if let Some(gs) = gs {
                            if let Ok(mask) = gs.get(b"SMask") {
                                state.soft_mask = resolve(doc, mask).as_name().ok() != Some(b"None");
                            }
                            if let Ok(width) = gs.get(b"LW").and_then(Object::as_float) {
                                state.line_width = width;
                            }
                        }
                    }
                    b"Tr" => state.text_clips = n.last().is_some_and(|mode| *mode >= 4.0),
                    b"Tj" | b"TJ" | b"'" | b"\"" => text_clip_pending |= state.text_clips,
                    b"ET" => {
                        if std::mem::take(&mut text_clip_pending) {
                            state.clip = Clip::Unknown;
                        }
                    }
                    b"BI" => {
                        let inline_end = read_inline_image(data, end).end;
                        push(DrawingKind::InlineImage, unit_box(state.ctm), (start, inline_end), &state, 0.0,
                            Some("[inline_image] pictures written inside the page stream are not moved yet"));
                        cursor = inline_end;
                    }
                    b"Do" => {
                        let target = name.and_then(|(name, from)| {
                            let id = xobjects(doc, resources)?.get(name).ok()?.as_reference().ok()?;
                            Some((doc.get_object(id).ok()?, from))
                        });
                        if let Some((object, from)) = target {
                            if is_image(object) {
                                push(DrawingKind::Image, unit_box(state.ctm), (from, end), &state, 0.0, None);
                            } else if is_form(object) {
                                push(DrawingKind::Form, form_box(object, state.ctm), (from, end), &state, 0.0,
                                    Some("[form] forms are not moved yet"));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        operands.clear();
    }
    found
}

fn form_box(object: &Object, ctm: [f32; 6]) -> BBox {
    let numbers = |key: &[u8]| -> Option<Vec<f32>> {
        let items = object.as_stream().ok()?.dict.get(key).ok()?.as_array().ok()?;
        Some(items.iter().filter_map(|i| i.as_float().ok()).collect())
    };
    let ctm = numbers(b"Matrix")
        .and_then(|m| <[f32; 6]>::try_from(m).ok())
        .map_or(ctm, |m| concat(m, ctm));
    match numbers(b"BBox").as_deref() {
        Some(&[x0, y0, x1, y1]) => bounds(&[(x0, y0), (x1, y0), (x0, y1), (x1, y1)], ctm),
        _ => unit_box(ctm),
    }
}

/// The page's drawings, as a selection is made from them.
///
/// # Errors
///
/// When the page does not exist or its content cannot be read.
pub fn drawings_on_page(bytes: &[u8], page_index: usize) -> Result<Vec<Drawing>, DrawingError> {
    let doc = Document::load_mem(bytes).map_err(pdf)?;
    let page_id = page_id_of(&doc, page_index).map_err(pdf)?;
    Ok(scan(&doc, page_id, &joined(&doc, page_id)?.0))
}

fn is_signed(doc: &Document) -> bool {
    doc.objects.values().any(|object| {
        object.as_dict().is_ok_and(|d| {
            d.has(b"ByteRange") || d.get(b"V").and_then(Object::as_dict).is_ok_and(|v| v.has(b"ByteRange"))
        })
    })
}

fn contains(outer: BBox, inner: BBox) -> bool {
    inner.x0 >= outer.x0 - 1.0 && inner.y0 >= outer.y0 - 1.0 && inner.x1 <= outer.x1 + 1.0 && inner.y1 <= outer.y1 + 1.0
}

fn overlaps(a: BBox, b: BBox) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

/// Five decimals, without a tail of zeroes.
fn number(value: f32) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".to_string() } else { text.to_string() }
}

/// Wraps `data[from..to]` in a translation. A wrapper that already holds exactly
/// this drawing is adjusted instead, so repeated nudges never nest, and one that
/// comes back to zero is removed.
/// `matrix` is the drawing's own, to judge "zero" in page points: a picture's local
/// unit is its whole width.
fn translate(data: &[u8], (from, to): (usize, usize), u: f32, v: f32, matrix: [f32; 6]) -> (usize, usize, Vec<u8>) {
    let body = &data[from..to];
    let existing = (|| {
        let head = data[..from].strip_suffix(b" cm\n")?;
        let at = head.windows(OPEN.len()).rposition(|w| w == OPEN.as_bytes())?;
        let mut pair = std::str::from_utf8(&head[at + OPEN.len()..]).ok()?.split(' ').map(str::parse::<f32>);
        let (e, f) = (pair.next()?.ok()?, pair.next()?.ok()?);
        (pair.next().is_none() && data[to..].starts_with(b"\nQ")).then_some((at, to + 2, e, f))
    })();
    let (start, end, u, v) = match existing {
        Some((start, end, e, f)) => (start, end, e + u, f + v),
        None => (from, to, u, v),
    };
    let [a, b, c, d, ..] = matrix;
    if (u * a + v * c).abs() < 0.005 && (u * b + v * d).abs() < 0.005 {
        return (start, end, body.to_vec());
    }
    let mut out = String::new();
    let _ = write!(out, "{OPEN}{} {} cm\n", number(u), number(v));
    let mut out = out.into_bytes();
    out.extend_from_slice(body);
    out.extend_from_slice(b"\nQ");
    (start, end, out)
}

/// Moves one drawing by a delta in displayed page points and returns the new file.
///
/// `picked` is what [`drawings_on_page`] returned. Its kind, box and matrix must
/// still match, or nothing moves.
///
/// # Errors
///
/// [`DrawingError::Refused`] names why nothing was moved. `bytes` is never altered.
pub fn move_drawing(
    bytes: &[u8],
    page_index: usize,
    picked: &Drawing,
    dx: f32,
    dy: f32,
) -> Result<(Vec<u8>, MoveReport), DrawingError> {
    if !dx.is_finite() || !dy.is_finite() || (dx.abs() < 0.01 && dy.abs() < 0.01) {
        return refused("[bad_move] that is not a move");
    }
    let mut doc = Document::load_mem(bytes).map_err(pdf)?;
    if is_signed(&doc) {
        return refused("[signed] this file is digitally signed, and any change would break the signature");
    }
    let page_id = page_id_of(&doc, page_index).map_err(pdf)?;
    if doc.get_pages().values().filter(|id| **id == page_id).count() > 1 {
        return refused("[shared_page] this page is used twice in the file, so moving here would move it there too");
    }
    let (data, parts) = joined(&doc, page_id)?;
    let near = |a: f32, b: f32, t: f32| (a - b).abs() <= t;
    let Some(drawing) = scan(&doc, page_id, &data).into_iter().nth(picked.index).filter(|d| {
        let (a, b) = (d.bbox, picked.bbox);
        d.kind == picked.kind
            && near(a.x0, b.x0, 0.5) && near(a.y0, b.y0, 0.5) && near(a.x1, b.x1, 0.5) && near(a.y1, b.y1, 0.5)
            && d.matrix.iter().zip(picked.matrix).all(|(x, y)| near(*x, y, 1e-3))
    }) else {
        return refused("[stale] that drawing is not where it was picked; select it again");
    };
    if let Some(why) = drawing.refusal {
        return refused(why);
    }
    // displayed delta to page delta
    let rotation = page_rotation(&doc, page_id);
    let (px, py) = match rotation {
        90 => (-dy, dx),
        180 => (-dx, -dy),
        270 => (dy, -dx),
        _ => (dx, dy),
    };
    let old = drawing.bbox;
    let new = BBox { x0: old.x0 + px, y0: old.y0 + py, x1: old.x1 + px, y1: old.y1 + py };

    let rect = |[a, b, c, d]: [f32; 4]| BBox { x0: a.min(c), y0: b.min(d), x1: a.max(c), y1: b.max(d) };
    let media = rect(page_box_key(&doc, page_id, b"MediaBox"));
    let crop = rect(page_box_key(&doc, page_id, b"CropBox"));
    let page = BBox { x0: media.x0.max(crop.x0), y0: media.y0.max(crop.y0), x1: media.x1.min(crop.x1), y1: media.y1.min(crop.y1) };
    // one that was already off the page may be moved back to where it was
    if !overlaps(new, page) && overlaps(old, page) {
        return refused("[off_page] that would take it entirely off the page");
    }
    match drawing.clip {
        Clip::None => {}
        // a clip around the whole page hides nothing the page edge does not
        Clip::Rect(clip) if contains(clip, page) => {}
        Clip::Rect(clip) if contains(clip, old) && contains(clip, new) => {}
        Clip::Rect(clip) => {
            return refused(format!(
                "[clipped] the clip from {:.0},{:.0} to {:.0},{:.0} would cut it differently there",
                clip.x0, clip.y0, clip.x1, clip.y1
            ));
        }
        Clip::Unknown => return refused("[clip_unknown] it sits under a clip that is not a rectangle, so the move cannot be checked"),
    }

    let mut warnings = Vec::new();
    let outside = (page.x0 - new.x0).max(new.x1 - page.x1).max(page.y0 - new.y0).max(new.y1 - page.y1);
    if outside > 0.5 {
        warnings.push(format!("[overhang] {outside:.0} points of it now fall outside the page"));
    }
    for note in doc.get_page_annotations(page_id).map_err(pdf)? {
        let over = note.get(b"Rect").and_then(Object::as_array).ok().is_some_and(|r| {
            let r: Vec<f32> = r.iter().filter_map(|i| i.as_float().ok()).collect();
            <[f32; 4]>::try_from(r).is_ok_and(|r| overlaps(rect(r), old))
        });
        if over {
            let kind = note.get(b"Subtype").and_then(Object::as_name).map_or_else(|_| "?".into(), |n| String::from_utf8_lossy(n).into_owned());
            warnings.push(format!("[annotation] a {kind} annotation over it stays where it is"));
        }
    }

    // page delta to the drawing's own space
    let [a, b, c, d, ..] = drawing.matrix;
    let det = a * d - b * c;
    if det.abs() < 1e-9 {
        return refused("[flat] that drawing has no size to move");
    }
    let (u, v) = ((px * d - py * c) / det, (py * a - px * b) / det);

    let (from, to) = drawing.span;
    let Some(which) = parts.iter().position(|(s, e)| *s <= from && to <= *e) else {
        return refused("[split] that drawing is written across two content streams");
    };
    let (part_start, part_end) = parts[which];
    let (start, end, text) = translate(&data[part_start..part_end], (from - part_start, to - part_start), u, v, drawing.matrix);
    let mut content = data[part_start..part_end].to_vec();
    content.splice(start..end, text);
    let mut after = data.clone();
    after.splice(part_start..part_end, content.iter().copied());
    let Some(drawing_after) = scan(&doc, page_id, &after).into_iter().nth(picked.index) else {
        return refused("[unusual] the rewritten page does not read back, so nothing was written");
    };
    let mut stream = Stream::new(lopdf::Dictionary::new(), content);
    stream.compress().map_err(pdf)?;
    let new_id = doc.add_object(stream);

    // A new /Contents value on this page only; the old objects are left as they were.
    let mut entries = Vec::new();
    for entry in content_entries(&doc, page_id) {
        match entry {
            ContentEntry::Object(id) => entries.push(Object::Reference(id)),
            ContentEntry::Direct(_) => return refused("[unusual] this page keeps its content in a form this editor does not rewrite"),
        }
    }
    entries[which] = Object::Reference(new_id);
    let contents = if entries.len() == 1 { entries.remove(0) } else { Object::Array(entries) };
    doc.get_object_mut(page_id).and_then(Object::as_dict_mut).map_err(pdf)?.set("Contents", contents);
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(pdf)?;

    let grown = |b: BBox| {
        let r = drawing.reach + 1.0;
        BBox { x0: b.x0 - r, y0: b.y0 - r, x1: b.x1 + r, y1: b.y1 + r }
    };
    check_candidate(bytes, &out, page_index, &[grown(old), grown(new)])?;
    Ok((out, MoveReport { warnings, drawing: drawing_after }))
}

/// The gate before a moved file may reach the disk.
///
/// Every object other than the edited page's dictionary is unchanged, every page
/// keeps its text and object count, and the edited page renders the same outside
/// `moved` (unrotated page space).
///
/// # Errors
///
/// [`DrawingError::Refused`] when the candidate changes anything else.
pub fn check_candidate(before: &[u8], after: &[u8], page_index: usize, moved: &[BBox]) -> Result<(), DrawingError> {
    let old = Document::load_mem(before).map_err(pdf)?;
    let new = Document::load_mem(after).map_err(pdf)?;
    let page_id = page_id_of(&old, page_index).map_err(pdf)?;
    for (id, was) in &old.objects {
        let is = new.objects.get(id);
        let same = match (was, is) {
            _ if matches!(was.type_name(), Ok(b"XRef" | b"ObjStm")) => true,
            (Object::Stream(a), Some(Object::Stream(b))) => a.dict == b.dict && a.content == b.content,
            (Object::Dictionary(a), Some(Object::Dictionary(b))) if *id == page_id => {
                a.len() == b.len() && a.iter().all(|(k, v)| k.as_slice() == b"Contents" || b.get(k).ok() == Some(v))
            }
            _ => is == Some(was),
        };
        if !same {
            return refused(format!("[changed] object {} {} would change, so nothing was written", id.0, id.1));
        }
    }

    let pdfium = crate::pdf::shared_pdfium().map_err(pdf)?;
    let a = pdfium.load_pdf_from_byte_slice(before, None).map_err(pdf)?;
    let b = pdfium.load_pdf_from_byte_slice(after, None).map_err(pdf)?;
    if a.pages().len() != b.pages().len() {
        return refused("[pages] the page count would change, so nothing was written");
    }
    for index in 0..a.pages().len() {
        let (p, q) = (a.pages().get(index).map_err(pdf)?, b.pages().get(index).map_err(pdf)?);
        if p.text().map_err(pdf)?.all() != q.text().map_err(pdf)?.all() || p.objects().len() != q.objects().len() {
            return refused(format!("[content] page {} would lose or change content, so nothing was written", index + 1));
        }
        if usize::from(index) != page_index {
            continue;
        }
        let config = PdfRenderConfig::new().set_target_width(RENDER_WIDTH);
        let (was, is) = (p.render_with_config(&config).map_err(pdf)?, q.render_with_config(&config).map_err(pdf)?);
        let (width, height) = (was.width() as usize, was.height() as usize);
        let (was, is) = (was.as_rgba_bytes(), is.as_rgba_bytes());
        if was.len() != is.len() {
            return refused("[render] the page would change size, so nothing was written");
        }
        let rect = |[a, b, c, d]: [f32; 4]| [a.min(c), b.min(d), a.max(c), b.max(d)];
        let (media, crop) = (rect(page_box_key(&old, page_id, b"MediaBox")), rect(page_box_key(&old, page_id, b"CropBox")));
        let shown = [media[0].max(crop[0]), media[1].max(crop[1]), media[2].min(crop[2]), media[3].min(crop[3])];
        let scale = width as f32 / p.width().value;
        let masks: Vec<[f32; 4]> = moved
            .iter()
            .map(|m| {
                let d = user_to_displayed(page_rotation(&old, page_id), shown, *m);
                let top = p.height().value;
                [d.x0 * scale - 2.0, (top - d.y1) * scale - 2.0, d.x1 * scale + 2.0, (top - d.y0) * scale + 2.0]
            })
            .collect();
        let stray = (0..width * height).any(|i| {
            let (x, y) = ((i % width) as f32, (i / width) as f32);
            was[i * 4..i * 4 + 3] != is[i * 4..i * 4 + 3]
                && !masks.iter().any(|m| x >= m[0] && x <= m[2] && y >= m[1] && y <= m[3])
        });
        if stray {
            return refused("[pixels] something outside the moved drawing would look different, so nothing was written");
        }
    }
    Ok(())
}
