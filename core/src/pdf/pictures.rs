//! Pictures already inside a page: taking one out, and moving one.
//!
//! A handout carries its diagrams as image XObjects that a page's content stream
//! paints with a `Do` operator. This module edits that content stream directly,
//! so a removed picture is gone from the page rather than hidden: its painting
//! operator is deleted, the bytes that drew it are dropped, and nothing is left
//! behind that a reader could select, copy or stumble on.
//!
//! Two things can be asked of a picture:
//!
//! * **Remove.** The `Do` that paints it is cut out of the stream. Every other
//!   operator is left byte-for-byte where it was, which matters because a `cm`
//!   earlier in the same `q` block also positions whatever is drawn after it.
//! * **Move.** The same cut, then a new content stream appended to the page that
//!   paints the same image object at the new place, at the size it had unless a
//!   size is given.
//!
//! A picture that cannot be taken out of the stream safely, or that is drawn by
//! something this module does not rewrite (a pattern, a shading, a form too deep
//! to clone), is covered instead: a filled rectangle in the page's own background
//! colour, sampled from a render of the page, appended last so it paints on top.
//! That path never refuses. The only refusal is a page with no picture at the
//! requested place.
//!
//! Shared objects are the trap. The handouts this app opens keep one resource
//! dictionary for every page and reuse a single image object where a diagram
//! repeats, so writing into a stream or a form that several pages draw would
//! change every one of them. Every write here is copy-on-write: a stream or form
//! that is used more than once is cloned for the page being edited and the page
//! is pointed at the clone, leaving the other pages on the original.
//!
//! Nothing is written until the result is checked. The candidate file is compared
//! against the original: page count and boxes, every page's text, the annotations,
//! the form fields, and a render of every page in which the pixels outside the
//! picture's own rectangle must be identical. A candidate that fails any of those
//! checks is thrown away and the file on disk is left as it was.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::export;
use crate::model::BBox;
use crate::pdf::Document as Rendered;

/// How a picture left the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalMethod {
    /// Its painting operator was cut out of the content stream.
    StreamEdit,
    /// It is still painted, but covered by the page's own background colour.
    BackgroundCover,
}

/// Which picture to act on: the image object, and which of its draws on the page.
///
/// A page can paint the same image object more than once, so the draw index says
/// which one. The index is the one [`pictures_on_page`] returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureRef {
    /// Zero-based page index.
    pub page_index: usize,
    /// The image XObject's object id, or `None` for a picture painted inline.
    pub object: Option<ObjectId>,
    /// Which draw of that object on this page, or which inline picture, zero-based.
    pub draw: usize,
}

/// Where a moved picture should end up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveTarget {
    /// Zero-based destination page index.
    pub page_index: usize,
    /// Destination box in PDF points on the displayed page, or `None` to keep
    /// the picture's size and put it back at the coordinates it had.
    pub bbox: Option<BBox>,
}

/// A picture drawn on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct PagePicture {
    /// Zero-based page index.
    pub page_index: usize,
    /// Where it is painted, in PDF points on the displayed page.
    pub bbox: BBox,
    /// The image's pixel width.
    pub width_px: u32,
    /// The image's pixel height.
    pub height_px: u32,
    /// The image XObject's object id, or `None` when the page paints it inline.
    pub object: Option<ObjectId>,
    /// Resource name the page paints it under; empty for an inline picture.
    pub resource_name: String,
    /// Which draw of this object on this page, zero-based.
    pub draw: usize,
    /// The form XObject it is painted from, when it is not the page's own stream.
    pub in_form: Option<ObjectId>,
}

/// What a removal or a move did.
#[derive(Debug, Clone, PartialEq)]
pub struct PictureReport {
    /// The picture that was acted on, or `None` for an inline picture.
    pub object: Option<ObjectId>,
    /// The page it was taken from.
    pub page_index: usize,
    /// The page it now paints on; the same page for a removal.
    pub landed_on: usize,
    /// How it left the page it was taken from.
    pub method: RemovalMethod,
    /// Where it was, in PDF points on the displayed page.
    pub from: BBox,
    /// Where it now is, or `None` for a removal.
    pub to: Option<BBox>,
    /// Whether the image object itself was dropped from the file.
    pub object_dropped: bool,
    /// Pages whose rendered pixels were compared during verification.
    pub pages_checked: usize,
    /// Pixels that differed outside the picture's own rectangle; always zero.
    pub stray_pixel_changes: u64,
}

/// Errors from the picture operations.
#[derive(Debug, thiserror::Error)]
pub enum PictureError {
    /// The page index is outside the document.
    #[error("page index {0} out of range")]
    PageOutOfRange(usize),
    /// There is no picture at the requested place.
    #[error("no picture at that place on page {0}")]
    NoPicture(usize),
    /// The PDF could not be read or written.
    #[error("pdf error: {0}")]
    Pdf(String),
    /// Reading or writing the file failed.
    #[error("could not read file: {0}")]
    Io(#[from] std::io::Error),
    /// The candidate failed a check and the file was left alone.
    #[error("verification failed: {0}")]
    Verification(String),
    /// The replacement image could not be used.
    #[error("image could not be used: {0}")]
    Image(String),
    /// A copy of the file could not be kept, so it was left alone.
    #[error("{0}")]
    Backup(#[from] crate::safety::BackupError),
}

// ---------------------------------------------------------------------------
// Content stream tokens
// ---------------------------------------------------------------------------

pub(crate) const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// How deep a chain of form XObjects may nest before the scan stops descending.
const MAX_FORM_DEPTH: u8 = 6;

/// One token, with the byte range it occupied in the stream.
///
/// The range is what lets an edit cut exactly one operator out without touching
/// a byte of its neighbours.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tok<'a> {
    Number { value: f32, start: usize, end: usize },
    Name { name: &'a [u8], start: usize, end: usize },
    Op { op: &'a [u8], start: usize, end: usize },
    Other { start: usize, end: usize },
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | 0)
}

fn is_delimiter(byte: u8) -> bool {
    matches!(byte, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

/// Reads the next token, skipping whitespace and comments.
pub(crate) fn next_token<'a>(data: &'a [u8], cursor: &mut usize) -> Option<Tok<'a>> {
    while *cursor < data.len() {
        let byte = data[*cursor];
        if is_space(byte) {
            *cursor += 1;
            continue;
        }
        if byte == b'%' {
            while *cursor < data.len() && data[*cursor] != b'\n' && data[*cursor] != b'\r' {
                *cursor += 1;
            }
            continue;
        }
        break;
    }
    let start = *cursor;
    if start >= data.len() {
        return None;
    }
    let byte = data[start];
    match byte {
        b'(' => {
            // A literal string: skip it whole, honouring escapes and nesting.
            let mut depth = 1usize;
            let mut index = start + 1;
            while index < data.len() && depth > 0 {
                match data[index] {
                    b'\\' => index += 2,
                    b'(' => {
                        depth += 1;
                        index += 1;
                    }
                    b')' => {
                        depth -= 1;
                        index += 1;
                    }
                    _ => index += 1,
                }
            }
            *cursor = index.min(data.len());
            Some(Tok::Other { start, end: *cursor })
        }
        b'<' if data.get(start + 1) == Some(&b'<') => {
            // A dictionary: skip to its matching close.
            let mut depth = 0i32;
            let mut index = start;
            while index < data.len() {
                if data.get(index) == Some(&b'<') && data.get(index + 1) == Some(&b'<') {
                    depth += 1;
                    index += 2;
                    continue;
                }
                if data.get(index) == Some(&b'>') && data.get(index + 1) == Some(&b'>') {
                    depth -= 1;
                    index += 2;
                    if depth <= 0 {
                        break;
                    }
                    continue;
                }
                index += 1;
            }
            *cursor = index.min(data.len());
            Some(Tok::Other { start, end: *cursor })
        }
        b'<' => {
            let mut index = start + 1;
            while index < data.len() && data[index] != b'>' {
                index += 1;
            }
            *cursor = (index + 1).min(data.len());
            Some(Tok::Other { start, end: *cursor })
        }
        b'/' => {
            let mut index = start + 1;
            while index < data.len() && !is_space(data[index]) && !is_delimiter(data[index]) {
                index += 1;
            }
            *cursor = index;
            Some(Tok::Name { name: &data[start + 1..index], start, end: index })
        }
        b'[' | b']' | b'{' | b'}' | b')' | b'>' => {
            *cursor = start + 1;
            Some(Tok::Other { start, end: *cursor })
        }
        _ => {
            let mut index = start;
            while index < data.len() && !is_space(data[index]) && !is_delimiter(data[index]) {
                index += 1;
            }
            if index == start {
                index = start + 1;
            }
            *cursor = index;
            let word = &data[start..index];
            if let Some(value) = parse_number(word) {
                return Some(Tok::Number { value, start, end: index });
            }
            Some(Tok::Op { op: word, start, end: index })
        }
    }
}

fn parse_number(word: &[u8]) -> Option<f32> {
    if word.is_empty() {
        return None;
    }
    let text = std::str::from_utf8(word).ok()?;
    let trimmed = text.trim_start_matches(['+', '-', '.']);
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    text.parse::<f32>().ok()
}

/// `matrix` applied after `ctm`, as a reader composes them.
pub(crate) fn concat(matrix: [f32; 6], ctm: [f32; 6]) -> [f32; 6] {
    [
        matrix[0] * ctm[0] + matrix[1] * ctm[2],
        matrix[0] * ctm[1] + matrix[1] * ctm[3],
        matrix[2] * ctm[0] + matrix[3] * ctm[2],
        matrix[2] * ctm[1] + matrix[3] * ctm[3],
        matrix[4] * ctm[0] + matrix[5] * ctm[2] + ctm[4],
        matrix[4] * ctm[1] + matrix[5] * ctm[3] + ctm[5],
    ]
}

pub(crate) fn apply(matrix: [f32; 6], x: f32, y: f32) -> (f32, f32) {
    (
        x * matrix[0] + y * matrix[2] + matrix[4],
        x * matrix[1] + y * matrix[3] + matrix[5],
    )
}

/// The box a unit square maps to under `matrix`, as a page-space rectangle.
pub(crate) fn unit_box(matrix: [f32; 6]) -> BBox {
    let corners = [
        apply(matrix, 0.0, 0.0),
        apply(matrix, 1.0, 0.0),
        apply(matrix, 0.0, 1.0),
        apply(matrix, 1.0, 1.0),
    ];
    let mut x0 = f32::MAX;
    let mut y0 = f32::MAX;
    let mut x1 = f32::MIN;
    let mut y1 = f32::MIN;
    for (x, y) in corners {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    BBox { x0, y0, x1, y1 }
}

pub(crate) fn last_six(operands: &[Tok<'_>]) -> Option<[f32; 6]> {
    if operands.len() < 6 {
        return None;
    }
    let tail = &operands[operands.len() - 6..];
    let mut values = [0.0f32; 6];
    for (slot, token) in values.iter_mut().zip(tail) {
        match token {
            Tok::Number { value, .. } => *slot = *value,
            _ => return None,
        }
    }
    Some(values)
}

// ---------------------------------------------------------------------------
// Document plumbing
// ---------------------------------------------------------------------------

pub(crate) fn resolve<'a>(doc: &'a Document, object: &'a Object) -> &'a Object {
    match object {
        Object::Reference(id) => doc.get_object(*id).unwrap_or(object),
        other => other,
    }
}

pub(crate) fn as_dict<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Dictionary> {
    resolve(doc, object).as_dict().ok()
}

/// A page's resource dictionary, following `/Parent` for an inherited one.
pub(crate) fn page_resources<'a>(doc: &'a Document, page_id: ObjectId) -> Option<&'a Dictionary> {
    let mut current = Some(page_id);
    let mut depth = 0;
    while let Some(id) = current {
        depth += 1;
        if depth > 32 {
            break;
        }
        let dict = doc.get_object(id).ok()?.as_dict().ok()?;
        if let Ok(value) = dict.get(b"Resources") {
            if let Some(resources) = as_dict(doc, value) {
                return Some(resources);
            }
        }
        current = dict.get(b"Parent").ok().and_then(|value| value.as_reference().ok());
    }
    None
}

/// The `/XObject` dictionary a resource dictionary points at.
pub(crate) fn xobjects<'a>(doc: &'a Document, resources: Option<&'a Dictionary>) -> Option<&'a Dictionary> {
    let resources = resources?;
    as_dict(doc, resources.get(b"XObject").ok()?)
}

fn subtype_is(object: &Object, wanted: &[u8]) -> bool {
    object
        .as_stream()
        .ok()
        .and_then(|stream| stream.dict.get(b"Subtype").ok())
        .and_then(|value| value.as_name().ok())
        .is_some_and(|name| name == wanted)
}

pub(crate) fn is_image(object: &Object) -> bool {
    subtype_is(object, b"Image")
}

pub(crate) fn is_form(object: &Object) -> bool {
    subtype_is(object, b"Form")
}

fn image_size(dict: &Dictionary) -> Option<(u32, u32)> {
    let width = dict.get(b"Width").ok()?.as_i64().ok()?;
    let height = dict.get(b"Height").ok()?.as_i64().ok()?;
    if width <= 0 || height <= 0 {
        return None;
    }
    Some((u32::try_from(width).ok()?, u32::try_from(height).ok()?))
}

fn stream_bytes(object: &Object) -> Option<Vec<u8>> {
    object.as_stream().ok()?.decompressed_content().ok()
}

/// One entry of a page's `/Contents`: an object we can rewrite, or a stream
/// written directly into the page dictionary.
#[derive(Debug, Clone)]
pub(crate) enum ContentEntry {
    Object(ObjectId),
    Direct(Vec<u8>),
}

pub(crate) fn content_entries(doc: &Document, page_id: ObjectId) -> Vec<ContentEntry> {
    let Ok(page) = doc.get_object(page_id).and_then(Object::as_dict) else {
        return Vec::new();
    };
    let Ok(contents) = page.get(b"Contents") else {
        return Vec::new();
    };
    match resolve(doc, contents) {
        Object::Stream(_) => match contents {
            Object::Reference(id) => vec![ContentEntry::Object(*id)],
            other => stream_bytes(other).map_or_else(Vec::new, |data| vec![ContentEntry::Direct(data)]),
        },
        Object::Array(items) => {
            let mut entries = Vec::new();
            for item in items {
                match item {
                    Object::Reference(id) => entries.push(ContentEntry::Object(*id)),
                    other => {
                        if let Some(data) = stream_bytes(other) {
                            entries.push(ContentEntry::Direct(data));
                        }
                    }
                }
            }
            entries
        }
        _ => Vec::new(),
    }
}

pub(crate) fn entry_bytes(doc: &Document, entry: &ContentEntry) -> Option<Vec<u8>> {
    match entry {
        ContentEntry::Object(id) => stream_bytes(doc.get_object(*id).ok()?),
        ContentEntry::Direct(data) => Some(data.clone()),
    }
}

fn inherited_number(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<i64> {
    let mut current = Some(page_id);
    let mut depth = 0;
    while let Some(id) = current {
        depth += 1;
        if depth > 32 {
            return None;
        }
        let dict = doc.get_object(id).ok()?.as_dict().ok()?;
        if let Ok(value) = dict.get(key) {
            if let Ok(number) = value.as_i64() {
                return Some(number);
            }
        }
        current = dict.get(b"Parent").ok().and_then(|value| value.as_reference().ok());
    }
    None
}

pub(crate) fn page_rotation(doc: &Document, page_id: ObjectId) -> i32 {
    inherited_number(doc, page_id, b"Rotate")
        .and_then(|degrees| i32::try_from(degrees).ok())
        .unwrap_or(0)
        .rem_euclid(360)
}

/// A page box as `[llx, lly, urx, ury]`, inherited through `/Parent`.
pub(crate) fn page_box_key(doc: &Document, page_id: ObjectId, key: &[u8]) -> [f32; 4] {
    let mut current = Some(page_id);
    let mut depth = 0;
    while let Some(id) = current {
        depth += 1;
        if depth > 32 {
            break;
        }
        let Ok(dict) = doc.get_object(id).and_then(Object::as_dict) else {
            break;
        };
        if let Ok(value) = dict.get(key) {
            if let Ok(items) = resolve(doc, value).as_array() {
                let values: Vec<f32> = items.iter().filter_map(|item| item.as_float().ok()).collect();
                if let Ok(four) = <[f32; 4]>::try_from(values.as_slice()) {
                    return four;
                }
            }
        }
        current = dict.get(b"Parent").ok().and_then(|value| value.as_reference().ok());
    }
    // A missing CropBox means the MediaBox; a missing MediaBox is not valid PDF.
    if key == b"CropBox" {
        return page_box_key(doc, page_id, b"MediaBox");
    }
    [0.0, 0.0, 595.0, 842.0]
}

// ---------------------------------------------------------------------------
// Scanning a page for pictures
// ---------------------------------------------------------------------------

/// One paint of an image, with everything an edit needs to find it again.
#[derive(Debug, Clone)]
struct Draw {
    /// `None` when the picture is painted inline, between `BI` and `EI`.
    object: Option<ObjectId>,
    draw: usize,
    bbox: BBox,
    width_px: u32,
    height_px: u32,
    resource_name: Vec<u8>,
    /// The stream the `Do` sits in: a form object, or a page content stream.
    host: ObjectId,
    /// Byte range of the `name Do` pair inside that stream.
    span: (usize, usize),
    /// Form XObjects wrapping the draw, outermost first.
    chain: Vec<ObjectId>,
}

struct Scan<'a> {
    doc: &'a Document,
    draws: Vec<Draw>,
    /// How many inline images the page paints; this version does not address them.
    inline_images: usize,
}

impl<'a> Scan<'a> {
    fn stream(
        &mut self,
        data: &[u8],
        resources: Option<&'a Dictionary>,
        start: [f32; 6],
        host: ObjectId,
        chain: &[ObjectId],
        depth: u8,
    ) {
        if depth > MAX_FORM_DEPTH {
            return;
        }
        let mut ctm = start;
        let mut stack: Vec<[f32; 6]> = Vec::new();
        let mut operands: Vec<Tok<'_>> = Vec::new();
        let mut cursor = 0;
        while let Some(token) = next_token(data, &mut cursor) {
            let (op, start, end) = match &token {
                Tok::Op { op, start, end } => (*op, *start, *end),
                other => {
                    operands.push(other.clone());
                    continue;
                }
            };
            match op {
                b"q" => stack.push(ctm),
                b"Q" => {
                    if let Some(previous) = stack.pop() {
                        ctm = previous;
                    }
                }
                b"cm" => {
                    if let Some(matrix) = last_six(&operands) {
                        ctm = concat(matrix, ctm);
                    }
                }
                b"Do" => {
                    if let Some(Tok::Name { name, start, .. }) = operands.last() {
                        self.draw(resources, name, (*start, end), ctm, host, chain, depth);
                    }
                }
                b"BI" => {
                    self.inline_images += 1;
                    let inline = read_inline_image(data, end);
                    let (payload_end, width, height) = (inline.end, inline.width, inline.height);
                    self.draws.push(Draw {
                        object: None,
                        draw: 0,
                        bbox: unit_box(ctm),
                        width_px: width,
                        height_px: height,
                        resource_name: Vec::new(),
                        host,
                        // The whole `BI ... EI`, which is self-contained: cutting it
                        // leaves the graphics state exactly as it was.
                        span: (start, payload_end),
                        chain: chain.to_vec(),
                    });
                    cursor = payload_end;
                }
                _ => {}
            }
            operands.clear();
        }
    }

    fn draw(
        &mut self,
        resources: Option<&'a Dictionary>,
        name: &[u8],
        span: (usize, usize),
        ctm: [f32; 6],
        host: ObjectId,
        chain: &[ObjectId],
        depth: u8,
    ) {
        let Some(xobjects) = xobjects(self.doc, resources) else {
            return;
        };
        let Some(id) = xobjects.get(name).ok().and_then(|value| value.as_reference().ok()) else {
            return;
        };
        let Some(object) = self.doc.get_object(id).ok() else {
            return;
        };
        if is_image(object) {
            let Some((width_px, height_px)) = object.as_stream().ok().and_then(|s| image_size(&s.dict)) else {
                return;
            };
            self.draws.push(Draw {
                object: Some(id),
                draw: 0,
                bbox: unit_box(ctm),
                width_px,
                height_px,
                resource_name: name.to_vec(),
                host,
                span,
                chain: chain.to_vec(),
            });
            return;
        }
        if !is_form(object) {
            return;
        }
        let Some(stream) = object.as_stream().ok() else {
            return;
        };
        let Ok(content) = stream.decompressed_content() else {
            return;
        };
        let form_resources = stream
            .dict
            .get(b"Resources")
            .ok()
            .and_then(|value| as_dict(self.doc, value))
            .or(resources);
        let matrix = stream
            .dict
            .get(b"Matrix")
            .ok()
            .and_then(|value| value.as_array().ok())
            .and_then(|items| {
                let values: Vec<f32> = items.iter().filter_map(|item| item.as_float().ok()).collect();
                <[f32; 6]>::try_from(values.as_slice()).ok()
            })
            .unwrap_or(IDENTITY);
        let mut nested = chain.to_vec();
        nested.push(id);
        self.stream(&content, form_resources, concat(matrix, ctm), id, &nested, depth + 1);
    }
}

/// Reads an inline image's parameters and finds where its payload ends.
///
/// `cursor` is the byte just after the `BI` operator. Returns the byte just past
/// the closing `EI`, and the pixel size when the dictionary states one.
/// An inline image's parameters and where its samples sit.
pub(crate) struct InlineImage {
    /// Byte just past the closing `EI`.
    pub(crate) end: usize,
    /// First byte of the sample data.
    data_start: usize,
    /// One past the last byte of the sample data.
    data_end: usize,
    width: u32,
    height: u32,
    /// Dictionary entries, with the long key name and the value as written.
    entries: Vec<(Vec<u8>, InlineValue)>,
}

/// A value in an inline image's dictionary, kept as the stream wrote it.
enum InlineValue {
    Number(f32),
    Name(Vec<u8>),
}

pub(crate) fn read_inline_image(data: &[u8], cursor: usize) -> InlineImage {
    let mut index = cursor;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut entries: Vec<(Vec<u8>, InlineValue)> = Vec::new();
    let mut pending: Option<Vec<u8>> = None;
    let mut data_start = data.len();
    // The dictionary ends at the `ID` operator; the samples start after the one
    // whitespace byte that follows it.
    while index < data.len() {
        let mut at = index;
        match next_token(data, &mut at) {
            Some(Tok::Op { op, end, .. }) if *op == *b"ID" => {
                data_start = if data.get(end).is_some_and(|b| is_space(*b)) { end + 1 } else { end };
                index = data_start;
                break;
            }
            Some(Tok::Name { name, .. }) => {
                if let Some(key) = pending.take() {
                    entries.push((key, InlineValue::Name(Vec::new())));
                }
                pending = Some(name.to_vec());
            }
            Some(Tok::Number { value, .. }) => {
                if let Some(key) = pending.take() {
                    match long_key(&key) {
                        Some(b"Width") => width = value.max(0.0) as u32,
                        Some(b"H") if false => {}
                        Some(b"Height") => height = value.max(0.0) as u32,
                        _ => {}
                    }
                    entries.push((key, InlineValue::Number(value)));
                }
            }
            Some(_) => pending = None,
            None => break,
        }
        index = at.max(index + 1);
    }
    // The samples run to the first whitespace-delimited `EI`.
    let mut data_end = data_start;
    while index + 1 < data.len() {
        if data[index] == b'E'
            && data[index + 1] == b'I'
            && index > 0
            && is_space(data[index - 1])
            && data.get(index + 2).map_or(true, |b| is_space(*b) || is_delimiter(*b))
        {
            data_end = index - 1;
            index += 2;
            break;
        }
        index += 1;
    }
    if data_end < data_start {
        data_end = data_start;
    }
    InlineImage { end: index.min(data.len()), data_start, data_end, width, height, entries }
}

/// The long name for an inline image's abbreviated key.
fn long_key(key: &[u8]) -> Option<&'static [u8]> {
    match key {
        b"W" => Some(b"Width"),
        b"H" => Some(b"Height"),
        b"BPC" => Some(b"BitsPerComponent"),
        b"CS" => Some(b"ColorSpace"),
        b"F" => Some(b"Filter"),
        b"IM" => Some(b"ImageMask"),
        b"I" => Some(b"Interpolate"),
        b"DP" => Some(b"DecodeParms"),
        b"D" => Some(b"Decode"),
        _ => None,
    }
}

/// Turns an inline picture into an image XObject, keeping its samples and filter
/// byte for byte so the picture does not change on the way.
fn inline_to_xobject(doc: &mut Document, host_data: &[u8], span: (usize, usize)) -> Result<ObjectId, PictureError> {
    let inline = read_inline_image(host_data, span.0 + 2);
    if inline.width == 0 || inline.height == 0 || inline.data_end <= inline.data_start {
        return Err(PictureError::Pdf("the inline picture has no usable size".to_string()));
    }
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"XObject".to_vec()));
    dict.set("Subtype", Object::Name(b"Image".to_vec()));
    for (key, value) in &inline.entries {
        let Some(long) = long_key(key) else { continue };
        match value {
            InlineValue::Number(number) => {
                if long == b"Width" || long == b"Height" || long == b"BitsPerComponent" {
                    dict.set(long.to_vec(), Object::Integer(f64::from(*number) as i64));
                }
            }
            InlineValue::Name(name) => {
                if !name.is_empty() {
                    dict.set(long.to_vec(), Object::Name(name.clone()));
                }
            }
        }
    }
    if !dict.has(b"Width") {
        dict.set("Width", Object::Integer(i64::from(inline.width)));
    }
    if !dict.has(b"Height") {
        dict.set("Height", Object::Integer(i64::from(inline.height)));
    }
    let samples = host_data[inline.data_start..inline.data_end].to_vec();
    // The samples keep whatever filter the inline image named; nothing is decoded
    // and nothing is re-encoded.
    Ok(doc.add_object(Stream::new(dict, samples)))
}

/// Every draw on one page, numbered per image object in paint order.
fn scan_page(doc: &Document, page_id: ObjectId) -> (Vec<Draw>, usize) {
    let resources = page_resources(doc, page_id);
    let mut scan = Scan { doc, draws: Vec::new(), inline_images: 0 };
    for entry in content_entries(doc, page_id) {
        let Some(data) = entry_bytes(doc, &entry) else {
            continue;
        };
        let host = match &entry {
            ContentEntry::Object(id) => *id,
            ContentEntry::Direct(_) => page_id,
        };
        scan.stream(&data, resources, IDENTITY, host, &[], 0);
    }
    let mut seen: BTreeMap<ObjectId, usize> = BTreeMap::new();
    let mut inline_seen = 0usize;
    for draw in &mut scan.draws {
        match draw.object {
            Some(id) => {
                let slot = seen.entry(id).or_insert(0);
                draw.draw = *slot;
                *slot += 1;
            }
            None => {
                draw.draw = inline_seen;
                inline_seen += 1;
            }
        }
    }
    (scan.draws, scan.inline_images)
}

pub(crate) fn page_id_of(doc: &Document, page_index: usize) -> Result<ObjectId, PictureError> {
    let key = u32::try_from(page_index).map_err(|_| PictureError::PageOutOfRange(page_index))? + 1;
    doc.get_pages().get(&key).copied().ok_or(PictureError::PageOutOfRange(page_index))
}

/// Every picture painted on a page, in paint order.
///
/// # Errors
///
/// Returns [`PictureError::PageOutOfRange`] when the index is outside the document.
pub fn pictures_on_page(doc: &Document, page_index: usize) -> Result<Vec<PagePicture>, PictureError> {
    let page_id = page_id_of(doc, page_index)?;
    let media = page_box_key(doc, page_id, b"MediaBox");
    let rotation = page_rotation(doc, page_id);
    let (draws, _) = scan_page(doc, page_id);
    Ok(draws
        .into_iter()
        .map(|draw| PagePicture {
            page_index,
            bbox: user_to_displayed(rotation, media, draw.bbox),
            width_px: draw.width_px,
            height_px: draw.height_px,
            object: draw.object,
            resource_name: String::from_utf8_lossy(&draw.resource_name).into_owned(),
            draw: draw.draw,
            in_form: draw.chain.last().copied(),
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Coordinates
// ---------------------------------------------------------------------------

/// Maps a box given in displayed page space to the unrotated user space a
/// content stream paints in.
///
/// The app hands every rectangle over in PDF points on the page as the reader
/// sees it, which is the page after `/Rotate`. A content stream knows nothing
/// about `/Rotate`, so the box has to be turned back.
fn displayed_to_user(rotation: i32, media: [f32; 4], bbox: BBox) -> BBox {
    let [llx, lly, urx, ury] = media;
    let width = urx - llx;
    let height = ury - lly;
    let turn = |dx: f32, dy: f32| -> (f32, f32) {
        match rotation {
            90 => (width - dy, dx),
            180 => (width - dx, height - dy),
            270 => (dy, height - dx),
            _ => (dx, dy),
        }
    };
    let corners = [
        turn(bbox.x0, bbox.y0),
        turn(bbox.x1, bbox.y0),
        turn(bbox.x0, bbox.y1),
        turn(bbox.x1, bbox.y1),
    ];
    let mut out = BBox { x0: f32::MAX, y0: f32::MAX, x1: f32::MIN, y1: f32::MIN };
    for (x, y) in corners {
        out.x0 = out.x0.min(x + llx);
        out.y0 = out.y0.min(y + lly);
        out.x1 = out.x1.max(x + llx);
        out.y1 = out.y1.max(y + lly);
    }
    out
}

// ---------------------------------------------------------------------------
// Editing
// ---------------------------------------------------------------------------

fn find_draw(doc: &Document, target: PictureRef) -> Result<(Draw, usize), PictureError> {
    let page_id = page_id_of(doc, target.page_index)?;
    let (draws, inline_images) = scan_page(doc, page_id);
    if let Some(draw) = draws
        .iter()
        .find(|draw| draw.object == target.object && draw.draw == target.draw)
    {
        return Ok((draw.clone(), inline_images));
    }
    Err(PictureError::NoPicture(target.page_index))
}

/// Which pages paint each form XObject, so a shared one is never edited in place.
fn form_pages(doc: &Document) -> BTreeMap<ObjectId, BTreeSet<usize>> {
    let mut map: BTreeMap<ObjectId, BTreeSet<usize>> = BTreeMap::new();
    for (number, page_id) in doc.get_pages() {
        let page_index = usize::try_from(number.saturating_sub(1)).unwrap_or(0);
        let (draws, _) = scan_page(doc, page_id);
        for draw in draws {
            for form in draw.chain {
                map.entry(form).or_default().insert(page_index);
            }
        }
    }
    map
}

/// Replaces one entry of a page's `/Contents` with a rewritten stream object.
fn replace_content_stream(doc: &mut Document, page_id: ObjectId, old: ObjectId, new: ObjectId) -> Result<(), PictureError> {
    let page = doc
        .get_object_mut(page_id)
        .map_err(|err| PictureError::Pdf(err.to_string()))?
        .as_dict_mut()
        .map_err(|err| PictureError::Pdf(err.to_string()))?;
    match page.get(b"Contents").map(|value| value.clone()) {
        Ok(Object::Reference(id)) if id == old => {
            page.set("Contents", Object::Reference(new));
        }
        Ok(Object::Array(mut items)) => {
            let mut replaced = false;
            for item in &mut items {
                if matches!(item, Object::Reference(id) if *id == old) && !replaced {
                    *item = Object::Reference(new);
                    replaced = true;
                }
            }
            page.set("Contents", Object::Array(items));
        }
        _ => return Err(PictureError::Pdf("page contents changed under the edit".to_string())),
    }
    Ok(())
}

/// Cuts `span` out of the stream `host` and points the page at the result.
///
/// A page's own content stream is always rewritten into a new object, so a
/// stream another page also draws is left alone. A form is only edited in place
/// when this page is the only one that draws it.
fn cut_span(doc: &mut Document, page_id: ObjectId, draw: &Draw, shared_forms: &BTreeMap<ObjectId, BTreeSet<usize>>) -> Result<(), PictureError> {
    let data = stream_bytes(
        doc.get_object(draw.host)
            .map_err(|err| PictureError::Pdf(err.to_string()))?,
    )
    .ok_or_else(|| PictureError::Pdf("picture stream could not be read".to_string()))?;
    let (start, end) = draw.span;
    if start >= end || end > data.len() {
        return Err(PictureError::Pdf("picture draw is outside its stream".to_string()));
    }
    let mut trimmed = Vec::with_capacity(data.len() - (end - start));
    trimmed.extend_from_slice(&data[..start]);
    trimmed.extend_from_slice(&data[end..]);

    if draw.chain.is_empty() {
        let mut stream = Stream::new(Dictionary::new(), trimmed);
        let _ = stream.compress();
        let new_id = doc.add_object(stream);
        replace_content_stream(doc, page_id, draw.host, new_id)?;
        return Ok(());
    }
    // Inside a form: only touch it when no other page draws the same form.
    let pages = shared_forms.get(&draw.host).cloned().unwrap_or_default();
    if pages.len() > 1 {
        return Err(PictureError::Pdf("the picture is inside a shared form".to_string()));
    }
    let old = doc
        .get_object(draw.host)
        .map_err(|err| PictureError::Pdf(err.to_string()))?
        .as_stream()
        .map_err(|err| PictureError::Pdf(err.to_string()))?
        .dict
        .clone();
    let mut dict = old;
    dict.remove(b"Length");
    dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    let mut stream = Stream::new(dict, trimmed);
    let _ = stream.compress();
    doc.objects.insert(draw.host, Object::Stream(stream));
    Ok(())
}

/// Appends a filled rectangle in the page's own background colour, painted last
/// so it sits over the picture.
fn cover_with_background(doc: &mut Document, page_id: ObjectId, rect: BBox, rgb: [f32; 3]) -> Result<(), PictureError> {
    let content = format!(
        "q\n{} {} {} rg\n{} {} {} {} re\nf\nQ\n",
        number(rgb[0]),
        number(rgb[1]),
        number(rgb[2]),
        number(rect.x0),
        number(rect.y0),
        number(rect.x1 - rect.x0),
        number(rect.y1 - rect.y0)
    );
    let mut stream = Stream::new(Dictionary::new(), content.into_bytes());
    let _ = stream.compress();
    let new_id = doc.add_object(stream);

    let page = doc
        .get_object_mut(page_id)
        .map_err(|err| PictureError::Pdf(err.to_string()))?
        .as_dict_mut()
        .map_err(|err| PictureError::Pdf(err.to_string()))?;
    match page.get(b"Contents").map(|value| value.clone()) {
        Ok(Object::Reference(id)) => {
            page.set("Contents", Object::Array(vec![Object::Reference(id), Object::Reference(new_id)]));
        }
        Ok(Object::Array(mut items)) => {
            items.push(Object::Reference(new_id));
            page.set("Contents", Object::Array(items));
        }
        _ => page.set("Contents", Object::Reference(new_id)),
    }
    Ok(())
}

/// Formats a number the way a content stream wants it: no exponent, no trailing noise.
fn number(value: f32) -> String {
    let rounded = (value * 1000.0).round() / 1000.0;
    if (rounded - rounded.round()).abs() < f32::EPSILON {
        format!("{}", rounded as i64)
    } else {
        let mut text = format!("{rounded:.3}");
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
        text
    }
}

/// How many times each object is referenced anywhere in the document.
fn reference_counts(doc: &Document) -> BTreeMap<ObjectId, usize> {
    let mut counts: BTreeMap<ObjectId, usize> = BTreeMap::new();
    for object in doc.objects.values() {
        let mut stack = vec![object];
        let mut guard = 0;
        while let Some(current) = stack.pop() {
            guard += 1;
            if guard > 100_000 {
                break;
            }
            match current {
                Object::Reference(id) => *counts.entry(*id).or_insert(0) += 1,
                Object::Array(items) => stack.extend(items.iter()),
                Object::Dictionary(dict) => stack.extend(dict.iter().map(|(_, value)| value)),
                Object::Stream(stream) => stack.extend(stream.dict.iter().map(|(_, value)| value)),
                _ => {}
            }
        }
    }
    counts
}

/// Drops the `/XObject` entries that name `id`, so no page can paint it again.
///
/// Only page resource dictionaries are touched. An annotation's appearance
/// stream can reference the same image, and its own resources must keep it.
fn drop_resource_entries(doc: &mut Document, id: ObjectId) {
    let mut indirect: BTreeSet<ObjectId> = BTreeSet::new();
    let mut holders: BTreeSet<ObjectId> = BTreeSet::new();
    for page_id in doc.get_pages().values().copied().collect::<Vec<_>>() {
        let Some(page) = doc.get_object(page_id).ok().and_then(|object| object.as_dict().ok()) else {
            continue;
        };
        let Some(resources_ref) = page.get(b"Resources").ok().cloned() else {
            continue;
        };
        let resources = match &resources_ref {
            Object::Reference(resources_id) => {
                let Ok(dict) = doc.get_object(*resources_id).and_then(Object::as_dict) else {
                    continue;
                };
                (Some(*resources_id), dict)
            }
            Object::Dictionary(dict) => (None, dict),
            _ => continue,
        };
        let (resources_id, resources) = resources;
        let Some(xobjects_ref) = resources.get(b"XObject").ok().cloned() else {
            continue;
        };
        let maps_id = |dict: &Dictionary| {
            dict.iter()
                .any(|(_, entry)| matches!(entry, Object::Reference(entry_id) if *entry_id == id))
        };
        match &xobjects_ref {
            Object::Reference(xobjects_id) => {
                if doc
                    .get_object(*xobjects_id)
                    .ok()
                    .and_then(|object| object.as_dict().ok())
                    .is_some_and(maps_id)
                {
                    indirect.insert(*xobjects_id);
                }
            }
            Object::Dictionary(dict) => {
                if maps_id(dict) {
                    if let Some(resources_id) = resources_id {
                        holders.insert(resources_id);
                    } else {
                        holders.insert(page_id);
                    }
                }
            }
            _ => {}
        }
    }
    for xobjects_id in indirect {
        let Ok(xobjects) = doc.get_object_mut(xobjects_id).and_then(Object::as_dict_mut) else {
            continue;
        };
        let names: Vec<Vec<u8>> = xobjects
            .iter()
            .filter(|(_, entry)| matches!(entry, Object::Reference(entry_id) if *entry_id == id))
            .map(|(name, _)| name.clone())
            .collect();
        for name in names {
            xobjects.remove(&name);
        }
    }
    for holder_id in holders {
        let Ok(holder) = doc.get_object_mut(holder_id).and_then(Object::as_dict_mut) else {
            continue;
        };
        // The holder is either the page (its resources are inline) or the
        // resources object; find the inline XObject dictionary in both shapes.
        let container = holder;
        if let Ok(Object::Dictionary(resources)) = container.get(b"Resources").map(|value| value.clone()) {
            let mut resources = resources.clone();
            if let Ok(Object::Dictionary(xobjects)) = resources.get(b"XObject").map(|value| value.clone()) {
                let mut xobjects = xobjects.clone();
                let names: Vec<Vec<u8>> = xobjects
                    .iter()
                    .filter(|(_, entry)| matches!(entry, Object::Reference(entry_id) if *entry_id == id))
                    .map(|(name, _)| name.clone())
                    .collect();
                for name in names {
                    xobjects.remove(&name);
                }
                resources.set("XObject", Object::Dictionary(xobjects));
                container.set("Resources", Object::Dictionary(resources));
            }
            return;
        }
        if let Ok(Object::Dictionary(xobjects)) = container.get(b"XObject").map(|value| value.clone()) {
            let mut xobjects = xobjects.clone();
            let names: Vec<Vec<u8>> = xobjects
                .iter()
                .filter(|(_, entry)| matches!(entry, Object::Reference(entry_id) if *entry_id == id))
                .map(|(name, _)| name.clone())
                .collect();
            for name in names {
                xobjects.remove(&name);
            }
            container.set("XObject", Object::Dictionary(xobjects));
        }
    }
}

/// Deletes objects nothing points at any more, and the children only they used.
fn purge_unreferenced(doc: &mut Document, roots: &[ObjectId]) {
    let mut worklist: Vec<ObjectId> = roots.to_vec();
    let mut passes = 0;
    while let Some(id) = worklist.pop() {
        passes += 1;
        if passes > 64 {
            break;
        }
        if !doc.objects.contains_key(&id) {
            continue;
        }
        let counts = reference_counts(doc);
        if counts.get(&id).copied().unwrap_or(0) > 0 {
            continue;
        }
        let children: Vec<ObjectId> = {
            let Some(object) = doc.objects.get(&id) else {
                continue;
            };
            let mut found = Vec::new();
            let mut stack = vec![object];
            while let Some(current) = stack.pop() {
                match current {
                    Object::Reference(child) => found.push(*child),
                    Object::Array(items) => stack.extend(items.iter()),
                    Object::Dictionary(dict) => stack.extend(dict.iter().map(|(_, value)| value)),
                    Object::Stream(stream) => stack.extend(stream.dict.iter().map(|(_, value)| value)),
                    _ => {}
                }
            }
            found
        };
        doc.objects.remove(&id);
        worklist.extend(children);
    }
}

/// Whether any page still paints this image object.
fn image_still_drawn(doc: &Document, id: ObjectId) -> bool {
    doc.get_pages().values().any(|page_id| {
        let (draws, _) = scan_page(doc, *page_id);
        draws.iter().any(|draw| draw.object == Some(id))
    })
}

/// Turns a box in unrotated user space into the displayed space the app works in.
pub(crate) fn user_to_displayed(rotation: i32, media: [f32; 4], bbox: BBox) -> BBox {
    let [llx, lly, urx, ury] = media;
    let width = urx - llx;
    let height = ury - lly;
    let turn = |x: f32, y: f32| -> (f32, f32) {
        let (x, y) = (x - llx, y - lly);
        match rotation {
            90 => (y, width - x),
            180 => (width - x, height - y),
            270 => (height - y, x),
            _ => (x, y),
        }
    };
    let corners = [
        turn(bbox.x0, bbox.y0),
        turn(bbox.x1, bbox.y0),
        turn(bbox.x0, bbox.y1),
        turn(bbox.x1, bbox.y1),
    ];
    let mut out = BBox { x0: f32::MAX, y0: f32::MAX, x1: f32::MIN, y1: f32::MIN };
    for (x, y) in corners {
        out.x0 = out.x0.min(x);
        out.y0 = out.y0.min(y);
        out.x1 = out.x1.max(x);
        out.y1 = out.y1.max(y);
    }
    out
}

// ---------------------------------------------------------------------------
// Verification
// ---------------------------------------------------------------------------

/// Width every page is rendered at when two files are compared pixel for pixel.
const VERIFY_RENDER_WIDTH: u32 = 1000;

/// Pixels of slack around a picture's rectangle, to absorb edge antialiasing.
const EDGE_SLACK_PX: i64 = 2;

fn pdf_error(err: lopdf::Error) -> PictureError {
    PictureError::Pdf(err.to_string())
}

fn save(doc: &mut Document) -> Result<Vec<u8>, PictureError> {
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(PictureError::Io)?;
    Ok(out)
}

/// Everything about a document that a picture edit must leave alone.
#[derive(Debug, PartialEq, Eq)]
struct Signature {
    pages: usize,
    boxes: Vec<(u32, Vec<String>, Vec<String>, i64)>,
    annotations: Vec<(usize, Vec<String>)>,
    form_fields: usize,
    texts: Vec<String>,
}

fn signature(path: &Path) -> Result<Signature, PictureError> {
    let doc = Document::load(path).map_err(pdf_error)?;
    let pages = doc.get_pages();
    let mut boxes = Vec::new();
    let mut annotations = Vec::new();
    for (number, page_id) in &pages {
        let media = page_box_key(&doc, *page_id, b"MediaBox");
        let crop = page_box_key(&doc, *page_id, b"CropBox");
        boxes.push((
            *number,
            media.iter().map(|v| format!("{v:.2}")).collect(),
            crop.iter().map(|v| format!("{v:.2}")).collect(),
            i64::from(page_rotation(&doc, *page_id)),
        ));
        let list = doc
            .get_page_annotations(*page_id)
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        let dict: Option<&Dictionary> = Some(*item);
                        let subtype = dict
                            .and_then(|d| d.get(b"Subtype").ok())
                            .and_then(|v| v.as_name().ok())
                            .map(|n| String::from_utf8_lossy(n).into_owned())
                            .unwrap_or_default();
                        let rect: Vec<String> = dict
                            .and_then(|d| d.get(b"Rect").ok())
                            .and_then(|v| v.as_array().ok())
                            .map(|items| items.iter().filter_map(|i| i.as_float().ok()).map(|v| format!("{v:.1}")).collect())
                            .unwrap_or_default();
                        format!("{subtype}:{rect:?}")
                    })
                    .collect()
            })
            .unwrap_or_default();
        annotations.push((*number as usize, list));
    }
    let texts = page_texts(path)?;
    Ok(Signature {
        pages: pages.len(),
        boxes,
        annotations,
        form_fields: form_field_count(&doc),
        texts,
    })
}

fn page_texts(path: &Path) -> Result<Vec<String>, PictureError> {
    let doc = Rendered::open(path).map_err(|err| PictureError::Pdf(err.to_string()))?;
    let mut texts = Vec::new();
    for index in 0..doc.page_count() {
        let page = doc
            .pdfium_document()
            .pages()
            .get(index as u16)
            .map_err(|err| PictureError::Pdf(err.to_string()))?;
        let text = page.text().map_err(|err| PictureError::Pdf(err.to_string()))?;
        texts.push(text.all());
    }
    Ok(texts)
}

fn form_field_count(doc: &Document) -> usize {
    let Some(catalog) = doc.catalog().ok() else {
        return 0;
    };
    let Ok(acroform) = catalog.get(b"AcroForm") else {
        return 0;
    };
    let Some(dict) = as_dict(doc, acroform) else {
        return 0;
    };
    let Ok(fields) = dict.get(b"Fields") else {
        return 0;
    };
    fn walk(doc: &Document, object: &Object, depth: u32) -> usize {
        if depth > 32 {
            return 0;
        }
        let Some(items) = resolve(doc, object).as_array().ok() else {
            return 0;
        };
        let mut total = 0;
        for item in items {
            total += 1;
            if let Some(dict) = as_dict(doc, item) {
                if let Ok(children) = dict.get(b"Kids") {
                    total += walk(doc, children, depth + 1);
                }
            }
        }
        total
    }
    walk(doc, fields, 0)
}

/// Renders one page of `path` into tightly packed RGBA pixels.
fn render(path: &Path, page: usize, width: u32) -> Result<(u32, u32, Vec<u8>), PictureError> {
    let doc = Rendered::open(path).map_err(|err| PictureError::Pdf(err.to_string()))?;
    let rendered = doc
        .render_page(page, width)
        .map_err(|err| PictureError::Pdf(err.to_string()))?;
    Ok((rendered.width_px, rendered.height_px, rendered.rgba))
}

/// Counts pixels that differ outside every affected rectangle.
fn compare_renders(
    original: &Path,
    candidate: &Path,
    affected: &BTreeMap<usize, Vec<BBox>>,
    page_sizes: &[(f32, f32)],
) -> Result<(usize, u64), PictureError> {
    let mut checked = 0;
    let mut stray = 0u64;
    for page in 0..page_sizes.len() {
        let (aw, ah, a) = render(original, page, VERIFY_RENDER_WIDTH)?;
        let (bw, bh, b) = render(candidate, page, VERIFY_RENDER_WIDTH)?;
        if aw != bw || ah != bh {
            return Err(PictureError::Verification(format!(
                "page {page} renders at {aw}x{ah} before and {bw}x{bh} after"
            )));
        }
        checked += 1;
        let (width_pt, height_pt) = page_sizes[page];
        if width_pt <= 0.0 || height_pt <= 0.0 {
            return Err(PictureError::Verification(format!("page {page} has no size")));
        }
        // Turn the page's own rectangles into pixel rectangles, y flipped.
        let masks: Vec<(i64, i64, i64, i64)> = affected
            .get(&page)
            .map(|rects| {
                rects
                    .iter()
                    .map(|rect| {
                        let sx = f32::from(u16::try_from(aw).unwrap_or(u16::MAX)) / width_pt;
                        let sy = f32::from(u16::try_from(ah).unwrap_or(u16::MAX)) / height_pt;
                        (
                            (rect.x0 * sx).floor() as i64 - EDGE_SLACK_PX,
                            ((height_pt - rect.y1) * sy).floor() as i64 - EDGE_SLACK_PX,
                            (rect.x1 * sx).ceil() as i64 + EDGE_SLACK_PX,
                            ((height_pt - rect.y0) * sy).ceil() as i64 + EDGE_SLACK_PX,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        for y in 0..ah as i64 {
            for x in 0..aw as i64 {
                if masks.iter().any(|(x0, y0, x1, y1)| x >= *x0 && x <= *x1 && y >= *y0 && y <= *y1) {
                    continue;
                }
                let offset = ((y as u32 * aw + x as u32) * 4) as usize;
                let (Some(pa), Some(pb)) = (a.get(offset..offset + 4), b.get(offset..offset + 4)) else {
                    return Err(PictureError::Verification(format!("page {page} rendered short")));
                };
                if pa[..3] != pb[..3] {
                    stray += 1;
                }
            }
        }
    }
    Ok((checked, stray))
}

// ---------------------------------------------------------------------------
// Public operations
// ---------------------------------------------------------------------------

/// Lists the pictures on every page of a file.
///
/// # Errors
///
/// Returns [`PictureError::Io`] or [`PictureError::Pdf`] when the file cannot be read.
pub fn pictures_in_file(path: &Path) -> Result<Vec<PagePicture>, PictureError> {
    let doc = Document::load(path).map_err(pdf_error)?;
    let mut out = Vec::new();
    for number in doc.get_pages().keys() {
        let page_index = usize::try_from(number.saturating_sub(1)).unwrap_or(0);
        out.extend(pictures_on_page(&doc, page_index)?);
    }
    Ok(out)
}

/// Takes a picture out of a page.
///
/// The picture's painting operator is cut from the content stream. When the
/// stream cannot be rewritten (a picture inside a form several pages draw, a
/// stream this module cannot place), the picture is covered with the page's own
/// background colour instead. The file is only replaced once the result passes
/// verification; a failure leaves it exactly as it was.
///
/// # Errors
///
/// Returns [`PictureError::NoPicture`] when the page paints no such picture.
pub fn remove_picture_in_file(path: &Path, target: PictureRef) -> Result<PictureReport, PictureError> {
    let original = std::fs::read(path)?;
    let mut doc = Document::load_mem(&original).map_err(pdf_error)?;
    let page_id = page_id_of(&doc, target.page_index)?;
    let (draw, _inline) = find_draw(&doc, target)?;
    let media = page_box_key(&doc, page_id, b"MediaBox");
    let rotation = page_rotation(&doc, page_id);
    let displayed = user_to_displayed(rotation, media, draw.bbox);

    let shared = form_pages(&doc);
    let mut method = RemovalMethod::StreamEdit;
    if cut_span(&mut doc, page_id, &draw, &shared).is_err() {
        let rgb = sample_background(path, target.page_index, displayed)?;
        cover_with_background(&mut doc, page_id, draw.bbox, rgb)?;
        method = RemovalMethod::BackgroundCover;
    }
    let mut dropped = false;
    if let Some(object) = target.object {
        if !image_still_drawn(&doc, object) {
            drop_resource_entries(&mut doc, object);
            purge_unreferenced(&mut doc, &[object]);
            dropped = !doc.objects.contains_key(&object);
        }
    }
    let candidate = save(&mut doc)?;
    let report = PictureReport {
        object: target.object,
        page_index: target.page_index,
        landed_on: target.page_index,
        method,
        from: displayed,
        to: None,
        object_dropped: dropped,
        pages_checked: 0,
        stray_pixel_changes: 0,
    };
    let expect = match method {
        RemovalMethod::StreamEdit => Expect::Gone { page: target.page_index, object: target.object },
        RemovalMethod::BackgroundCover => Expect::Covered { page: target.page_index, bbox: displayed },
    };
    let affected = BTreeMap::from([(target.page_index, vec![displayed])]);
    finish(path, &original, candidate, report, affected, expect)
}

/// Moves a picture: out of where it was, and onto a page at a new place.
///
/// The picture keeps its size unless [`MoveTarget::bbox`] says otherwise, and it
/// is painted on top of what the destination page already had.
///
/// # Errors
///
/// Returns [`PictureError::NoPicture`] when the page paints no such picture.
pub fn move_picture_in_file(path: &Path, target: PictureRef, to: MoveTarget) -> Result<PictureReport, PictureError> {
    let original = std::fs::read(path)?;
    let mut doc = Document::load_mem(&original).map_err(pdf_error)?;
    let source_page = page_id_of(&doc, target.page_index)?;
    let (draw, _inline) = find_draw(&doc, target)?;
    // An inline picture has no object to paint again, so it is turned into one
    // first, with its samples and filter untouched.
    let object = match target.object {
        Some(object) => object,
        None => {
            let host = doc
                .get_object(draw.host)
                .map_err(|err| PictureError::Pdf(err.to_string()))?;
            let host_data = stream_bytes(host)
                .ok_or_else(|| PictureError::Pdf("the inline picture's stream could not be read".to_string()))?;
            inline_to_xobject(&mut doc, &host_data, draw.span)?
        }
    };
    let source_media = page_box_key(&doc, source_page, b"MediaBox");
    let source_rotation = page_rotation(&doc, source_page);
    let from = user_to_displayed(source_rotation, source_media, draw.bbox);

    let destination_page = page_id_of(&doc, to.page_index)?;
    let destination_media = page_box_key(&doc, destination_page, b"MediaBox");
    let destination_rotation = page_rotation(&doc, destination_page);

    let (destination_user, destination_displayed) = match to.bbox {
        Some(bbox) => (displayed_to_user(destination_rotation, destination_media, bbox), bbox),
        None => (draw.bbox, user_to_displayed(destination_rotation, destination_media, draw.bbox)),
    };
    if destination_user.x1 - destination_user.x0 < 0.5 || destination_user.y1 - destination_user.y0 < 0.5 {
        return Err(PictureError::NoPicture(to.page_index));
    }

    let shared = form_pages(&doc);
    let mut method = RemovalMethod::StreamEdit;
    if cut_span(&mut doc, source_page, &draw, &shared).is_err() {
        let rgb = sample_background(path, target.page_index, from)?;
        cover_with_background(&mut doc, source_page, draw.bbox, rgb)?;
        method = RemovalMethod::BackgroundCover;
    }

    let name = ensure_resource_name(&mut doc, destination_page, object)?;
    let delta = (destination_rotation - source_rotation).rem_euclid(360);
    let matrix = draw_matrix(delta, destination_user);
    let content = format!(
        "q\n{} {} {} {} {} {} cm\n/{} Do\nQ\n",
        number(matrix[0]),
        number(matrix[1]),
        number(matrix[2]),
        number(matrix[3]),
        number(matrix[4]),
        number(matrix[5]),
        String::from_utf8_lossy(&name)
    );
    let mut stream = Stream::new(Dictionary::new(), content.into_bytes());
    let _ = stream.compress();
    let stream_id = doc.add_object(stream);
    append_content(&mut doc, destination_page, stream_id)?;

    let candidate = save(&mut doc)?;
    let report = PictureReport {
        object: Some(object),
        page_index: target.page_index,
        landed_on: to.page_index,
        method,
        from,
        to: Some(destination_displayed),
        object_dropped: false,
        pages_checked: 0,
        stray_pixel_changes: 0,
    };
    let mut affected: BTreeMap<usize, Vec<BBox>> = BTreeMap::new();
    affected.entry(target.page_index).or_default().push(from);
    affected.entry(to.page_index).or_default().push(destination_displayed);
    let expect = Expect::Moved {
        from_page: target.page_index,
        to_page: to.page_index,
        object: Some(object),
        bbox: destination_displayed,
    };
    finish(path, &original, candidate, report, affected, expect)
}

/// Replaces the pixels of a picture that is already in a page.
///
/// A new image object is built from `image` and the page (or the form the draw
/// lives in) is given a fresh resource name for it; only the one `Do` that
/// painted the old picture is rewritten, so the `q`/`Q`, the `cm` that positions
/// it and everything drawn around it stay byte-for-byte where they were. The old
/// object is never touched, so a picture object that several pages draw keeps
/// drawing what it drew on every other page.
///
/// The new picture is fitted inside the box the old one occupied: it is scaled
/// down until both sides fit, and centred, so its proportions survive and
/// nothing else on the page moves. A mask on the old object is not carried over;
/// the new object carries its own alpha.
///
/// The file is only replaced once the result passes the same verification the
/// other picture operations use, so a replacement that changed a pixel outside
/// the picture leaves the file exactly as it was.
///
/// # Errors
///
/// [`PictureError::NoPicture`] when the page paints no such picture,
/// [`PictureError::Image`] when the bytes are neither PNG nor JPEG or are over
/// [`crate::marks::MAX_IMAGE_BYTES`], [`PictureError::Pdf`] when the picture sits
/// in a form other pages also draw, and [`PictureError::Verification`] when the
/// result does not show what was asked for.
pub fn replace_picture_in_file(
    path: &Path,
    target: PictureRef,
    image: &[u8],
) -> Result<PictureReport, PictureError> {
    let original = std::fs::read(path)?;
    let mut doc = Document::load_mem(&original).map_err(pdf_error)?;
    let page_id = page_id_of(&doc, target.page_index)?;
    let (draw, _inline) = find_draw(&doc, target)?;
    let media = page_box_key(&doc, page_id, b"MediaBox");
    let rotation = page_rotation(&doc, page_id);
    let from = user_to_displayed(rotation, media, draw.bbox);

    let box_width = draw.bbox.x1 - draw.bbox.x0;
    let box_height = draw.bbox.y1 - draw.bbox.y0;
    if box_width <= 0.5 || box_height <= 0.5 {
        return Err(PictureError::NoPicture(target.page_index));
    }

    let (object, width_px, height_px) = new_image_object(&mut doc, image)?;
    let (scale_x, scale_y) = fit_scale(width_px, height_px, box_width, box_height);
    let fitted = shrink_about_centre(draw.bbox, scale_x, scale_y);
    let fitted_displayed = user_to_displayed(rotation, media, fitted);

    let shared = form_pages(&doc);
    let name = resource_name_for(&mut doc, page_id, &draw, object)?;

    // The unit square is what an image paints; this matrix shrinks it about its
    // own centre, so the picture lands inside the old box without distortion.
    let matrix = [
        scale_x,
        0.0,
        0.0,
        scale_y,
        (1.0 - scale_x) * 0.5,
        (1.0 - scale_y) * 0.5,
    ];
    let content = format!(
        "q\n{} {} {} {} {} {} cm\n/{} Do\nQ\n",
        number(matrix[0]),
        number(matrix[1]),
        number(matrix[2]),
        number(matrix[3]),
        number(matrix[4]),
        number(matrix[5]),
        String::from_utf8_lossy(&name)
    );
    rewrite_span(&mut doc, page_id, &draw, &shared, content.as_bytes())?;

    let candidate = save(&mut doc)?;
    let report = PictureReport {
        object: Some(object),
        page_index: target.page_index,
        landed_on: target.page_index,
        method: RemovalMethod::StreamEdit,
        from,
        to: Some(fitted_displayed),
        object_dropped: false,
        pages_checked: 0,
        stray_pixel_changes: 0,
    };
    let affected = BTreeMap::from([(target.page_index, vec![from, fitted_displayed])]);
    let expect = Expect::Replaced {
        page: target.page_index,
        object,
        bbox: fitted_displayed,
    };
    finish(path, &original, candidate, report, affected, expect)
}

/// How much of the unit square the new picture may use so that it fits the box.
fn fit_scale(width_px: u32, height_px: u32, box_width: f32, box_height: f32) -> (f32, f32) {
    if width_px == 0 || height_px == 0 || box_width <= 0.0 || box_height <= 0.0 {
        return (1.0, 1.0);
    }
    let image_aspect = width_px as f32 / height_px as f32;
    let box_aspect = box_width / box_height;
    if image_aspect >= box_aspect {
        (1.0, box_aspect / image_aspect)
    } else {
        (image_aspect / box_aspect, 1.0)
    }
}

/// The box shrunk by `scale_x` and `scale_y` about its own centre.
fn shrink_about_centre(bbox: BBox, scale_x: f32, scale_y: f32) -> BBox {
    let centre_x = (bbox.x0 + bbox.x1) * 0.5;
    let centre_y = (bbox.y0 + bbox.y1) * 0.5;
    let half_width = (bbox.x1 - bbox.x0) * 0.5 * scale_x;
    let half_height = (bbox.y1 - bbox.y0) * 0.5 * scale_y;
    BBox {
        x0: centre_x - half_width,
        y0: centre_y - half_height,
        x1: centre_x + half_width,
        y1: centre_y + half_height,
    }
}

/// Builds a fresh image XObject from PNG or JPEG bytes, with its alpha as an `/SMask`.
fn new_image_object(doc: &mut Document, image: &[u8]) -> Result<(ObjectId, u32, u32), PictureError> {
    let decoded = export::decode_image_bytes(image, 0).map_err(|err| PictureError::Image(err.to_string()))?;
    let width = decoded.width;
    let height = decoded.height;
    let smask = decoded
        .alpha
        .clone()
        .map(|alpha| doc.add_object(export::build_alpha_xobject(&decoded, alpha)));
    let id = doc.add_object(export::build_image_xobject(&decoded, smask));
    Ok((id, width, height))
}

/// Gives the host of `draw` its own resources, holding `object` under a new name.
///
/// The resources dictionary is never written into: it is copied, the new name is
/// added to the copy's `/XObject`, and the copy is attached to the page (which may
/// have inherited the original from a `/Pages` node) or to the form the draw lives
/// in. A form other pages draw is refused before this point, so attaching to it
/// cannot change another page.
fn resource_name_for(
    doc: &mut Document,
    page_id: ObjectId,
    draw: &Draw,
    object: ObjectId,
) -> Result<Vec<u8>, PictureError> {
    let in_form = !draw.chain.is_empty();

    let base: Dictionary = if in_form {
        let form = doc
            .get_object(draw.host)
            .map_err(|err| PictureError::Pdf(err.to_string()))?
            .as_stream()
            .map_err(|err| PictureError::Pdf(err.to_string()))?;
        match form.dict.get(b"Resources").ok().and_then(|value| as_dict(doc, value)) {
            Some(dict) => dict.clone(),
            None => return Err(PictureError::Pdf("the picture's form has no resources".to_string())),
        }
    } else {
        match page_resources(doc, page_id) {
            Some(dict) => dict.clone(),
            None => Dictionary::new(),
        }
    };

    let mut copy = base;
    let mut xobjects = match copy.get(b"XObject").ok().and_then(|value| as_dict(doc, value)) {
        Some(dict) => dict.clone(),
        None => Dictionary::new(),
    };
    let mut taken: BTreeSet<Vec<u8>> = BTreeSet::new();
    for (name, _) in xobjects.iter() {
        taken.insert(name.clone());
    }
    let mut counter = 1;
    let name = loop {
        let candidate = format!("RNRep{counter}").into_bytes();
        if !taken.contains(&candidate) {
            break candidate;
        }
        counter += 1;
        if counter > 9999 {
            return Err(PictureError::Pdf("no free resource name".to_string()));
        }
    };
    xobjects.set(name.clone(), Object::Reference(object));
    copy.set("XObject", Object::Dictionary(xobjects));
    let resources_id = doc.add_object(copy);

    if in_form {
        let mut stream = doc
            .get_object(draw.host)
            .map_err(|err| PictureError::Pdf(err.to_string()))?
            .as_stream()
            .map_err(|err| PictureError::Pdf(err.to_string()))?
            .clone();
        stream.dict.set("Resources", Object::Reference(resources_id));
        doc.objects.insert(draw.host, Object::Stream(stream));
    } else {
        doc.get_object_mut(page_id)
            .map_err(|err| PictureError::Pdf(err.to_string()))?
            .as_dict_mut()
            .map_err(|err| PictureError::Pdf(err.to_string()))?
            .set("Resources", Object::Reference(resources_id));
    }

    Ok(name)
}

/// Puts `replacement` in place of the one `name Do` pair in `draw`'s stream.
///
/// Same copy-on-write rules as [`cut_span`]: a page's content stream is always
/// rewritten into a new object, and a form is only edited in place when this page
/// is the only one that draws it.
fn rewrite_span(
    doc: &mut Document,
    page_id: ObjectId,
    draw: &Draw,
    shared_forms: &BTreeMap<ObjectId, BTreeSet<usize>>,
    replacement: &[u8],
) -> Result<(), PictureError> {
    let data = stream_bytes(
        doc.get_object(draw.host)
            .map_err(|err| PictureError::Pdf(err.to_string()))?,
    )
    .ok_or_else(|| PictureError::Pdf("picture stream could not be read".to_string()))?;
    let (start, end) = draw.span;
    if start >= end || end > data.len() {
        return Err(PictureError::Pdf("picture draw is outside its stream".to_string()));
    }
    let mut rewritten = Vec::with_capacity(data.len() - (end - start) + replacement.len());
    rewritten.extend_from_slice(&data[..start]);
    rewritten.extend_from_slice(replacement);
    rewritten.extend_from_slice(&data[end..]);

    if draw.chain.is_empty() {
        let mut stream = Stream::new(Dictionary::new(), rewritten);
        let _ = stream.compress();
        let new_id = doc.add_object(stream);
        replace_content_stream(doc, page_id, draw.host, new_id)?;
        return Ok(());
    }
    let pages = shared_forms.get(&draw.host).cloned().unwrap_or_default();
    if pages.len() > 1 {
        return Err(PictureError::Pdf(
            "the picture is inside a form other pages draw".to_string(),
        ));
    }
    let mut dict = doc
        .get_object(draw.host)
        .map_err(|err| PictureError::Pdf(err.to_string()))?
        .as_stream()
        .map_err(|err| PictureError::Pdf(err.to_string()))?
        .dict
        .clone();
    dict.remove(b"Length");
    dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    let mut stream = Stream::new(dict, rewritten);
    let _ = stream.compress();
    doc.objects.insert(draw.host, Object::Stream(stream));
    Ok(())
}

/// Whether two boxes cover the same area, within `tolerance` points on each side.
fn boxes_agree(a: BBox, b: BBox, tolerance: f32) -> bool {
    (a.x0 - b.x0).abs() <= tolerance
        && (a.y0 - b.y0).abs() <= tolerance
        && (a.x1 - b.x1).abs() <= tolerance
        && (a.y1 - b.y1).abs() <= tolerance
}

/// The matrix that fills `destination` with the unit square, turned by `delta`.
///
/// A quarter turn swaps which of the picture's own sides spans the width, so the
/// scale is read from the box the picture has to fill, not from its old one.
fn draw_matrix(delta: i32, destination: BBox) -> [f32; 6] {
    let width = destination.x1 - destination.x0;
    let height = destination.y1 - destination.y0;
    let (cos, sin) = match delta {
        90 => (0.0, 1.0),
        180 => (-1.0, 0.0),
        270 => (0.0, -1.0),
        _ => (1.0, 0.0),
    };
    let (scale_x, scale_y) = if delta == 90 || delta == 270 {
        (height, width)
    } else {
        (width, height)
    };
    let mut matrix = [scale_x * cos, scale_x * sin, -scale_y * sin, scale_y * cos, 0.0, 0.0];
    let bounds = unit_box(matrix);
    matrix[4] = destination.x0 - bounds.x0;
    matrix[5] = destination.y0 - bounds.y0;
    matrix
}

fn append_content(doc: &mut Document, page_id: ObjectId, stream_id: ObjectId) -> Result<(), PictureError> {
    let page = doc
        .get_object_mut(page_id)
        .map_err(|err| PictureError::Pdf(err.to_string()))?
        .as_dict_mut()
        .map_err(|err| PictureError::Pdf(err.to_string()))?;
    match page.get(b"Contents").map(|value| value.clone()) {
        Ok(Object::Reference(id)) => {
            page.set("Contents", Object::Array(vec![Object::Reference(id), Object::Reference(stream_id)]));
        }
        Ok(Object::Array(mut items)) => {
            items.push(Object::Reference(stream_id));
            page.set("Contents", Object::Array(items));
        }
        _ => page.set("Contents", Object::Reference(stream_id)),
    }
    Ok(())
}

/// Makes `object` paintable from a page, reusing its name when the page has one.
fn ensure_resource_name(doc: &mut Document, page_id: ObjectId, object: ObjectId) -> Result<Vec<u8>, PictureError> {
    let page_dict = doc
        .get_object(page_id)
        .map_err(|err| PictureError::Pdf(err.to_string()))?
        .as_dict()
        .map_err(|err| PictureError::Pdf(err.to_string()))?;
    let resources_ref = page_dict
        .get(b"Resources")
        .ok()
        .cloned()
        .ok_or_else(|| PictureError::Pdf("page has no resources".to_string()))?;
    let resources_id = match &resources_ref {
        Object::Reference(id) => Some(*id),
        _ => None,
    };
    let xobjects_ref = {
        let resources = as_dict(doc, &resources_ref)
            .ok_or_else(|| PictureError::Pdf("page resources unreadable".to_string()))?;
        resources.get(b"XObject").ok().cloned()
    };
    let mut existing: Option<Vec<u8>> = None;
    let mut taken: BTreeSet<Vec<u8>> = BTreeSet::new();
    if let Some(xobjects) = xobjects_ref.as_ref().and_then(|value| as_dict(doc, value)) {
        for (name, value) in xobjects.iter() {
            taken.insert(name.clone());
            if existing.is_none() && matches!(value, Object::Reference(id) if *id == object) {
                existing = Some(name.clone());
            }
        }
    }
    if let Some(name) = existing {
        return Ok(name);
    }
    let mut counter = 1;
    let name = loop {
        let candidate = format!("RNPic{counter}").into_bytes();
        if !taken.contains(&candidate) {
            break candidate;
        }
        counter += 1;
        if counter > 9999 {
            return Err(PictureError::Pdf("no free resource name".to_string()));
        }
    };
    if let Some(Object::Reference(id)) = xobjects_ref {
        let xobjects = doc
            .get_object_mut(id)
            .map_err(|err| PictureError::Pdf(err.to_string()))?
            .as_dict_mut()
            .map_err(|err| PictureError::Pdf(err.to_string()))?;
        xobjects.set(name.clone(), Object::Reference(object));
        return Ok(name);
    }
    // No XObject dictionary yet: create one and hang it off the resources.
    let mut xobjects = Dictionary::new();
    xobjects.set(name.clone(), Object::Reference(object));
    let xobjects_id = doc.add_object(xobjects);
    let target_id = resources_id.ok_or_else(|| PictureError::Pdf("page resources are not an object".to_string()))?;
    doc.get_object_mut(target_id)
        .map_err(|err| PictureError::Pdf(err.to_string()))?
        .as_dict_mut()
        .map_err(|err| PictureError::Pdf(err.to_string()))?
        .set("XObject", Object::Reference(xobjects_id));
    Ok(name)
}

/// The dominant colour in a ring just outside `rect`, as RGB in 0..1.
fn sample_background(path: &Path, page: usize, rect: BBox) -> Result<[f32; 3], PictureError> {
    let doc = Rendered::open(path).map_err(|err| PictureError::Pdf(err.to_string()))?;
    let (width_pt, height_pt) = doc.page_size(page).map_err(|err| PictureError::Pdf(err.to_string()))?;
    let rendered = doc
        .render_page(page, VERIFY_RENDER_WIDTH)
        .map_err(|err| PictureError::Pdf(err.to_string()))?;
    let (w, h, pixels) = (rendered.width_px, rendered.height_px, rendered.rgba);
    let sx = w as f32 / width_pt;
    let sy = h as f32 / height_pt;
    let x0 = (rect.x0 * sx).floor() as i64;
    let x1 = (rect.x1 * sx).ceil() as i64;
    let y0 = ((height_pt - rect.y1) * sy).floor() as i64;
    let y1 = ((height_pt - rect.y0) * sy).ceil() as i64;
    let mut tally: BTreeMap<(u8, u8, u8), usize> = BTreeMap::new();
    for band in 1..=6i64 {
        for x in (x0 - band)..=(x1 + band) {
            for y in [y0 - band, y1 + band] {
                if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                    continue;
                }
                let offset = ((y as u32 * w + x as u32) * 4) as usize;
                if let Some(pixel) = pixels.get(offset..offset + 3) {
                    *tally.entry((pixel[0], pixel[1], pixel[2])).or_insert(0) += 1;
                }
            }
        }
        for y in (y0 - band)..=(y1 + band) {
            for x in [x0 - band, x1 + band] {
                if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                    continue;
                }
                let offset = ((y as u32 * w + x as u32) * 4) as usize;
                if let Some(pixel) = pixels.get(offset..offset + 3) {
                    *tally.entry((pixel[0], pixel[1], pixel[2])).or_insert(0) += 1;
                }
            }
        }
    }
    let best = tally
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(colour, _)| colour)
        .unwrap_or((255, 255, 255));
    Ok([best.0 as f32 / 255.0, best.1 as f32 / 255.0, best.2 as f32 / 255.0])
}

// ---------------------------------------------------------------------------
// Committing a verified result
// ---------------------------------------------------------------------------

/// What the finished file must show, beyond being otherwise unchanged.
#[derive(Debug, Clone, Copy)]
enum Expect {
    /// The page no longer paints the picture.
    Gone { page: usize, object: Option<ObjectId> },
    /// The source page no longer paints it and the destination page does.
    Moved { from_page: usize, to_page: usize, object: Option<ObjectId>, bbox: BBox },
    /// The picture is still there but now reads as background.
    Covered { page: usize, bbox: BBox },
    /// The page paints a picture from the new object, at the box that was asked for.
    Replaced { page: usize, object: ObjectId, bbox: BBox },
}

/// Deletes the temporary file unless it was renamed into place.
struct TempFile {
    path: PathBuf,
    keep: bool,
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn temp_path_for(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(format!(".rnpic{}.tmp", std::process::id()));
    path.with_file_name(name)
}

fn page_sizes(path: &Path) -> Result<Vec<(f32, f32)>, PictureError> {
    let doc = Rendered::open(path).map_err(|err| PictureError::Pdf(err.to_string()))?;
    let mut sizes = Vec::new();
    for index in 0..doc.page_count() {
        sizes.push(doc.page_size(index).map_err(|err| PictureError::Pdf(err.to_string()))?);
    }
    Ok(sizes)
}

/// Checks the candidate, and only then puts it in place of the original.
fn finish(
    path: &Path,
    original: &[u8],
    candidate: Vec<u8>,
    mut report: PictureReport,
    affected: BTreeMap<usize, Vec<BBox>>,
    expect: Expect,
) -> Result<PictureReport, PictureError> {
    let temp = temp_path_for(path);
    std::fs::write(&temp, &candidate)?;
    let mut guard = TempFile { path: temp.clone(), keep: false };

    // 1. Everything structural, and every page's text.
    let before = signature_from(original)?;
    let after = signature(&temp)?;
    before.compare(&after)?;

    // 2. Every page's pixels, outside the rectangles the edit was allowed to touch.
    let sizes = page_sizes(path)?;
    let (checked, stray) = compare_renders(path, &temp, &affected, &sizes)?;
    if stray > 0 {
        return Err(PictureError::Verification(format!(
            "{stray} pixels changed outside the picture"
        )));
    }

    // 3. The change that was asked for actually happened.
    match expect {
        Expect::Gone { page, object } => {
            let doc = Document::load(&temp).map_err(pdf_error)?;
            let page_id = page_id_of(&doc, page)?;
            let (draws, _) = scan_page(&doc, page_id);
            if draws.iter().any(|draw| draw.object == object) {
                return Err(PictureError::Verification(format!(
                    "page {page} still paints the picture"
                )));
            }
        }
        Expect::Moved { from_page, to_page, object, bbox } => {
            let doc = Document::load(&temp).map_err(pdf_error)?;
            // A move within one page leaves the picture on that page by design;
            // the destination check below is what proves it landed.
            if from_page != to_page {
                let source = page_id_of(&doc, from_page)?;
                let (source_draws, _) = scan_page(&doc, source);
                if source_draws.iter().any(|draw| draw.object == object) {
                    return Err(PictureError::Verification(format!(
                        "page {from_page} still paints the picture"
                    )));
                }
            }
            let destination = page_id_of(&doc, to_page)?;
            let media = page_box_key(&doc, destination, b"MediaBox");
            let rotation = page_rotation(&doc, destination);
            let (destination_draws, _) = scan_page(&doc, destination);
            let landed: Vec<BBox> = destination_draws
                .iter()
                .filter(|draw| draw.object == object)
                .map(|draw| user_to_displayed(rotation, media, draw.bbox))
                .collect();
            if landed.is_empty() {
                return Err(PictureError::Verification(format!(
                    "page {to_page} does not paint the picture"
                )));
            }
            // The page may already have painted the same image somewhere else, so
            // any draw landing on the requested box counts.
            let close = landed.iter().any(|candidate| {
                (candidate.x0 - bbox.x0).abs() < 1.0
                    && (candidate.y0 - bbox.y0).abs() < 1.0
                    && (candidate.x1 - bbox.x1).abs() < 1.0
                    && (candidate.y1 - bbox.y1).abs() < 1.0
            });
            if !close {
                return Err(PictureError::Verification(format!(
                    "the picture landed at {landed:?} instead of {bbox:?}"
                )));
            }
        }
        Expect::Replaced { page, object, bbox } => {
            let doc = Document::load(&temp).map_err(pdf_error)?;
            let page_id = page_id_of(&doc, page)?;
            let media = page_box_key(&doc, page_id, b"MediaBox");
            let rotation = page_rotation(&doc, page_id);
            let (draws, _) = scan_page(&doc, page_id);
            let landed: Vec<BBox> = draws
                .iter()
                .filter(|draw| draw.object == Some(object))
                .map(|draw| user_to_displayed(rotation, media, draw.bbox))
                .collect();
            let Some(found) = landed.first().copied() else {
                return Err(PictureError::Verification(format!(
                    "page {page} does not paint the replacement picture"
                )));
            };
            if !boxes_agree(found, bbox, 1.0) {
                return Err(PictureError::Verification(format!(
                    "the replacement landed at {found:?} instead of {bbox:?}"
                )));
            }
        }
        Expect::Covered { page, bbox } => {
            check_covered(&temp, page, bbox)?;
        }
    }

    // 4. Only now is the original replaced. The version store copies the file aside
    //    first, once per editing session, and the rename that follows is atomic, so a
    //    reader never sees a half-written file. A copy that cannot be made stops the
    //    edit here, with the picture where it was.
    crate::safety::commit_temp(&temp, path)?;
    guard.keep = true;
    report.pages_checked = checked;
    report.stray_pixel_changes = stray;
    Ok(report)
}

/// Counts the signature files written in this process, so two of them never share a name.
static SIGNATURE_TEMP: AtomicU64 = AtomicU64::new(0);

/// Reads a file's signature, taking the text from the bytes rather than the path.
///
/// The bytes have to reach the disk before PDFium can read them, and the file is given
/// a name of its own: a picture edit can be running while the next one starts, and one
/// shared name would let a second call overwrite or delete the file the first is still
/// reading - a wrong signature, or an IO error that stops a good edit.
fn signature_from(bytes: &[u8]) -> Result<Signature, PictureError> {
    let unique = SIGNATURE_TEMP.fetch_add(1, Ordering::Relaxed);
    let temp = std::env::temp_dir().join(format!(
        "rnpic-signature-{}-{unique}.pdf",
        std::process::id()
    ));
    std::fs::write(&temp, bytes)?;
    let guard = TempFile { path: temp.clone(), keep: false };
    let result = signature(&temp);
    drop(guard);
    result
}

impl Signature {
    fn compare(&self, other: &Self) -> Result<(), PictureError> {
        if self.pages != other.pages {
            return Err(PictureError::Verification(format!(
                "page count {} became {}",
                self.pages, other.pages
            )));
        }
        if self.boxes != other.boxes {
            return Err(PictureError::Verification("a page box or rotation changed".to_string()));
        }
        if self.annotations != other.annotations {
            return Err(PictureError::Verification(
                "the annotations on a page changed".to_string(),
            ));
        }
        if self.form_fields != other.form_fields {
            return Err(PictureError::Verification("the form fields changed".to_string()));
        }
        if self.texts != other.texts {
            let page = self
                .texts
                .iter()
                .zip(&other.texts)
                .position(|(a, b)| a != b)
                .unwrap_or(0);
            return Err(PictureError::Verification(format!(
                "the text on page {page} changed"
            )));
        }
        Ok(())
    }
}

/// Confirms the covered rectangle now reads as one flat colour.
fn check_covered(path: &Path, page: usize, bbox: BBox) -> Result<(), PictureError> {
    let doc = Rendered::open(path).map_err(|err| PictureError::Pdf(err.to_string()))?;
    let (width_pt, height_pt) = doc.page_size(page).map_err(|err| PictureError::Pdf(err.to_string()))?;
    let rendered = doc
        .render_page(page, VERIFY_RENDER_WIDTH)
        .map_err(|err| PictureError::Pdf(err.to_string()))?;
    let (w, h, pixels) = (rendered.width_px, rendered.height_px, rendered.rgba);
    let sx = w as f32 / width_pt;
    let sy = h as f32 / height_pt;
    // Shrink by two pixels so the rectangle's own antialiased edge is not counted.
    let x0 = (bbox.x0 * sx).ceil() as i64 + EDGE_SLACK_PX;
    let x1 = (bbox.x1 * sx).floor() as i64 - EDGE_SLACK_PX;
    let y0 = ((height_pt - bbox.y1) * sy).ceil() as i64 + EDGE_SLACK_PX;
    let y1 = ((height_pt - bbox.y0) * sy).floor() as i64 - EDGE_SLACK_PX;
    if x1 <= x0 || y1 <= y0 {
        // Too small to sample: nothing useful to check, and the cover is exact.
        return Ok(());
    }
    let mut first: Option<[u8; 3]> = None;
    for y in y0..=y1 {
        for x in x0..=x1 {
            if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                continue;
            }
            let offset = ((y as u32 * w + x as u32) * 4) as usize;
            let Some(pixel) = pixels.get(offset..offset + 3) else {
                continue;
            };
            let sample = [pixel[0], pixel[1], pixel[2]];
            match first {
                None => first = Some(sample),
                Some(reference) => {
                    let drift = reference
                        .iter()
                        .zip(sample.iter())
                        .map(|(a, b)| a.abs_diff(*b))
                        .max()
                        .unwrap_or(0);
                    if drift > 8 {
                        return Err(PictureError::Verification(format!(
                            "the covered area is not flat (off by {drift})"
                        )));
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- pure helpers -----------------------------------------------------

    #[test]
    fn numbers_are_written_the_way_a_stream_wants() {
        assert_eq!(number(1.0), "1");
        assert_eq!(number(-3.0), "-3");
        assert_eq!(number(0.5), "0.5");
        assert_eq!(number(100.0 / 3.0), "33.333");
        assert_eq!(number(0.0), "0");
        assert_eq!(number(1e-9), "0");
    }

    #[test]
    fn a_displayed_box_survives_the_round_trip_through_user_space() {
        let media = [0.0, 0.0, 600.0, 800.0];
        let box_in_display = BBox { x0: 40.0, y0: 60.0, x1: 240.0, y1: 260.0 };
        for rotation in [0, 90, 180, 270] {
            let user = displayed_to_user(rotation, media, box_in_display);
            let back = user_to_displayed(rotation, media, user);
            assert!((back.x0 - box_in_display.x0).abs() < 0.01, "rot {rotation} x0 {back:?}");
            assert!((back.y0 - box_in_display.y0).abs() < 0.01, "rot {rotation} y0 {back:?}");
            assert!((back.x1 - box_in_display.x1).abs() < 0.01, "rot {rotation} x1 {back:?}");
            assert!((back.y1 - box_in_display.y1).abs() < 0.01, "rot {rotation} y1 {back:?}");
        }
    }

    #[test]
    fn a_quarter_turn_maps_the_corners_it_should() {
        let media = [0.0, 0.0, 600.0, 800.0];
        // A point at the bottom-left of the displayed page is the bottom-right of
        // the page itself once the page is turned a quarter clockwise.
        let user = displayed_to_user(90, media, BBox { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 });
        assert!((user.x0 - 600.0).abs() < 0.01, "{user:?}");
        assert!(user.y0.abs() < 0.01, "{user:?}");
    }

    #[test]
    fn a_matrix_lands_the_picture_on_the_box_that_was_asked_for() {
        let media = [0.0, 0.0, 600.0, 800.0];
        let destination = BBox { x0: 100.0, y0: 200.0, x1: 300.0, y1: 260.0 };
        for delta in [0, 90, 180, 270] {
            // The destination is given in the displayed page's own space, so a
            // turned page turns the picture's footprint in user space with it.
            let user = displayed_to_user(delta, media, destination);
            let matrix = draw_matrix(delta, user);
            let landed = unit_box(matrix);
            let displayed = user_to_displayed(delta, media, landed);
            assert!((displayed.x0 - destination.x0).abs() < 0.01, "delta {delta}: {displayed:?}");
            assert!((displayed.y0 - destination.y0).abs() < 0.01, "delta {delta}: {displayed:?}");
            assert!((displayed.x1 - destination.x1).abs() < 0.01, "delta {delta}: {displayed:?}");
            assert!((displayed.y1 - destination.y1).abs() < 0.01, "delta {delta}: {displayed:?}");
        }
    }

    #[test]
    fn the_tokenizer_reports_where_each_operator_is() {
        let data = b"q 1 0 0 1 10 20 cm /Im1 Do Q";
        let mut cursor = 0;
        let mut found: Option<(usize, usize, Vec<u8>)> = None;
        let mut operands: Vec<Tok<'_>> = Vec::new();
        while let Some(token) = next_token(data, &mut cursor) {
            if let Tok::Op { op, start, end } = &token {
                if *op == b"Do" {
                    if let Some(Tok::Name { name, start: name_start, .. }) = operands.last() {
                        found = Some((*name_start, *end, name.to_vec()));
                    }
                }
                operands.clear();
                let _ = start;
            } else {
                operands.push(token);
            }
        }
        let (start, end, name) = found.expect("a Do operator");
        assert_eq!(name, b"Im1");
        assert_eq!(&data[start..end], b"/Im1 Do");
    }

    #[test]
    fn an_inline_image_is_stepped_over() {
        let data = b"q BI /W 2 /H 2 /CS /RGB ID \x01\x02\x03\x04\x05\x06 EI /Im1 Do Q";
        let mut cursor = 0;
        let mut inline = 0;
        let mut saw_do = false;
        let mut operands: Vec<Tok<'_>> = Vec::new();
        while let Some(token) = next_token(data, &mut cursor) {
            match &token {
                Tok::Op { op, end, .. } if *op == b"BI" => {
                    inline += 1;
                    cursor = read_inline_image(data, *end).end;
                }
                Tok::Op { op, .. } if *op == b"Do" => saw_do = true,
                Tok::Op { .. } => operands.clear(),
                other => operands.push(other.clone()),
            }
        }
        assert_eq!(inline, 1);
        assert!(saw_do, "the Do after the inline image must still be seen");
    }

    // ---- fixtures ---------------------------------------------------------

    /// A page's worth of document: a text line, an image XObject and a box.
    struct Fixture {
        doc: Document,
        pages_id: ObjectId,
        image_id: ObjectId,
        image_name: Vec<u8>,
    }

    fn build_fixture(page_count: usize, image_per_page: usize) -> Fixture {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let catalog_id = doc.new_object_id();

        // A 2x2 red/green image, uncompressed DeviceRGB.
        let mut image_dict = Dictionary::new();
        image_dict.set("Type", Object::Name(b"XObject".to_vec()));
        image_dict.set("Subtype", Object::Name(b"Image".to_vec()));
        image_dict.set("Width", 2);
        image_dict.set("Height", 2);
        image_dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
        image_dict.set("BitsPerComponent", 8);
        let samples: Vec<u8> = vec![
            255, 0, 0, 0, 255, 0, // row 0
            0, 0, 255, 255, 255, 0, // row 1
        ];
        let image_id = doc.add_object(Stream::new(image_dict, samples));

        let mut font = Dictionary::new();
        font.set("Type", Object::Name(b"Font".to_vec()));
        font.set("Subtype", Object::Name(b"Type1".to_vec()));
        font.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
        let font_id = doc.add_object(font);

        let mut xobjects = Dictionary::new();
        xobjects.set("Im1", Object::Reference(image_id));
        let xobjects_id = doc.add_object(xobjects);
        let mut fonts = Dictionary::new();
        fonts.set("F1", Object::Reference(font_id));
        let fonts_id = doc.add_object(fonts);
        let mut resources = Dictionary::new();
        resources.set("XObject", Object::Reference(xobjects_id));
        resources.set("Font", Object::Reference(fonts_id));
        let resources_id = doc.add_object(resources);

        let mut kids: Vec<Object> = Vec::new();
        for page in 0..page_count {
            let mut content = String::new();
            content.push_str("BT /F1 12 Tf 72 720 Td (Page heading) Tj ET\n");
            for draw in 0..image_per_page {
                content.push_str(&format!(
                    "q 100 0 0 100 {} {} cm /Im1 Do Q\n",
                    50 + draw * 10,
                    400 - page as i32 * 10
                ));
            }
            content.push_str("0 0 1 rg 400 100 50 50 re f\n");
            let content_id = doc.add_object(Stream::new(Dictionary::new(), content.into_bytes()));
            let mut dict = Dictionary::new();
            dict.set("Type", Object::Name(b"Page".to_vec()));
            dict.set("Parent", Object::Reference(pages_id));
            dict.set(
                "MediaBox",
                Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
            );
            dict.set("Contents", Object::Reference(content_id));
            dict.set("Resources", Object::Reference(resources_id));
            kids.push(Object::Reference(doc.add_object(dict)));
        }

        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(kids));
        pages.set("Count", page_count as i64);
        doc.objects.insert(pages_id, Object::Dictionary(pages));

        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        doc.objects.insert(catalog_id, Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        Fixture { doc, pages_id, image_id, image_name: b"Im1".to_vec() }
    }

    fn write_fixture(fixture: &mut Fixture, label: &str) -> PathBuf {
        let mut bytes = Vec::new();
        fixture.doc.save_to(&mut bytes).expect("fixture saves");
        let path = fixture_path(label);
        std::fs::write(&path, bytes).expect("fixture writes");
        path
    }

    // ---- behaviour --------------------------------------------------------

    /// A fixture file of its own per call.
    ///
    /// Three tests build the inline-picture fixture and then edit and delete it, so a
    /// name built from the label alone would hand them all the same file: whichever
    /// test wrote last would decide what the others edit, and the first to finish
    /// would delete it under the rest.
    fn fixture_path(label: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "rnpic-test-{}-{label}-{n}.pdf",
            std::process::id()
        ))
    }

    /// The same image painted from a form XObject that both pages draw.
    fn build_shared_form_fixture() -> PathBuf {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let catalog_id = doc.new_object_id();

        let mut image_dict = Dictionary::new();
        image_dict.set("Type", Object::Name(b"XObject".to_vec()));
        image_dict.set("Subtype", Object::Name(b"Image".to_vec()));
        image_dict.set("Width", 2);
        image_dict.set("Height", 2);
        image_dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
        image_dict.set("BitsPerComponent", 8);
        let image_id = doc.add_object(Stream::new(
            image_dict,
            vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0],
        ));

        let mut form_xobjects = Dictionary::new();
        form_xobjects.set("Im1", Object::Reference(image_id));
        let form_xobjects_id = doc.add_object(form_xobjects);
        let mut form_resources = Dictionary::new();
        form_resources.set("XObject", Object::Reference(form_xobjects_id));
        let form_resources_id = doc.add_object(form_resources);

        let mut form_dict = Dictionary::new();
        form_dict.set("Type", Object::Name(b"XObject".to_vec()));
        form_dict.set("Subtype", Object::Name(b"Form".to_vec()));
        form_dict.set("BBox", Object::Array(vec![0.into(), 0.into(), 200.into(), 200.into()]));
        form_dict.set("Resources", Object::Reference(form_resources_id));
        let form_id = doc.add_object(Stream::new(
            form_dict,
            b"q 200 0 0 200 0 0 cm /Im1 Do Q".to_vec(),
        ));

        let mut page_xobjects = Dictionary::new();
        page_xobjects.set("Fm1", Object::Reference(form_id));
        let page_xobjects_id = doc.add_object(page_xobjects);
        let mut page_resources = Dictionary::new();
        page_resources.set("XObject", Object::Reference(page_xobjects_id));
        let page_resources_id = doc.add_object(page_resources);

        let mut kids = Vec::new();
        for _ in 0..2 {
            let content_id = doc.add_object(Stream::new(
                Dictionary::new(),
                b"q 1 0 0 1 100 300 cm /Fm1 Do Q".to_vec(),
            ));
            let mut dict = Dictionary::new();
            dict.set("Type", Object::Name(b"Page".to_vec()));
            dict.set("Parent", Object::Reference(pages_id));
            dict.set("MediaBox", Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]));
            dict.set("Contents", Object::Reference(content_id));
            dict.set("Resources", Object::Reference(page_resources_id));
            kids.push(Object::Reference(doc.add_object(dict)));
        }
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(kids));
        pages.set("Count", 2);
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        doc.objects.insert(catalog_id, Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("fixture saves");
        let path = fixture_path("shared-form");
        std::fs::write(&path, bytes).expect("fixture writes");
        path
    }

    // ---- replacement ------------------------------------------------------

    #[test]
    fn a_replacement_is_fitted_inside_the_box_without_distortion() {
        // A square picture in a 4:1 box: the biggest square inside it is as tall
        // as the box, so the width shrinks to a quarter.
        let (scale_x, scale_y) = fit_scale(100, 100, 200.0, 50.0);
        assert!((scale_x - 0.25).abs() < 1e-6, "{scale_x}");
        assert!((scale_y - 1.0).abs() < 1e-6, "{scale_y}");

        // A 1:4 picture in the same box: it is already taller than the box is, so
        // the height fills the box and the width shrinks to a sixteenth.
        let (scale_x, scale_y) = fit_scale(50, 200, 200.0, 50.0);
        assert!((scale_x - 0.0625).abs() < 1e-6, "{scale_x}");
        assert!((scale_y - 1.0).abs() < 1e-6, "{scale_y}");

        // The other way round: a wide picture in a tall box keeps its width.
        let (scale_x, scale_y) = fit_scale(200, 50, 50.0, 200.0);
        assert!((scale_x - 1.0).abs() < 1e-6, "{scale_x}");
        assert!((scale_y - 0.0625).abs() < 1e-6, "{scale_y}");

        // A picture shaped like the box is not shrunk at all.
        assert_eq!(fit_scale(200, 100, 400.0, 200.0), (1.0, 1.0));

        // Nonsense sizes are left alone rather than dividing by zero.
        assert_eq!(fit_scale(0, 10, 100.0, 100.0), (1.0, 1.0));
        assert_eq!(fit_scale(10, 10, 0.0, 100.0), (1.0, 1.0));
    }

    #[test]
    fn a_shrunk_box_keeps_its_centre() {
        let bbox = BBox { x0: 100.0, y0: 200.0, x1: 300.0, y1: 400.0 };
        let fitted = shrink_about_centre(bbox, 0.5, 1.0);
        assert_eq!(fitted.x0, 150.0);
        assert_eq!(fitted.x1, 250.0);
        assert_eq!(fitted.y0, 200.0);
        assert_eq!(fitted.y1, 400.0);
    }

    #[test]
    fn the_replacement_gets_its_own_resources_and_the_shared_ones_are_untouched() {
        let mut fixture = build_fixture(2, 1);
        let page_zero = page_id_of(&fixture.doc, 0).expect("page 0");
        let page_one = page_id_of(&fixture.doc, 1).expect("page 1");
        let target = PictureRef { page_index: 0, object: Some(fixture.image_id), draw: 0 };
        let (draw, _) = find_draw(&fixture.doc, target).expect("the draw");

        let original_resources = match fixture
            .doc
            .get_dictionary(page_zero)
            .expect("page 0 dictionary")
            .get(b"Resources")
            .expect("page 0 resources")
        {
            Object::Reference(id) => *id,
            other => panic!("expected an indirect resources dictionary, got {other:?}"),
        };
        let replacement = fixture
            .doc
            .add_object(Stream::new(Dictionary::new(), vec![0x89, b'P', b'N', b'G']));

        let name = resource_name_for(&mut fixture.doc, page_zero, &draw, replacement)
            .expect("the resources can be copied");

        // The new name is free and the page now owns a copy of the dictionary.
        assert_eq!(name, b"RNRep1".to_vec());
        let page_zero_resources = match fixture
            .doc
            .get_dictionary(page_zero)
            .expect("page 0 dictionary")
            .get(b"Resources")
            .expect("page 0 resources")
        {
            Object::Reference(id) => *id,
            other => panic!("expected an indirect resources dictionary, got {other:?}"),
        };
        assert_ne!(page_zero_resources, original_resources);

        // The other page still points at the original, and the original never
        // learned about the replacement.
        let page_one_resources = match fixture
            .doc
            .get_dictionary(page_one)
            .expect("page 1 dictionary")
            .get(b"Resources")
            .expect("page 1 resources")
        {
            Object::Reference(id) => *id,
            other => panic!("expected an indirect resources dictionary, got {other:?}"),
        };
        assert_eq!(page_one_resources, original_resources);

        let original = fixture.doc.get_dictionary(original_resources).expect("original");
        let original_xobjects = as_dict(
            &fixture.doc,
            original.get(b"XObject").expect("original xobjects"),
        )
        .expect("original xobject dictionary");
        assert!(original_xobjects.has(b"Im1"));
        assert!(!original_xobjects.has(b"RNRep1"), "the shared dictionary was written into");

        let copied = fixture
            .doc
            .get_dictionary(page_zero_resources)
            .expect("copied resources");
        let copied_xobjects = as_dict(&fixture.doc, copied.get(b"XObject").expect("copied xobjects"))
            .expect("copied xobject dictionary");
        assert!(copied_xobjects.has(b"RNRep1"));
        assert!(copied_xobjects.has(b"Im1"), "the old name still resolves");
        assert_eq!(
            copied_xobjects.get(b"RNRep1").expect("the new name"),
            &Object::Reference(replacement)
        );
    }

    /// A real PNG of the given size, red and blue in a chequer.
    fn chequer_png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, width, height);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png header");
            let mut pixels = Vec::with_capacity((width * height * 3) as usize);
            for y in 0..height {
                for x in 0..width {
                    if (x + y) % 2 == 0 {
                        pixels.extend_from_slice(&[255, 0, 0]);
                    } else {
                        pixels.extend_from_slice(&[0, 0, 255]);
                    }
                }
            }
            writer.write_image_data(&pixels).expect("png data");
        }
        bytes
    }

    #[test]
    fn a_picture_is_replaced_where_it_was_and_the_other_page_keeps_its_own() {
        let mut fixture = build_fixture(2, 1);
        let path = write_fixture(&mut fixture, "replace-in-place");
        let original = fixture.image_id;
        let target = PictureRef { page_index: 0, object: Some(original), draw: 0 };

        // The fixture paints a 2x2 picture into a 100x100 box. A 4:1 picture must
        // come out 100 wide and 25 tall, centred on the old box.
        let report = replace_picture_in_file(&path, target, &chequer_png(8, 2))
            .expect("the picture is replaced");
        assert_eq!(report.method, RemovalMethod::StreamEdit);
        assert_eq!(report.page_index, 0);
        assert_eq!(report.landed_on, 0);
        assert!(!report.object_dropped);
        assert!(report.pages_checked > 0, "the result was verified");
        assert_eq!(report.stray_pixel_changes, 0);

        let from = report.from;
        let to = report.to.expect("the replacement has a box");
        assert!((from.x1 - from.x0 - 100.0).abs() < 1.0, "{from:?}");
        assert!((to.x1 - to.x0 - 100.0).abs() < 1.0, "width kept: {to:?}");
        assert!((to.y1 - to.y0 - 25.0).abs() < 1.0, "height fitted: {to:?}");
        assert!(
            ((to.y0 + to.y1) - (from.y0 + from.y1)).abs() < 1.0,
            "centred on the old box: {to:?} vs {from:?}"
        );

        // The page still paints exactly one picture, now from a new object.
        let after = pictures_in_file(&path).expect("lists");
        let page_zero: Vec<&PagePicture> = after.iter().filter(|p| p.page_index == 0).collect();
        assert_eq!(page_zero.len(), 1);
        assert_ne!(page_zero[0].object, Some(original));
        assert_eq!(page_zero[0].width_px, 8);
        assert_eq!(page_zero[0].height_px, 2);

        // The other page still paints the original object, untouched.
        let page_one: Vec<&PagePicture> = after.iter().filter(|p| p.page_index == 1).collect();
        assert_eq!(page_one.len(), 1);
        assert_eq!(page_one[0].object, Some(original));
        assert_eq!(page_one[0].width_px, 2);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn only_the_one_draw_is_rewritten() {
        let mut fixture = build_fixture(1, 2);
        let page_id = page_id_of(&fixture.doc, 0).expect("page 0");
        let target = PictureRef { page_index: 0, object: Some(fixture.image_id), draw: 0 };
        let (draw, _) = find_draw(&fixture.doc, target).expect("the draw");
        let before = stream_bytes(
            fixture
                .doc
                .get_object(draw.host)
                .expect("the content stream"),
        )
        .expect("the stream reads");

        let shared = form_pages(&fixture.doc);
        let replacement = b"q 1 0 0 1 0 0 cm /RNRep1 Do Q\n";
        rewrite_span(&mut fixture.doc, page_id, &draw, &shared, replacement).expect("the span");

        // The page points at a new stream object, and its bytes are the old ones
        // with exactly the one draw swapped out.
        let after_id = match fixture
            .doc
            .get_dictionary(page_id)
            .expect("page dictionary")
            .get(b"Contents")
            .expect("page contents")
        {
            Object::Reference(id) => *id,
            other => panic!("expected an indirect content stream, got {other:?}"),
        };
        assert_ne!(after_id, draw.host, "a page stream is always a new object");
        let after = stream_bytes(fixture.doc.get_object(after_id).expect("new stream"))
            .expect("the new stream reads");

        let mut expected = Vec::new();
        expected.extend_from_slice(&before[..draw.span.0]);
        expected.extend_from_slice(replacement);
        expected.extend_from_slice(&before[draw.span.1..]);
        assert_eq!(after, expected);

        // The second draw of the same object is untouched.
        let remaining = String::from_utf8_lossy(&after);
        assert_eq!(remaining.matches("/Im1 Do").count(), 1, "{remaining}");
        assert_eq!(remaining.matches("/RNRep1 Do").count(), 1, "{remaining}");
    }

    #[test]
    fn a_picture_comes_off_a_page_and_the_other_page_keeps_its() {
        let mut fixture = build_fixture(2, 1);
        let path = write_fixture(&mut fixture, "remove-one");
        let pictures = pictures_in_file(&path).expect("scan");
        assert_eq!(pictures.len(), 2, "one picture per page");
        let target = PictureRef { page_index: 0, object: pictures[0].object, draw: 0 };
        let report = remove_picture_in_file(&path, target).expect("removal");
        assert_eq!(report.method, RemovalMethod::StreamEdit);
        assert_eq!(report.stray_pixel_changes, 0);
        assert!(!report.object_dropped, "the image is still painted on page 1");
        let after = pictures_in_file(&path).expect("rescan");
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].page_index, 1);
        let doc = Document::load(&path).expect("load");
        assert_eq!(doc.get_pages().len(), 2, "page count unchanged");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_last_use_of_a_picture_drops_it_from_the_file() {
        let mut fixture = build_fixture(1, 1);
        let path = write_fixture(&mut fixture, "remove-last");
        let pictures = pictures_in_file(&path).expect("scan");
        let target = PictureRef { page_index: 0, object: pictures[0].object, draw: 0 };
        let report = remove_picture_in_file(&path, target).expect("removal");
        assert!(report.object_dropped, "nothing paints it any more");
        let doc = Document::load(&path).expect("load");
        let images = doc.objects.values().filter(|object| is_image(object)).count();
        assert_eq!(images, 0, "the image object is gone from the file");
        assert!(pictures_in_file(&path).expect("rescan").is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_page_with_no_picture_is_the_only_refusal() {
        let mut fixture = build_fixture(1, 0);
        let path = write_fixture(&mut fixture, "no-picture");
        let before = std::fs::read(&path).expect("read");
        assert!(pictures_in_file(&path).expect("scan").is_empty());
        let target = PictureRef { page_index: 0, object: Some((99, 0)), draw: 0 };
        let error = remove_picture_in_file(&path, target).expect_err("must refuse");
        assert!(matches!(error, PictureError::NoPicture(0)), "got {error:?}");
        assert_eq!(std::fs::read(&path).expect("read"), before, "file untouched");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_picture_moves_to_another_page_at_the_same_size() {
        let mut fixture = build_fixture(2, 1);
        let path = write_fixture(&mut fixture, "move");
        let pictures = pictures_in_file(&path).expect("scan");
        let source = pictures[0].clone();
        let width = source.bbox.x1 - source.bbox.x0;
        let height = source.bbox.y1 - source.bbox.y0;
        let report = move_picture_in_file(
            &path,
            PictureRef { page_index: 0, object: source.object, draw: 0 },
            MoveTarget { page_index: 1, bbox: None },
        )
        .expect("move");
        assert_eq!(report.landed_on, 1);
        let landed = report.to.expect("a destination");
        assert!((landed.x1 - landed.x0 - width).abs() < 0.5, "width kept: {landed:?} vs {source:?}");
        assert!((landed.y1 - landed.y0 - height).abs() < 0.5, "height kept");
        let after = pictures_in_file(&path).expect("rescan");
        assert_eq!(after.iter().filter(|p| p.page_index == 1).count(), 2, "two draws on page 1");
        assert_eq!(after.iter().filter(|p| p.page_index == 0).count(), 0, "none on page 0");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_picture_moves_into_a_given_box() {
        let mut fixture = build_fixture(2, 1);
        let path = write_fixture(&mut fixture, "move-box");
        let pictures = pictures_in_file(&path).expect("scan");
        let wanted = BBox { x0: 300.0, y0: 120.0, x1: 500.0, y1: 220.0 };
        let report = move_picture_in_file(
            &path,
            PictureRef { page_index: 0, object: pictures[0].object, draw: 0 },
            MoveTarget { page_index: 1, bbox: Some(wanted) },
        )
        .expect("move");
        let landed = report.to.expect("a destination");
        assert!((landed.x0 - wanted.x0).abs() < 1.0, "{landed:?}");
        assert!((landed.y0 - wanted.y0).abs() < 1.0, "{landed:?}");
        assert!((landed.x1 - wanted.x1).abs() < 1.0, "{landed:?}");
        assert!((landed.y1 - wanted.y1).abs() < 1.0, "{landed:?}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_picture_in_a_shared_form_is_covered_instead_of_edited() {
        let path = build_shared_form_fixture();
        let pictures = pictures_in_file(&path).expect("scan");
        assert_eq!(pictures.len(), 2, "the form is drawn on both pages");
        assert!(pictures[0].in_form.is_some(), "the draw lives in a form");
        let target = PictureRef { page_index: 0, object: pictures[0].object, draw: 0 };
        let report = remove_picture_in_file(&path, target).expect("covered, never refused");
        assert_eq!(report.method, RemovalMethod::BackgroundCover);
        assert_eq!(report.stray_pixel_changes, 0, "page 1 is untouched");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_candidate_that_fails_its_check_leaves_the_file_alone() {
        let mut fixture = build_fixture(1, 1);
        let path = write_fixture(&mut fixture, "bad-candidate");
        let original = std::fs::read(&path).expect("read");
        // A candidate that quietly changes the page's text: exactly what the
        // verification exists to catch.
        let mut doc = Document::load_mem(&original).expect("load");
        let page_id = doc.get_pages().get(&1).copied().expect("page 1");
        let extra = doc.add_object(Stream::new(
            Dictionary::new(),
            b"BT /F1 12 Tf 72 600 Td (smuggled) Tj ET".to_vec(),
        ));
        append_content(&mut doc, page_id, extra).expect("append");
        let candidate = save(&mut doc).expect("save");
        let report = PictureReport {
            object: Some(fixture.image_id),
            page_index: 0,
            landed_on: 0,
            method: RemovalMethod::StreamEdit,
            from: BBox { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 },
            to: None,
            object_dropped: false,
            pages_checked: 0,
            stray_pixel_changes: 0,
        };
        let expect = Expect::Gone { page: 0, object: Some(fixture.image_id) };
        let result = finish(&path, &original, candidate, report, BTreeMap::new(), expect);
        match result {
            Err(PictureError::Verification(message)) => {
                assert!(message.contains("text"), "the reason names the text: {message}");
            }
            other => panic!("expected a verification failure, got {other:?}"),
        }
        assert_eq!(std::fs::read(&path).expect("read"), original, "file untouched");
        let _ = fixture.pages_id;
        let _ = fixture.image_name;
        let _ = std::fs::remove_file(&path);
    }

    /// A page whose only picture is painted inline, between `BI` and `EI`.
    fn build_inline_fixture() -> PathBuf {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let catalog_id = doc.new_object_id();

        let mut font = Dictionary::new();
        font.set("Type", Object::Name(b"Font".to_vec()));
        font.set("Subtype", Object::Name(b"Type1".to_vec()));
        font.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
        let font_id = doc.add_object(font);
        let mut fonts = Dictionary::new();
        fonts.set("F1", Object::Reference(font_id));
        let fonts_id = doc.add_object(fonts);
        let mut resources = Dictionary::new();
        resources.set("Font", Object::Reference(fonts_id));
        let resources_id = doc.add_object(resources);

        let mut content: Vec<u8> = Vec::new();
        content.extend_from_slice(b"BT /F1 12 Tf 72 720 Td (Page heading) Tj ET\n");
        content.extend_from_slice(b"q 120 0 0 120 100 400 cm\nBI /W 2 /H 2 /CS /RGB /BPC 8 ID ");
        content.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0]);
        content.extend_from_slice(b" EI\nQ\n0 0 1 rg 400 100 50 50 re f\n");
        let content_id = doc.add_object(Stream::new(Dictionary::new(), content));

        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set("MediaBox", Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]));
        page.set("Contents", Object::Reference(content_id));
        page.set("Resources", Object::Reference(resources_id));
        let page_id = doc.add_object(page);

        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        pages.set("Count", 1);
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        doc.objects.insert(catalog_id, Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("fixture saves");
        let path = fixture_path("inline");
        std::fs::write(&path, bytes).expect("fixture writes");
        path
    }

    #[test]
    fn an_inline_picture_is_listed_with_its_place_and_size() {
        let path = build_inline_fixture();
        let pictures = pictures_in_file(&path).expect("scan");
        assert_eq!(pictures.len(), 1, "the inline picture is listed");
        assert!(pictures[0].object.is_none(), "an inline picture has no object id");
        assert_eq!(pictures[0].width_px, 2);
        assert_eq!(pictures[0].height_px, 2);
        let bbox = pictures[0].bbox;
        assert!((bbox.x1 - bbox.x0 - 120.0).abs() < 0.5, "placed by its own cm: {bbox:?}");
        assert!((bbox.x0 - 100.0).abs() < 0.5, "{bbox:?}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_inline_picture_can_be_taken_off_the_page() {
        let path = build_inline_fixture();
        let report = remove_picture_in_file(
            &path,
            PictureRef { page_index: 0, object: None, draw: 0 },
        )
        .expect("removal");
        assert_eq!(report.method, RemovalMethod::StreamEdit);
        assert_eq!(report.stray_pixel_changes, 0);
        assert!(pictures_in_file(&path).expect("rescan").is_empty(), "nothing left to paint it");
        let doc = Rendered::open(&path).expect("open");
        let text = doc
            .pdfium_document()
            .pages()
            .get(0)
            .expect("page 0")
            .text()
            .expect("text")
            .all();
        assert!(text.contains("Page heading"), "the page's text is untouched: {text:?}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_inline_picture_can_be_moved_once_it_becomes_an_object() {
        let path = build_inline_fixture();
        let before = pictures_in_file(&path).expect("scan");
        assert!(before[0].object.is_none(), "it starts as an inline picture");
        let wanted = BBox { x0: 300.0, y0: 120.0, x1: 420.0, y1: 240.0 };
        let report = move_picture_in_file(
            &path,
            PictureRef { page_index: 0, object: None, draw: 0 },
            MoveTarget { page_index: 0, bbox: Some(wanted) },
        )
        .expect("move");
        assert_eq!(report.method, RemovalMethod::StreamEdit);
        assert_eq!(report.stray_pixel_changes, 0);
        assert!(report.object.is_some(), "it is an image object now");
        let after = pictures_in_file(&path).expect("rescan");
        assert_eq!(after.len(), 1, "still one picture, in its new place");
        assert!(after[0].object.is_some(), "and it is addressable as an object");
        let bbox = after[0].bbox;
        assert!((bbox.x0 - wanted.x0).abs() < 1.0, "landed at {bbox:?}");
        assert!((bbox.y0 - wanted.y0).abs() < 1.0, "landed at {bbox:?}");
        assert_eq!(after[0].width_px, 2, "the samples came across with their size");
        assert_eq!(after[0].height_px, 2);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn real_handouts_take_a_removal_and_a_move() {
        let Some(list) = std::env::var_os("RN_PIC_TEST_FILES") else {
            eprintln!("skipping real_handouts_take_a_removal_and_a_move: RN_PIC_TEST_FILES is unset");
            return;
        };
        for path in std::env::split_paths(&list) {
            let label = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let work = std::env::temp_dir().join(format!("rnpic-real-{}.pdf", std::process::id()));
            std::fs::copy(&path, &work).expect("copy");
            let before_bytes = std::fs::metadata(&work).expect("stat").len();
            let pictures = pictures_in_file(&work).expect("scan");
            println!("[{}] pages pictures: {} total, {} pages", label, pictures.len(),
                pictures.iter().map(|p| p.page_index).collect::<BTreeSet<_>>().len());
            if pictures.is_empty() {
                continue;
            }
            // The busiest page, so the test hits a page that has neighbours.
            let mut by_page: BTreeMap<usize, Vec<PagePicture>> = BTreeMap::new();
            for picture in &pictures {
                by_page.entry(picture.page_index).or_default().push(picture.clone());
            }
            let (page, list_here) = by_page
                .iter()
                .max_by_key(|(_, items)| items.len())
                .map(|(page, items)| (*page, items.clone()))
                .expect("a page");
            let target = PictureRef { page_index: page, object: list_here[0].object, draw: list_here[0].draw };
            let report = remove_picture_in_file(&work, target).expect("removal");
            let after_bytes = std::fs::metadata(&work).expect("stat").len();
            println!(
                "[{}] remove p{} obj{:?}: {:?} {} -> {} bytes ({} saved), pages checked {}, stray {}",
                label, page, target.object, report.method, before_bytes, after_bytes,
                before_bytes.saturating_sub(after_bytes), report.pages_checked, report.stray_pixel_changes
            );
            assert_eq!(report.stray_pixel_changes, 0);
            assert!(report.pages_checked > 0);

            // Then a move on what is left.
            let remaining = pictures_in_file(&work).expect("rescan");
            let Some(source) = remaining.first().cloned() else { continue };
            let destination_page = if source.page_index == 0 { 1 } else { 0 };
            let move_report = move_picture_in_file(
                &work,
                PictureRef { page_index: source.page_index, object: source.object, draw: source.draw },
                MoveTarget { page_index: destination_page, bbox: None },
            )
            .expect("move");
            println!(
                "[{}] move p{} -> p{}: {:?} from {:?} to {:?}, stray {}",
                label, source.page_index, destination_page, move_report.method,
                move_report.from, move_report.to, move_report.stray_pixel_changes
            );
            assert_eq!(move_report.stray_pixel_changes, 0);
            if let Some(out) = std::env::var_os("RN_PIC_OUT") {
                let target = Path::new(&out).join(format!("{label} - after.pdf"));
                let _ = std::fs::create_dir_all(&out);
                std::fs::copy(&work, &target).expect("keep the result for inspection");
                println!("[{}] kept {}", label, target.display());
            }
            let _ = std::fs::remove_file(&work);
        }
    }
}
