//! Page-level marks that are not tied to a word: free ink strokes, text boxes, opaque
//! cover rectangles and placed images.
//!
//! These are deliberately *not* notes. A note hangs off a word anchor and carries the
//! word's text and context; a mark hangs off nothing but its page, because the user put
//! it where they wanted it.
//!
//! Coordinates are PDF user-space points, origin bottom-left, on the page as displayed
//! (after rotation), exactly like [`crate::model::BBox`]. Only the UI converts them to
//! pixels, and only the exporter converts them back to unrotated page space.
//!
//! Two kinds of check live here, and the split is deliberate:
//!
//! - [`validate_stroke_shape`], [`validate_box_shape`], [`validate_rect_shape`] and
//!   [`validate_image_shape`] need nothing but the mark. The store can run them, because
//!   the store has no page geometry. [`validate_image_data`] is the same kind of check for
//!   an image's bytes: present, no larger than [`MAX_IMAGE_BYTES`], PNG or JPEG.
//! - [`validate_stroke`], [`validate_box`], [`validate_rect`] and [`validate_image`] also
//!   check the mark against a page box, so they need the page's displayed width and
//!   height. The exporter runs those, because it has the real page in front of it.

use serde::{Deserialize, Serialize};

use crate::model::{BBox, PdfPoint};

/// Mark id, local to one database and not a global identity.
pub type MarkId = i64;

/// Narrowest stroke the app will store, in PDF points.
pub const MIN_STROKE_WIDTH: f32 = 0.5;

/// The lowest opacity a stroke may carry. Below this the mark is invisible, which
/// would be a stroke the user cannot find again.
pub const MIN_STROKE_ALPHA: f32 = 0.05;

fn default_alpha() -> f32 {
    1.0
}

/// Widest stroke the app will store, in PDF points.
pub const MAX_STROKE_WIDTH: f32 = 12.0;

/// The widest a highlighter may be. A highlighter covers a line of text rather than
/// drawing a line, so it is allowed to be much wider than a pen stroke.
pub const MAX_HIGHLIGHTER_WIDTH: f32 = 48.0;

/// Largest image the app will store on one image mark, in bytes (8 MiB).
///
/// The bytes live in the sidecar database next to the notes, so a 40 MB photo would bloat
/// every backup of that PDF. A JPEG or PNG that a phone produces for a page fits well
/// inside this; anything bigger is rejected with [`MarksError::ImageTooLarge`].
pub const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;

/// Colour of a fresh cover rectangle: white, the "white-out".
pub const DEFAULT_COVER_COLOR: [u8; 3] = [0xff, 0xff, 0xff];

/// Smallest text-box font size the app will store, in PDF points.
pub const MIN_FONT_SIZE: f32 = 6.0;

/// Largest text-box font size the app will store, in PDF points.
pub const MAX_FONT_SIZE: f32 = 48.0;

/// Slack allowed when a mark is checked against the page box, in PDF points. A stroke
/// drawn along the page edge can land a hair outside it, and a text box dragged to the
/// corner can hang over by a pixel.
pub const PAGE_TOLERANCE: f32 = 1.0;

/// A free-hand stroke: a polyline drawn on one page.
/// Which tool drew a stroke.
///
/// Stored with the mark so a highlighter can be drawn and exported translucent, and
/// still be recognised as a highlighter after the file is closed and reopened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StrokeKind {
    /// An opaque ink line.
    #[default]
    Pen,
    /// A wide, translucent line that leaves the text readable underneath.
    Highlighter,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InkStroke {
    pub id: MarkId,
    pub page_index: usize,
    /// In drawing order, at least two. PDF points on the displayed page.
    pub points: Vec<PdfPoint>,
    pub color: [u8; 3],
    /// Stroke width in PDF points, clamped to [`MIN_STROKE_WIDTH`]`..=`[`MAX_STROKE_WIDTH`]
    /// for a pen and [`MIN_STROKE_WIDTH`]`..=`[`MAX_HIGHLIGHTER_WIDTH`] for a highlighter.
    pub width: f32,
    /// Which tool drew this stroke.
    #[serde(default)]
    pub kind: StrokeKind,
    /// Opacity, clamped to [`MIN_STROKE_ALPHA`]`..=`1.
    #[serde(default = "default_alpha")]
    pub alpha: f32,
    /// Unix seconds, UTC.
    pub created_at: i64,
    /// Unix seconds, UTC.
    pub updated_at: i64,
}

/// A text box: user text placed anywhere on one page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextBox {
    pub id: MarkId,
    pub page_index: usize,
    /// Where the text sits, PDF points on the displayed page.
    pub bbox: BBox,
    pub text: String,
    pub color: [u8; 3],
    /// Font size in PDF points, clamped to [`MIN_FONT_SIZE`]`..=`[`MAX_FONT_SIZE`].
    pub font_size: f32,
    /// Unix seconds, UTC.
    pub created_at: i64,
    /// Unix seconds, UTC.
    pub updated_at: i64,
}

/// An opaque cover: a filled rectangle that hides whatever is printed underneath it.
///
/// This is the white-out half of layered editing. It hides the page's own text without
/// touching the page content, and it can be moved, recoloured or deleted again, which is
/// exactly what editing the text itself would not allow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RectMark {
    pub id: MarkId,
    pub page_index: usize,
    /// The covered area, PDF points on the displayed page.
    pub bbox: BBox,
    /// Fill colour, [`DEFAULT_COVER_COLOR`] for a fresh cover.
    pub color: [u8; 3],
    /// Unix seconds, UTC.
    pub created_at: i64,
    /// Unix seconds, UTC.
    pub updated_at: i64,
}

/// An image placed on the page, drawn over whatever is already there.
///
/// The bytes are the original file, PNG or JPEG, capped at [`MAX_IMAGE_BYTES`]. They are
/// kept verbatim: a JPEG is never re-encoded, and a PNG keeps its alpha channel for the
/// exporter to turn into an `/SMask`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageMark {
    pub id: MarkId,
    pub page_index: usize,
    /// Where the image sits, PDF points on the displayed page.
    pub bbox: BBox,
    /// The original file bytes, PNG or JPEG.
    pub data: Vec<u8>,
    /// Unix seconds, UTC.
    pub created_at: i64,
    /// Unix seconds, UTC.
    pub updated_at: i64,
}

/// The image formats an [`ImageMark`] may carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}

/// The PNG file signature, `\x89PNG\r\n\x1a\n`.
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Sniffs an image's format from its leading bytes.
///
/// The exporter uses this to pick the PDF filter: a PNG is decoded and written as
/// `FlateDecode`, a JPEG is passed through as `DCTDecode`. Anything else is not an image
/// this app stores, and [`validate_image_data`] rejects it.
#[must_use]
pub fn image_format(data: &[u8]) -> Option<ImageFormat> {
    if data.starts_with(&PNG_SIGNATURE) {
        Some(ImageFormat::Png)
    } else if data.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageFormat::Jpeg)
    } else {
        None
    }
}

/// Everything that can go wrong with a mark.
#[derive(Debug, thiserror::Error)]
pub enum MarksError {
    #[error("mark {id} needs at least two points, found {found}")]
    TooFewPoints { id: MarkId, found: usize },
    #[error("mark {id} has a non-finite coordinate")]
    NonFinite { id: MarkId },
    #[error("mark {id} lies outside page {page_index} ({width} x {height} pt)")]
    OutsidePage {
        id: MarkId,
        page_index: usize,
        width: f32,
        height: f32,
    },
    #[error("stroke {id} width {width} is outside {min}..={max} pt")]
    StrokeWidth {
        id: MarkId,
        width: f32,
        min: f32,
        max: f32,
    },
    #[error("stroke {id} alpha {alpha} is outside {min}..={max}")]
    StrokeAlpha {
        id: MarkId,
        alpha: f32,
        min: f32,
        max: f32,
    },
    #[error("text box {id} font size {size} is outside {min}..={max} pt")]
    FontSize {
        id: MarkId,
        size: f32,
        min: f32,
        max: f32,
    },
    #[error("text box {id} has no text")]
    EmptyText { id: MarkId },
    #[error("text box {id} has an inverted or empty bbox")]
    InvalidBox { id: MarkId },
    #[error("mark {id} has an inverted or empty bbox")]
    DegenerateBox { id: MarkId },
    #[error("image mark {id} carries no image data")]
    EmptyImage { id: MarkId },
    #[error("image mark {id} is {bytes} bytes, over the {max}-byte limit")]
    ImageTooLarge {
        id: MarkId,
        bytes: usize,
        max: usize,
    },
    #[error("image mark {id} is not a usable PNG or JPEG: {detail}")]
    InvalidImage { id: MarkId, detail: String },
    #[error("page {page_index} does not exist (document has {page_count} pages)")]
    PageOutOfRange {
        page_index: usize,
        page_count: usize,
    },
    #[error("no mark with id {id}")]
    Unknown { id: MarkId },
    #[error("stored mark data is malformed: {0}")]
    Malformed(String),
}

/// Checks a stroke against a page box of `page_width` x `page_height` PDF points.
///
/// # Errors
///
/// Returns [`MarksError::TooFewPoints`], [`MarksError::NonFinite`] or
/// [`MarksError::StrokeWidth`] from [`validate_stroke_shape`], and
/// [`MarksError::OutsidePage`] if any point is more than [`PAGE_TOLERANCE`] outside the
/// page box.
pub fn validate_stroke(
    stroke: &InkStroke,
    page_width: f32,
    page_height: f32,
) -> Result<(), MarksError> {
    validate_stroke_shape(stroke)?;
    if stroke
        .points
        .iter()
        .any(|point| !inside_page(point.x, point.y, page_width, page_height))
    {
        return Err(MarksError::OutsidePage {
            id: stroke.id,
            page_index: stroke.page_index,
            width: page_width,
            height: page_height,
        });
    }
    Ok(())
}

/// Checks the parts of a stroke that do not depend on the page: at least two points,
/// finite coordinates, and a width inside [`MIN_STROKE_WIDTH`]`..=`[`MAX_STROKE_WIDTH`].
///
/// # Errors
///
/// Returns the matching [`MarksError`] variant.
pub fn validate_stroke_shape(stroke: &InkStroke) -> Result<(), MarksError> {
    if stroke.points.len() < 2 {
        return Err(MarksError::TooFewPoints {
            id: stroke.id,
            found: stroke.points.len(),
        });
    }
    if stroke
        .points
        .iter()
        .any(|point| !point.x.is_finite() || !point.y.is_finite())
    {
        return Err(MarksError::NonFinite { id: stroke.id });
    }
    let max_width = match stroke.kind {
        StrokeKind::Pen => MAX_STROKE_WIDTH,
        StrokeKind::Highlighter => MAX_HIGHLIGHTER_WIDTH,
    };
    if !(MIN_STROKE_WIDTH..=max_width).contains(&stroke.width) {
        return Err(MarksError::StrokeWidth {
            id: stroke.id,
            width: stroke.width,
            min: MIN_STROKE_WIDTH,
            max: max_width,
        });
    }
    if !(MIN_STROKE_ALPHA..=1.0).contains(&stroke.alpha) {
        return Err(MarksError::StrokeAlpha {
            id: stroke.id,
            alpha: stroke.alpha,
            min: MIN_STROKE_ALPHA,
            max: 1.0,
        });
    }
    Ok(())
}

/// Checks a text box against a page box of `page_width` x `page_height` PDF points.
///
/// # Errors
///
/// Returns [`MarksError::EmptyText`], [`MarksError::NonFinite`],
/// [`MarksError::InvalidBox`] or [`MarksError::FontSize`] from [`validate_box_shape`], and
/// [`MarksError::OutsidePage`] if any corner is more than [`PAGE_TOLERANCE`] outside the
/// page box.
pub fn validate_box(
    text_box: &TextBox,
    page_width: f32,
    page_height: f32,
) -> Result<(), MarksError> {
    validate_box_shape(text_box)?;
    let BBox { x0, y0, x1, y1 } = text_box.bbox;
    let inside = inside_page(x0, y0, page_width, page_height)
        && inside_page(x1, y1, page_width, page_height)
        && inside_page(x0, y1, page_width, page_height)
        && inside_page(x1, y0, page_width, page_height);
    if !inside {
        return Err(MarksError::OutsidePage {
            id: text_box.id,
            page_index: text_box.page_index,
            width: page_width,
            height: page_height,
        });
    }
    Ok(())
}

/// Checks the parts of a text box that do not depend on the page: non-empty trimmed text,
/// a finite and non-inverted bbox, and a font size inside [`MIN_FONT_SIZE`]`..=`[`MAX_FONT_SIZE`].
///
/// # Errors
///
/// Returns the matching [`MarksError`] variant.
pub fn validate_box_shape(text_box: &TextBox) -> Result<(), MarksError> {
    if text_box.text.trim().is_empty() {
        return Err(MarksError::EmptyText { id: text_box.id });
    }
    let BBox { x0, y0, x1, y1 } = text_box.bbox;
    if ![x0, y0, x1, y1].iter().all(|value| value.is_finite()) {
        return Err(MarksError::NonFinite { id: text_box.id });
    }
    if x1 <= x0 || y1 <= y0 {
        return Err(MarksError::InvalidBox { id: text_box.id });
    }
    if !(MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&text_box.font_size) {
        return Err(MarksError::FontSize {
            id: text_box.id,
            size: text_box.font_size,
            min: MIN_FONT_SIZE,
            max: MAX_FONT_SIZE,
        });
    }
    Ok(())
}

/// Checks a cover rectangle against a page box of `page_width` x `page_height` PDF points.
///
/// # Errors
///
/// Returns [`MarksError::NonFinite`] or [`MarksError::DegenerateBox`] from
/// [`validate_rect_shape`], and [`MarksError::OutsidePage`] if any corner is more than
/// [`PAGE_TOLERANCE`] outside the page box.
pub fn validate_rect(
    rect: &RectMark,
    page_width: f32,
    page_height: f32,
) -> Result<(), MarksError> {
    validate_rect_shape(rect)?;
    if !bbox_inside_page(&rect.bbox, page_width, page_height) {
        return Err(MarksError::OutsidePage {
            id: rect.id,
            page_index: rect.page_index,
            width: page_width,
            height: page_height,
        });
    }
    Ok(())
}

/// Checks the parts of a cover rectangle that do not depend on the page: a finite,
/// non-inverted, non-empty bbox. A colour is three bytes, so it cannot be out of range.
///
/// # Errors
///
/// Returns [`MarksError::NonFinite`] or [`MarksError::DegenerateBox`].
pub fn validate_rect_shape(rect: &RectMark) -> Result<(), MarksError> {
    validate_plain_bbox(rect.id, &rect.bbox)
}

/// Checks a placed image against a page box of `page_width` x `page_height` PDF points.
///
/// Only the geometry is checked here. The bytes are checked by [`validate_image_data`],
/// which the store runs on insert; the exporter does not treat bad bytes as a reason to
/// fail a whole export, so it reports them per image instead of returning them from this
/// function.
///
/// # Errors
///
/// Returns [`MarksError::NonFinite`] or [`MarksError::DegenerateBox`] from
/// [`validate_image_shape`], and [`MarksError::OutsidePage`] if any corner is more than
/// [`PAGE_TOLERANCE`] outside the page box.
pub fn validate_image(
    image: &ImageMark,
    page_width: f32,
    page_height: f32,
) -> Result<(), MarksError> {
    validate_image_shape(image)?;
    if !bbox_inside_page(&image.bbox, page_width, page_height) {
        return Err(MarksError::OutsidePage {
            id: image.id,
            page_index: image.page_index,
            width: page_width,
            height: page_height,
        });
    }
    Ok(())
}

/// Checks the parts of a placed image that do not depend on the page: a finite,
/// non-inverted, non-empty bbox. The image bytes are not looked at.
///
/// # Errors
///
/// Returns [`MarksError::NonFinite`] or [`MarksError::DegenerateBox`].
pub fn validate_image_shape(image: &ImageMark) -> Result<(), MarksError> {
    validate_plain_bbox(image.id, &image.bbox)
}

/// Checks an image mark's bytes: present, no larger than [`MAX_IMAGE_BYTES`], and carrying
/// a PNG or JPEG header.
///
/// This is the check that keeps a 40 MB photo out of the sidecar database.
///
/// # Errors
///
/// Returns [`MarksError::EmptyImage`], [`MarksError::ImageTooLarge`] or
/// [`MarksError::InvalidImage`].
pub fn validate_image_data(image: &ImageMark) -> Result<(), MarksError> {
    if image.data.is_empty() {
        return Err(MarksError::EmptyImage { id: image.id });
    }
    if image.data.len() > MAX_IMAGE_BYTES {
        return Err(MarksError::ImageTooLarge {
            id: image.id,
            bytes: image.data.len(),
            max: MAX_IMAGE_BYTES,
        });
    }
    if image_format(&image.data).is_none() {
        return Err(MarksError::InvalidImage {
            id: image.id,
            detail: "the bytes carry neither a PNG nor a JPEG header".to_owned(),
        });
    }
    Ok(())
}

/// Checks that `page_index` exists in a document with `page_count` pages.
///
/// # Errors
///
/// Returns [`MarksError::PageOutOfRange`] when it does not.
pub fn check_page_index(page_index: usize, page_count: usize) -> Result<(), MarksError> {
    if page_index < page_count {
        Ok(())
    } else {
        Err(MarksError::PageOutOfRange {
            page_index,
            page_count,
        })
    }
}

fn inside_page(x: f32, y: f32, page_width: f32, page_height: f32) -> bool {
    let lo = -PAGE_TOLERANCE;
    x >= lo && x <= page_width + PAGE_TOLERANCE && y >= lo && y <= page_height + PAGE_TOLERANCE
}

/// Checks a bbox for a mark that is nothing but a rectangle: finite, non-inverted, and
/// with a real area. A text box runs the same checks through [`validate_box_shape`], but
/// reports them with its own variants.
fn validate_plain_bbox(id: MarkId, bbox: &BBox) -> Result<(), MarksError> {
    let BBox { x0, y0, x1, y1 } = *bbox;
    if ![x0, y0, x1, y1].iter().all(|value| value.is_finite()) {
        return Err(MarksError::NonFinite { id });
    }
    if x1 <= x0 || y1 <= y0 {
        return Err(MarksError::DegenerateBox { id });
    }
    Ok(())
}

/// Whether every corner of `bbox` is inside the page, allowing [`PAGE_TOLERANCE`].
fn bbox_inside_page(bbox: &BBox, page_width: f32, page_height: f32) -> bool {
    let BBox { x0, y0, x1, y1 } = *bbox;
    inside_page(x0, y0, page_width, page_height)
        && inside_page(x1, y1, page_width, page_height)
        && inside_page(x0, y1, page_width, page_height)
        && inside_page(x1, y0, page_width, page_height)
}

/// Formats a colour as the `#rrggbb` text the database stores.
#[must_use]
pub fn color_to_hex(color: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
}

/// Parses the `#rrggbb` text the database stores back into a colour.
///
/// # Errors
///
/// Returns [`MarksError::Malformed`] if `raw` is not exactly `#` and six hex digits.
pub fn color_from_hex(raw: &str) -> Result<[u8; 3], MarksError> {
    let digits = raw.strip_prefix('#').unwrap_or(raw);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(MarksError::Malformed(format!(
            "colour {raw:?} is not #rrggbb"
        )));
    }
    let mut out = [0_u8; 3];
    for (slot, pair) in out.iter_mut().zip(digits.as_bytes().chunks_exact(2)) {
        let pair = std::str::from_utf8(pair)
            .map_err(|_| MarksError::Malformed(format!("colour {raw:?} is not ascii")))?;
        *slot = u8::from_str_radix(pair, 16)
            .map_err(|_| MarksError::Malformed(format!("colour {raw:?} is not #rrggbb")))?;
    }
    Ok(out)
}

/// Serializes stroke points as the compact JSON array the database stores:
/// `[{"x":1,"y":2},{"x":3.5,"y":4}]`.
///
/// Written by hand rather than with a JSON crate so the sidecar schema keeps no extra
/// dependency, and so the output is byte-for-byte predictable.
#[must_use]
pub fn points_to_json(points: &[PdfPoint]) -> String {
    let mut out = String::with_capacity(4 + points.len() * 24);
    out.push('[');
    for (index, point) in points.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        // `{}` on f32 prints the shortest form that parses back to the same value.
        out.push_str(&format!("{{\"x\":{},\"y\":{}}}", point.x, point.y));
    }
    out.push(']');
    out
}

/// Parses the point array written by [`points_to_json`].
///
/// Accepts whitespace anywhere between tokens, keys in either order, and an empty array.
///
/// # Errors
///
/// Returns [`MarksError::Malformed`] if `raw` is not a JSON array of `{x, y}` objects with
/// finite numbers.
pub fn points_from_json(raw: &str) -> Result<Vec<PdfPoint>, MarksError> {
    let mut parser = PointParser {
        bytes: raw.as_bytes(),
        pos: 0,
    };
    parser.skip_whitespace();
    parser.expect(b'[')?;
    let mut points = Vec::new();
    parser.skip_whitespace();
    if parser.peek() == Some(b']') {
        parser.pos += 1;
    } else {
        loop {
            points.push(parser.point()?);
            parser.skip_whitespace();
            match parser.bump() {
                Some(b',') => parser.skip_whitespace(),
                Some(b']') => break,
                _ => return Err(malformed("expected ',' or ']' after a point")),
            }
        }
    }
    parser.skip_whitespace();
    if parser.pos != parser.bytes.len() {
        return Err(malformed("trailing characters after the points array"));
    }
    Ok(points)
}

fn malformed(detail: &str) -> MarksError {
    MarksError::Malformed(detail.to_owned())
}

struct PointParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl PointParser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Some(byte)
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, expected: u8) -> Result<(), MarksError> {
        match self.bump() {
            Some(byte) if byte == expected => Ok(()),
            Some(byte) => Err(MarksError::Malformed(format!(
                "expected '{}' but found '{}'",
                expected as char, byte as char
            ))),
            None => Err(MarksError::Malformed(format!(
                "expected '{}' but the value ended",
                expected as char
            ))),
        }
    }

    fn point(&mut self) -> Result<PdfPoint, MarksError> {
        self.expect(b'{')?;
        let mut x = None;
        let mut y = None;
        loop {
            self.skip_whitespace();
            let key = self.key()?;
            self.skip_whitespace();
            self.expect(b':')?;
            self.skip_whitespace();
            let value = self.number()?;
            match key.as_str() {
                "x" => x = Some(value),
                "y" => y = Some(value),
                other => {
                    return Err(MarksError::Malformed(format!(
                        "unexpected key {other:?} in a point"
                    )));
                }
            }
            self.skip_whitespace();
            match self.bump() {
                Some(b',') => {}
                Some(b'}') => break,
                _ => return Err(malformed("expected ',' or '}' inside a point")),
            }
        }
        let x = x.ok_or_else(|| malformed("a point is missing x"))?;
        let y = y.ok_or_else(|| malformed("a point is missing y"))?;
        Ok(PdfPoint { x, y })
    }

    fn key(&mut self) -> Result<String, MarksError> {
        self.expect(b'"')?;
        let start = self.pos;
        while let Some(byte) = self.peek() {
            if byte == b'"' {
                let slice = self
                    .bytes
                    .get(start..self.pos)
                    .ok_or_else(|| malformed("unreadable key"))?;
                let key = std::str::from_utf8(slice)
                    .map_err(|_| malformed("key is not utf-8"))?
                    .to_owned();
                self.pos += 1;
                return Ok(key);
            }
            if byte == b'\\' {
                return Err(malformed("escapes are not used in stored points"));
            }
            self.pos += 1;
        }
        Err(malformed("unterminated key"))
    }

    fn number(&mut self) -> Result<f32, MarksError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while matches!(self.peek(), Some(byte) if byte.is_ascii_digit() || matches!(byte, b'.' | b'e' | b'E' | b'+' | b'-'))
        {
            self.pos += 1;
        }
        let slice = self
            .bytes
            .get(start..self.pos)
            .ok_or_else(|| malformed("unreadable number"))?;
        let text = std::str::from_utf8(slice).map_err(|_| malformed("number is not utf-8"))?;
        let value: f32 = text
            .parse()
            .map_err(|_| MarksError::Malformed(format!("{text:?} is not a number")))?;
        if !value.is_finite() {
            return Err(MarksError::Malformed(format!(
                "{text:?} is not a finite number"
            )));
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const PAGE_W: f32 = 612.0;
    const PAGE_H: f32 = 792.0;

    fn stroke(points: Vec<PdfPoint>, width: f32) -> InkStroke {
        InkStroke {
            id: 3,
            page_index: 0,
            points,
            color: [0x1a, 0x2b, 0x3c],
            width,
            kind: StrokeKind::Pen,
            alpha: 1.0,
            created_at: 1_790_000_000,
            updated_at: 1_790_000_100,
        }
    }

    fn good_stroke() -> InkStroke {
        stroke(
            vec![
                PdfPoint { x: 100.0, y: 200.0 },
                PdfPoint { x: 120.0, y: 220.0 },
                PdfPoint { x: 140.0, y: 205.5 },
            ],
            2.5,
        )
    }

    fn box_with(bbox: BBox, text: &str, font_size: f32) -> TextBox {
        TextBox {
            id: 9,
            page_index: 1,
            bbox,
            text: text.to_owned(),
            color: [0, 0, 0],
            font_size,
            created_at: 1_790_000_000,
            updated_at: 1_790_000_000,
        }
    }

    fn good_box() -> TextBox {
        box_with(
            BBox {
                x0: 72.0,
                y0: 600.0,
                x1: 300.0,
                y1: 680.0,
            },
            "Beta blockers reduce mortality.",
            11.0,
        )
    }

    #[test]
    fn an_alpha_outside_the_range_is_refused() {
        let mut stroke = good_stroke();
        stroke.alpha = 0.0;
        assert!(matches!(
            validate_stroke_shape(&stroke),
            Err(MarksError::StrokeAlpha { .. })
        ));
        stroke.alpha = 1.4;
        assert!(matches!(
            validate_stroke_shape(&stroke),
            Err(MarksError::StrokeAlpha { .. })
        ));
        stroke.alpha = 0.4;
        assert!(validate_stroke_shape(&stroke).is_ok());
    }

    #[test]
    fn good_stroke_and_box_pass() -> TestResult {
        validate_stroke(&good_stroke(), PAGE_W, PAGE_H)?;
        validate_box(&good_box(), PAGE_W, PAGE_H)?;

        // Both limits are inclusive.
        validate_stroke(&stroke(vec![PdfPoint { x: 0.0, y: 0.0 }, PdfPoint { x: 1.0, y: 1.0 }], MIN_STROKE_WIDTH), PAGE_W, PAGE_H)?;
        validate_stroke(&stroke(vec![PdfPoint { x: 0.0, y: 0.0 }, PdfPoint { x: 1.0, y: 1.0 }], MAX_STROKE_WIDTH), PAGE_W, PAGE_H)?;
        validate_box(&box_with(good_box().bbox, "x", MIN_FONT_SIZE), PAGE_W, PAGE_H)?;
        validate_box(&box_with(good_box().bbox, "x", MAX_FONT_SIZE), PAGE_W, PAGE_H)?;
        Ok(())
    }

    #[test]
    fn single_point_stroke_is_rejected() {
        let one_point = stroke(vec![PdfPoint { x: 10.0, y: 10.0 }], 2.0);
        assert!(matches!(
            validate_stroke(&one_point, PAGE_W, PAGE_H),
            Err(MarksError::TooFewPoints { id: 3, found: 1 })
        ));

        let no_points = stroke(Vec::new(), 2.0);
        assert!(matches!(
            validate_stroke(&no_points, PAGE_W, PAGE_H),
            Err(MarksError::TooFewPoints { found: 0, .. })
        ));
    }

    #[test]
    fn non_finite_coordinates_are_rejected() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut sample = good_stroke();
            sample.points[1].x = bad;
            assert!(
                matches!(
                    validate_stroke(&sample, PAGE_W, PAGE_H),
                    Err(MarksError::NonFinite { id: 3 })
                ),
                "{bad} was accepted"
            );

            let mut text_box = good_box();
            text_box.bbox.y1 = bad;
            assert!(
                matches!(
                    validate_box(&text_box, PAGE_W, PAGE_H),
                    Err(MarksError::NonFinite { id: 9 })
                ),
                "{bad} was accepted in a box"
            );
        }
    }

    #[test]
    fn points_outside_the_page_are_rejected_but_tolerance_is_kept() -> Result<(), Box<dyn std::error::Error>> {
        let outside = stroke(
            vec![
                PdfPoint { x: 10.0, y: 10.0 },
                PdfPoint { x: PAGE_W + PAGE_TOLERANCE + 0.5, y: 10.0 },
            ],
            2.0,
        );
        assert!(matches!(
            validate_stroke(&outside, PAGE_W, PAGE_H),
            Err(MarksError::OutsidePage { page_index: 0, .. })
        ));

        let below = stroke(
            vec![
                PdfPoint { x: 10.0, y: 10.0 },
                PdfPoint { x: 10.0, y: -PAGE_TOLERANCE - 0.5 },
            ],
            2.0,
        );
        assert!(matches!(
            validate_stroke(&below, PAGE_W, PAGE_H),
            Err(MarksError::OutsidePage { .. })
        ));

        // Exactly on the edge and within the tolerance is accepted.
        validate_stroke(
            &stroke(
                vec![
                    PdfPoint { x: 0.0, y: 0.0 },
                    PdfPoint { x: PAGE_W, y: PAGE_H },
                    PdfPoint { x: -PAGE_TOLERANCE, y: PAGE_H + PAGE_TOLERANCE },
                ],
                1.0,
            ),
            PAGE_W,
            PAGE_H,
        )
        .map_err(|err| format!("edge stroke rejected: {err}"))?;

        let mut text_box = good_box();
        text_box.bbox.x1 = PAGE_W + PAGE_TOLERANCE + 1.0;
        assert!(matches!(
            validate_box(&text_box, PAGE_W, PAGE_H),
            Err(MarksError::OutsidePage { id: 9, .. })
        ));
        Ok(())
    }

    #[test]
    fn stroke_width_out_of_range_is_rejected() {
        for bad in [0.0, 0.49, 12.01, 40.0, f32::NAN] {
            let sample = stroke(
                vec![PdfPoint { x: 1.0, y: 1.0 }, PdfPoint { x: 2.0, y: 2.0 }],
                bad,
            );
            assert!(
                matches!(
                    validate_stroke(&sample, PAGE_W, PAGE_H),
                    Err(MarksError::StrokeWidth { id: 3, .. })
                ),
                "width {bad} was accepted"
            );
        }
    }

    #[test]
    fn empty_text_is_rejected() {
        for bad in ["", " ", "\t\n  "] {
            assert!(
                matches!(
                    validate_box(&box_with(good_box().bbox, bad, 11.0), PAGE_W, PAGE_H),
                    Err(MarksError::EmptyText { id: 9 })
                ),
                "{bad:?} was accepted"
            );
        }
    }

    #[test]
    fn inverted_or_flat_bbox_is_rejected() {
        let cases = [
            BBox { x0: 300.0, y0: 600.0, x1: 72.0, y1: 680.0 },
            BBox { x0: 72.0, y0: 680.0, x1: 300.0, y1: 600.0 },
            BBox { x0: 72.0, y0: 600.0, x1: 72.0, y1: 680.0 },
            BBox { x0: 72.0, y0: 600.0, x1: 300.0, y1: 600.0 },
        ];
        for bbox in cases {
            assert!(
                matches!(
                    validate_box(&box_with(bbox, "text", 11.0), PAGE_W, PAGE_H),
                    Err(MarksError::InvalidBox { id: 9 })
                ),
                "{bbox:?} was accepted"
            );
        }
    }

    #[test]
    fn font_size_out_of_range_is_rejected() {
        for bad in [0.0, 5.99, 48.01, 200.0, f32::NAN] {
            assert!(
                matches!(
                    validate_box(&box_with(good_box().bbox, "text", bad), PAGE_W, PAGE_H),
                    Err(MarksError::FontSize { id: 9, .. })
                ),
                "font size {bad} was accepted"
            );
        }
    }

    #[test]
    fn page_index_is_checked_against_the_document() -> TestResult {
        check_page_index(0, 1)?;
        check_page_index(2, 3)?;
        assert!(matches!(
            check_page_index(3, 3),
            Err(MarksError::PageOutOfRange { page_index: 3, page_count: 3 })
        ));
        assert!(matches!(
            check_page_index(0, 0),
            Err(MarksError::PageOutOfRange { page_count: 0, .. })
        ));
        Ok(())
    }

    #[test]
    fn points_json_round_trips_exactly() -> TestResult {
        let points = vec![
            PdfPoint { x: 0.1, y: -2.5 },
            PdfPoint { x: 1.0 / 3.0, y: 612.0 },
            PdfPoint { x: 123.456_79, y: 0.0 },
        ];
        let json = points_to_json(&points);
        assert_eq!(
            json,
            "[{\"x\":0.1,\"y\":-2.5},{\"x\":0.33333334,\"y\":612},{\"x\":123.45679,\"y\":0}]"
        );

        let decoded = points_from_json(&json)?;
        assert_eq!(decoded, points);
        Ok(())
    }

    #[test]
    fn points_json_accepts_whitespace_and_key_order() -> TestResult {
        let decoded = points_from_json(" [ { \"y\" : 4 , \"x\" : 3 } , {\"x\":5,\"y\":6} ] ")?;
        assert_eq!(
            decoded,
            vec![
                PdfPoint { x: 3.0, y: 4.0 },
                PdfPoint { x: 5.0, y: 6.0 }
            ]
        );
        assert_eq!(points_from_json("[]")?, Vec::new());
        Ok(())
    }

    #[test]
    fn malformed_points_json_is_a_typed_error() {
        for bad in [
            "",
            "{}",
            "[1,2]",
            "[{\"x\":1}]",
            "[{\"x\":1,\"y\":2}",
            "[{\"x\":1,\"y\":2},]",
            "[{\"x\":1,\"z\":2}]",
            "[{\"x\":\"1\",\"y\":2}]",
            "[{\"x\":1,\"y\":2}] trailing",
            "[{\"x\":1,\"y\":NaN}]",
        ] {
            assert!(
                matches!(points_from_json(bad), Err(MarksError::Malformed(_))),
                "{bad:?} was accepted"
            );
        }
    }

    #[test]
    fn colour_hex_round_trips_and_rejects_junk() -> TestResult {
        let colour = [0x0a, 0xff, 0x00];
        assert_eq!(color_to_hex(colour), "#0aff00");
        assert_eq!(color_from_hex("#0aff00")?, colour);
        assert_eq!(color_from_hex("0aff00")?, colour);

        for bad in ["", "#", "#0aff0", "#0aff000", "#0agf00", "#0a ff00"] {
            assert!(
                matches!(color_from_hex(bad), Err(MarksError::Malformed(_))),
                "{bad:?} was accepted"
            );
        }
        Ok(())
    }

    /// A real 2x2 RGBA PNG: (255,0,0,255), (0,255,0,128), (0,0,255,255), (255,255,255,0).
    const PNG_RGBA_2X2_HEX: &str = "\
    89504e470d0a1a0a0000000d494844520000000200000002080600000072b60d\
    240000001749444154789c05c101010000008220a6f7dc402443550e43d30879\
    2e42a5360000000049454e44ae426082";

    fn bytes_from_hex(hex: &str) -> Vec<u8> {
        assert_eq!(hex.len() % 2, 0, "odd number of hex digits");
        (0..hex.len())
            .step_by(2)
            .map(|start| {
                u8::from_str_radix(&hex[start..start + 2], 16).expect("test hex is valid")
            })
            .collect()
    }

    fn png_bytes() -> Vec<u8> {
        bytes_from_hex(PNG_RGBA_2X2_HEX)
    }

    fn rect_with(bbox: BBox, color: [u8; 3]) -> RectMark {
        RectMark {
            id: 21,
            page_index: 0,
            bbox,
            color,
            created_at: 1_790_000_000,
            updated_at: 1_790_000_100,
        }
    }

    fn good_rect() -> RectMark {
        rect_with(
            BBox {
                x0: 72.0,
                y0: 600.0,
                x1: 300.0,
                y1: 640.0,
            },
            DEFAULT_COVER_COLOR,
        )
    }

    fn image_with(bbox: BBox, data: Vec<u8>) -> ImageMark {
        ImageMark {
            id: 22,
            page_index: 1,
            bbox,
            data,
            created_at: 1_790_000_000,
            updated_at: 1_790_000_000,
        }
    }

    fn good_image() -> ImageMark {
        image_with(
            BBox {
                x0: 100.0,
                y0: 100.0,
                x1: 300.0,
                y1: 400.0,
            },
            png_bytes(),
        )
    }

    #[test]
    fn good_rect_and_image_pass() -> TestResult {
        validate_rect(&good_rect(), PAGE_W, PAGE_H)?;
        validate_image(&good_image(), PAGE_W, PAGE_H)?;
        validate_image_data(&good_image())?;

        // Both edges of the page are allowed, tolerance included.
        validate_rect(
            &rect_with(
                BBox {
                    x0: 0.0,
                    y0: 0.0,
                    x1: PAGE_W,
                    y1: PAGE_H,
                },
                [0x00, 0x00, 0x00],
            ),
            PAGE_W,
            PAGE_H,
        )?;
        validate_image(
            &image_with(
                BBox {
                    x0: -PAGE_TOLERANCE,
                    y0: -PAGE_TOLERANCE,
                    x1: PAGE_W,
                    y1: PAGE_H,
                },
                png_bytes(),
            ),
            PAGE_W,
            PAGE_H,
        )?;

        assert_eq!(image_format(&png_bytes()), Some(ImageFormat::Png));
        assert_eq!(
            image_format(&[0xff, 0xd8, 0xff, 0xe0]),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(image_format(b"GIF89a"), None);
        assert_eq!(image_format(&[]), None);
        Ok(())
    }

    #[test]
    fn non_finite_rect_or_image_is_rejected() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut cover = good_rect();
            cover.bbox.y1 = bad;
            assert!(
                matches!(
                    validate_rect(&cover, PAGE_W, PAGE_H),
                    Err(MarksError::NonFinite { id: 21 })
                ),
                "{bad} was accepted in a rect"
            );

            let mut image = good_image();
            image.bbox.x0 = bad;
            assert!(
                matches!(
                    validate_image(&image, PAGE_W, PAGE_H),
                    Err(MarksError::NonFinite { id: 22 })
                ),
                "{bad} was accepted in an image"
            );
        }
    }

    #[test]
    fn inverted_or_flat_rect_or_image_bbox_is_rejected() {
        let cases = [
            BBox { x0: 300.0, y0: 600.0, x1: 72.0, y1: 640.0 },
            BBox { x0: 72.0, y0: 640.0, x1: 300.0, y1: 600.0 },
            BBox { x0: 72.0, y0: 600.0, x1: 72.0, y1: 640.0 },
            BBox { x0: 72.0, y0: 600.0, x1: 300.0, y1: 600.0 },
        ];
        for bbox in cases {
            assert!(
                matches!(
                    validate_rect(&rect_with(bbox, DEFAULT_COVER_COLOR), PAGE_W, PAGE_H),
                    Err(MarksError::DegenerateBox { id: 21 })
                ),
                "{bbox:?} was accepted as a cover"
            );
            assert!(
                matches!(
                    validate_image(&image_with(bbox, png_bytes()), PAGE_W, PAGE_H),
                    Err(MarksError::DegenerateBox { id: 22 })
                ),
                "{bbox:?} was accepted as an image"
            );
        }
    }

    #[test]
    fn rect_or_image_outside_the_page_is_rejected() {
        let mut cover = good_rect();
        cover.bbox.x1 = PAGE_W + PAGE_TOLERANCE + 1.0;
        assert!(matches!(
            validate_rect(&cover, PAGE_W, PAGE_H),
            Err(MarksError::OutsidePage { id: 21, page_index: 0, .. })
        ));

        let mut below = good_rect();
        below.bbox.y0 = -PAGE_TOLERANCE - 0.5;
        assert!(matches!(
            validate_rect(&below, PAGE_W, PAGE_H),
            Err(MarksError::OutsidePage { .. })
        ));

        let mut image = good_image();
        image.bbox.y1 = PAGE_H + PAGE_TOLERANCE + 1.0;
        assert!(matches!(
            validate_image(&image, PAGE_W, PAGE_H),
            Err(MarksError::OutsidePage { id: 22, page_index: 1, .. })
        ));
    }

    #[test]
    fn empty_oversized_or_unknown_image_data_is_rejected() -> TestResult {
        let mut empty = good_image();
        empty.data.clear();
        assert!(matches!(
            validate_image_data(&empty),
            Err(MarksError::EmptyImage { id: 22 })
        ));
        // Geometry and bytes are separate checks: the box is still fine.
        validate_image_shape(&empty)?;

        let mut oversized = good_image();
        oversized.data.resize(MAX_IMAGE_BYTES + 1, 0);
        assert!(matches!(
            validate_image_data(&oversized),
            Err(MarksError::ImageTooLarge { id: 22, bytes, max })
                if bytes == MAX_IMAGE_BYTES + 1 && max == MAX_IMAGE_BYTES
        ));

        // Exactly the cap is still stored: the rule is "over 8 MB", not "8 MB".
        let mut at_cap = good_image();
        at_cap.data.resize(MAX_IMAGE_BYTES, 0);
        validate_image_data(&at_cap)?;

        let mut gif = good_image();
        gif.data = b"GIF89a definitely not a PNG".to_vec();
        assert!(matches!(
            validate_image_data(&gif),
            Err(MarksError::InvalidImage { id: 22, .. })
        ));

        let mut truncated = good_image();
        truncated.data.truncate(4);
        assert!(matches!(
            validate_image_data(&truncated),
            Err(MarksError::InvalidImage { id: 22, .. })
        ));
        Ok(())
    }
}
