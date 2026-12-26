//! In-place text editing: rewrite the glyphs of one text run inside the page's
//! own content stream.
//!
//! The page is never flattened and nothing is drawn on top of the old text. The
//! run's showing operator is replaced in place, so the old glyphs are gone from
//! the text layer as well as the image, and the new glyphs keep the run's font,
//! size and position.
//!
//! Two ways a run can be rewritten:
//!
//! * **Reuse.** When the page font's embedded program can draw every character of
//!   the new text, the codes are written straight back into the same showing
//!   operator. Nothing else about the run changes.
//! * **Fallback.** When the program cannot draw a character (a subset font is the
//!   normal case: it carries only the glyphs the page already uses), the new text
//!   is set in a bundled open font instead, inserted at the same position with its
//!   own `/ToUnicode` so it still extracts and searches. The page font is left
//!   untouched for the text around it.
//!
//! Coverage is decided from the font program, not from `/ToUnicode` alone: a
//! `/ToUnicode` entry can name a character whose glyph is `.notdef`, and writing
//! that code would put a blank box on the page. `ttf-parser` reads the embedded
//! program and the check asks for an actual outline.
//!
//! If the new text will not fit between the run's start and the next text on the
//! line, the edit is refused and the file is not touched. Following text is never
//! moved in this version.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use lopdf::{Dictionary, Document, Object, Stream};
use pdfium_render::prelude::{PdfDocument, PdfPageObjectCommon};

/// Font used when the page font cannot draw a character. Noto Sans is licensed
/// under the SIL Open Font License 1.1, which allows bundling and embedding.
///
/// This is a build-time subset: ASCII, Latin-1, the punctuation a handout uses and
/// the handful of arrows and maths symbols that turn up in medical text, 266
/// glyphs and about 37KB instead of the full 500KB face. The full face is kept as
/// a last resort for anything outside that set, so a fallback edit does not add
/// half a megabyte to a file the user opens every day.
/// Sans fallback. Liberation Sans is drawn on Arial's own widths - the same advance
/// for every letter, by design - so a line re-emitted in it lands where the page put
/// it. A face chosen for looks alone moved a line 15 points on the first deck this
/// was tried on.
const FALLBACK_SANS: &[u8] = include_bytes!("../../assets/LiberationSans-Regular.ttf");
const FALLBACK_SANS_FULL: &[u8] = include_bytes!("../../assets/LiberationSans-Regular.ttf");
/// The page's own weight, so a bold label is bold in the substitute too. Drawing
/// bold by thickening a regular face is what makes a substituted line look heavier
/// than the page it sits on.
const FALLBACK_SANS_BOLD: &[u8] = include_bytes!("../../assets/LiberationSans-Bold.ttf");
/// Serif fallback, so a serif body line does not turn into a sans one. Liberation
/// Serif is Times' metric twin the same way.
const FALLBACK_SERIF: &[u8] = include_bytes!("../../assets/LiberationSerif-Latin.ttf");
const FALLBACK_SERIF_FULL: &[u8] = include_bytes!("../../assets/LiberationSerif-Regular.ttf");
const FALLBACK_SERIF_BOLD: &[u8] = include_bytes!("../../assets/LiberationSerif-Bold.ttf");
/// Drawn only when the metric-matched faces cannot draw a character at all: a glyph
/// at the wrong width beats a box the reader cannot read.
const FALLBACK_LAST_RESORT: &[u8] = include_bytes!("../../assets/NotoSans-Regular.ttf");
/// Resource name given to the fallback font. It never matches a page font name.
const FALLBACK_RESOURCE: &str = "RNFallback";

/// A pre-subsetted Arabic face: basic Latin, the Arabic block and the presentation
/// forms, with the shaping tables dropped because this module does the joining.
/// Embedded only when an Arabic edit actually happens.
///
/// Noto Naskh is the last resort now, not the first choice. A handout from a word
/// processor is set in DejaVu Sans or DejaVu Sans Bold, and a joined word in a
/// different family beside that line reads as a paste, not an edit. The two DejaVu
/// subsets below are the page-matched faces; this one is used only for a glyph
/// neither of them carries.
const ARABIC_SUBSET: &[u8] = include_bytes!("../../assets/NotoNaskhArabic.ttf");

const ARABIC_RESOURCE: &str = "RNArabic";
const ARABIC_BASEFONT: &str = "RNArabicNaskh";

/// DejaVu Sans, subsetted the same way: Latin, punctuation, the Arabic block and
/// the presentation forms. Matched to the page by the run's own font name, so an
/// Arabic word is set in the face the line around it is already using.
///
/// DejaVu is distributed under the Bitstream Vera/DejaVu licence, which allows
/// bundling and embedding; the notice travels inside the font's own name table.
const ARABIC_SANS: &[u8] = include_bytes!("../../assets/DejaVuSans-Arabic.ttf");
/// The bold cut of the same face, for a run whose font name says bold.
const ARABIC_SANS_BOLD: &[u8] = include_bytes!("../../assets/DejaVuSans-Bold-Arabic.ttf");

const ARABIC_SANS_RESOURCE: &str = "RNArabicSans";
const ARABIC_SANS_BASEFONT: &str = "RNFallbackArabicSans";
const ARABIC_SANS_BOLD_RESOURCE: &str = "RNArabicSansBold";
const ARABIC_SANS_BOLD_BASEFONT: &str = "RNFallbackArabicSansBold";
/// BaseFont of the embedded fallback, kept distinct from every page font.
const FALLBACK_BASEFONT: &str = "RNFallbackSans";

/// Optional restyling applied to the run being rewritten.
///
/// Everything here is expressed as text-state operators around the run's own
/// showing operator, so the page font and the glyph codes are untouched.
#[derive(Debug, Clone, Copy, Default, serde::Deserialize)]
pub struct EditStyle {
    /// New fill colour as `[r, g, b]`.
    pub color: Option<[u8; 3]>,
    /// New font size in points.
    pub font_size: Option<f32>,
    /// Translation in unrotated page space, `[dx, dy]`, applied with `Td`.
    pub move_by: Option<[f32; 2]>,
    /// Rewrite the run even when its text is the text it already has.
    ///
    /// Without this, an edit that asks for the words the run already draws writes
    /// nothing at all and the file comes back byte-identical, which is right for a
    /// plain edit and wrong for anything that wants to see how the run is drawn
    /// again - the font path's own proof, for one. With it the run is re-emitted and
    /// the bytes change, so a caller can tell a rewrite that happened from one that
    /// did not.
    pub reemit: bool,
}

impl EditStyle {
    fn is_plain(&self) -> bool {
        self.color.is_none() && self.font_size.is_none() && self.move_by.is_none()
    }
}

/// Colour operator that has to sit outside the text object, as `q`/`Q` are
/// graphics-state operators and a text object may only contain text operators.
fn style_wrapper(style: &EditStyle) -> (String, String) {
    let mut open = String::from("q ");
    if let Some([r, g, b]) = style.color {
        open.push_str(&format!(
            "{:.4} {:.4} {:.4} rg ",
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0
        ));
    }
    (open, String::from(" Q"))
}

/// Size and position, which are text operators and belong inside the text object,
/// immediately before the run's own showing operator.
fn style_inline(style: &EditStyle, seg: &Segment) -> String {
    // Leading space: the operator it is inserted in front of may have no separator
    // after the previous operator, and "Tf[" is common.
    let mut out = String::from(" ");
    if let Some(size) = style.font_size {
        out.push_str(&format!("/{} {} Tf ", seg.font, size));
    }
    if let Some([dx, dy]) = style.move_by {
        out.push_str(&format!("{dx:.4} {dy:.4} Td "));
    }
    out
}

/// Which run on which page to rewrite, addressed by PDFium character indices.
#[derive(Debug, Clone, Copy)]
pub struct RunTarget {
    /// Zero-based page index.
    pub page_index: usize,
    /// First character index, as returned by the page's text page.
    pub start: usize,
    /// One past the last character index.
    pub end: usize,
}

/// What the edit did, for logging and for the UI to report honestly.
/// Why a run had to be set in a bundled face instead of the page's own.
///
/// The two cases are different problems for the person reading the message: one is a
/// file that never carried the font, which they can fix by exporting again with fonts
/// embedded, and one is a subset that has no glyph for this particular character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FallbackFace {
    /// The file does not carry the font at all: it names a face it never embedded.
    NotInFile,
    /// The file carries the font, as a subset with no glyph for the character.
    SubsetMissing,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct EditReport {
    /// Page that was edited.
    pub page_index: usize,
    /// Font resource name the run used, e.g. `F3`.
    pub font: String,
    /// Base font name as the PDF records it.
    pub font_base: String,
    /// Font size in points.
    pub font_size: f32,
    /// Text that was removed.
    pub old_text: String,
    /// Text that replaced it.
    pub new_text: String,
    /// True when the new text was set in the bundled fallback font.
    pub used_fallback: bool,
    /// First character the page font could not draw, when `used_fallback` is true.
    pub missing_char: Option<char>,
    /// Which of the two reasons the fallback was needed, when `used_fallback` is true.
    pub fallback_face: Option<FallbackFace>,
    /// Advance width of the old text, in points.
    pub width_old: f32,
    /// Advance width of the new text, in points.
    pub width_new: f32,
    /// Room available before the next text on the line, in points.
    pub available: f32,
    /// Bounding box of the run in unrotated page space `[x0, y0, x1, y1]`.
    /// Rotate it by [`EditReport::rotation`] before drawing a highlight.
    pub rect: [f32; 4],
    /// Bounding box the new text occupies, same space as [`EditReport::rect`].
    pub rect_new: [f32; 4],
    /// Page rotation as quarter turns clockwise: 0, 1, 2 or 3.
    pub rotation: u8,
    /// True when the size was changed, so the caller knows the run no longer
    /// matches the page's original point size.
    pub resized: bool,
    /// True when the run was translated.
    pub moved: bool,
    /// How far the text that followed the edited run on the same line was moved to
    /// the right, in points. Zero when nothing followed the run or nothing had to move.
    pub shift_next: f32,
    /// How far the new text runs past the free space before the next text on the line,
    /// in points, when there was nothing left on the line to push.
    pub overrun: f32,
    /// Shift applied to the next run on the same line, in points, so the word gap
    /// after the edited run stays the same.
    /// How far the page's text layer and its content stream drifted apart before
    /// the run was found. Zero on a clean page; a small number is normal on real
    /// handouts and does not affect the edit.
    pub alignment_divergences: usize,
}

/// Why an edit was refused. Refusals leave the document untouched.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub enum RefusalKind {
    /// The new text is empty.
    EmptyText,
    /// The selected range contains no printable characters.
    NoPrintableChars,
    /// The page's text and the content stream disagree; nothing safe to do.
    AlignmentFailed,
    /// The selection covers more than one font run in a way this version cannot rewrite.
    MultiRun,
    /// The new text would collide with what follows it.
    NoRoom,
    /// The run sits in a block shape this version does not rewrite.
    UnsupportedLayout,
    /// A glyph of the run has no character in the file, so there is no text to write.
    UnnamedGlyph,
}

/// A refusal, with the numbers that justify it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Refusal {
    /// Category of refusal.
    pub kind: RefusalKind,
    /// Human-readable explanation.
    pub message: String,
}

/// Errors from an in-place text edit.
#[derive(Debug, thiserror::Error)]
pub enum EditError {
    /// `page_index` is outside the document.
    #[error("page index {0} out of range")]
    PageOutOfRange(usize),
    /// PDFium failed while reading the page's text.
    #[error("pdfium error: {0}")]
    Pdfium(String),
    /// The PDF could not be read or written.
    #[error("pdf error: {0}")]
    Pdf(String),
    /// Reading or writing the file failed.
    #[error("could not read file: {0}")]
    Io(#[from] std::io::Error),
    /// The edit was refused; the document was not changed.
    #[error("edit refused: {0}")]
    Refused(Refusal),
}

/// The saved bytes plus what happened.
pub struct EditOutcome {
    /// The complete rewritten PDF.
    pub bytes: Vec<u8>,
    /// What the edit did.
    pub report: EditReport,
}

impl RefusalKind {
    /// A stable short name for this kind of refusal, for the log and the UI.
    pub fn code(&self) -> &'static str {
        match self {
            Self::EmptyText => "empty_text",
            Self::NoPrintableChars => "no_printable_chars",
            Self::AlignmentFailed => "alignment",
            Self::MultiRun => "multi_run",
            Self::NoRoom => "no_room",
            Self::UnsupportedLayout => "unsupported_layout",
            Self::UnnamedGlyph => "unnamed_glyph",
        }
    }
}

impl Refusal {
    fn new(kind: RefusalKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.kind.code(), self.message)
    }
}

// ---------------------------------------------------------------------------
// Content stream model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum TokKind {
    Number,
    Name,
    HexString,
    LiteralString,
    ArrayStart,
    DictStart,
    DictEnd,
    Operator,
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokKind,
    bytes: Vec<u8>,
    start: usize,
    end: usize,
}

fn is_white(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | b' ')
}

fn is_delim(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

fn tokenize(data: &[u8]) -> Vec<Token> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let n = data.len();
    while i < n {
        let b = data[i];
        if is_white(b) {
            i += 1;
            continue;
        }
        if b == b'%' {
            while i < n && data[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'(' {
            let start = i;
            let mut depth = 1i32;
            i += 1;
            while i < n && depth > 0 {
                match data[i] {
                    b'\\' => i += 1,
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            let body_end = i.saturating_sub(1).max(start + 1);
            out.push(Token { kind: TokKind::LiteralString, bytes: data[start + 1..body_end].to_vec(), start, end: i });
            continue;
        }
        if b == b'<' && data.get(i + 1) != Some(&b'<') {
            let start = i;
            i += 1;
            let body_start = i;
            while i < n && data[i] != b'>' {
                i += 1;
            }
            out.push(Token { kind: TokKind::HexString, bytes: data[body_start..i].to_vec(), start, end: (i + 1).min(n) });
            i += 1;
            continue;
        }
        if b == b'<' && data.get(i + 1) == Some(&b'<') {
            out.push(Token { kind: TokKind::DictStart, bytes: b"<<".to_vec(), start: i, end: i + 2 });
            i += 2;
            continue;
        }
        if b == b'>' && data.get(i + 1) == Some(&b'>') {
            out.push(Token { kind: TokKind::DictEnd, bytes: b">>".to_vec(), start: i, end: i + 2 });
            i += 2;
            continue;
        }
        if b == b'[' {
            out.push(Token { kind: TokKind::ArrayStart, bytes: vec![b'['], start: i, end: i + 1 });
            i += 1;
            continue;
        }
        if b == b']' {
            i += 1;
            continue;
        }
        if b == b'/' {
            let start = i;
            i += 1;
            let body = i;
            while i < n && !is_white(data[i]) && !is_delim(data[i]) {
                i += 1;
            }
            out.push(Token { kind: TokKind::Name, bytes: data[body..i].to_vec(), start, end: i });
            continue;
        }
        let start = i;
        while i < n && !is_white(data[i]) && !is_delim(data[i]) {
            i += 1;
        }
        if i == start {
            i += 1;
        }
        let word = data[start..i].to_vec();
        let kind = if std::str::from_utf8(&word).ok().and_then(|s| s.parse::<f32>().ok()).is_some() {
            TokKind::Number
        } else {
            TokKind::Operator
        };
        out.push(Token { kind, bytes: word, start, end: i });
    }
    out
}

#[derive(Debug, Clone)]
pub(crate) enum Item {
    Codes(Vec<u16>),
    Kern(f32),
}

#[derive(Debug, Clone)]
pub(crate) struct Segment {
    font: String,
    size: f32,
    items: Vec<Item>,
    start: usize,
    end: usize,
    /// Text matrix in force when the showing operator runs, `[a b c d e f]`.
    tm: [f32; 6],
    /// True when a positioning operator set this show's place, so it does not
    /// depend on where the previous show left the pen.
    positioned: bool,
    /// The transform in force when the block was drawn: the page's `cm` stack.
    /// Without it, text inside a scaled, shifted or flipped group is placed
    /// somewhere other than where the page puts it.
    ctm: [f32; 6],
    char_spacing: f32,
    word_spacing: f32,
    horizontal_scale: f32,
}

impl Segment {
    /// The text matrix with the surrounding transform applied: where the glyphs
    /// actually land on the page.
    fn device(&self) -> [f32; 6] {
        mul(self.tm, self.ctm)
    }

    /// Where `x` along the run lands on the page, in unrotated page space.
    fn device_at(&self, x: f32) -> (f32, f32) {
        let m = self.device();
        (m[0] * x + m[4], m[1] * x + m[5])
    }

    /// How many page points one point of text space covers horizontally.
    fn device_x_scale(&self) -> f32 {
        let m = self.device();
        if m[0].abs() < 0.01 {
            1.0
        } else {
            m[0]
        }
    }

    /// How many page points one point of text space covers vertically.
    fn device_y_scale(&self) -> f32 {
        let m = self.device();
        if m[3].abs() < 0.01 { 1.0 } else { m[3] }
    }

    fn codes(&self) -> Vec<u16> {
        let mut out = Vec::new();
        for item in &self.items {
            if let Item::Codes(c) = item {
                out.extend_from_slice(c);
            }
        }
        out
    }
}

#[derive(Debug, Clone)]
struct Block {
    start: usize,
    end: usize,
    segments: Vec<Segment>,
}

fn mul(m1: [f32; 6], m2: [f32; 6]) -> [f32; 6] {
    let [a1, b1, c1, d1, e1, f1] = m1;
    let [a2, b2, c2, d2, e2, f2] = m2;
    [
        a1 * a2 + b1 * c2,
        a1 * b2 + b1 * d2,
        c1 * a2 + d1 * c2,
        c1 * b2 + d1 * d2,
        e1 * a2 + f1 * c2 + e2,
        e1 * b2 + f1 * d2 + f2,
    ]
}

/// A point on the page, turned back into the coordinates of a transform's own space.
///
/// A text object written next to a block inherits that block's `cm`, so the place on the
/// page has to be given to `Tm` in the block's text space, not the page's. With no
/// transform in force the two are the same numbers.
fn inverse_point(m: [f32; 6], x: f32, y: f32) -> (f32, f32) {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-9 {
        return (x, y);
    }
    let dx = x - m[4];
    let dy = y - m[5];
    ((m[3] * dx - m[2] * dy) / det, (m[0] * dy - m[1] * dx) / det)
}

fn unescape(raw: &[u8]) -> Vec<u16> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let b = raw[i];
        if b == b'\\' && i + 1 < raw.len() {
            let n = raw[i + 1];
            let mapped = match n {
                b'n' => Some(10u8),
                b'r' => Some(13),
                b't' => Some(9),
                b'b' => Some(8),
                b'f' => Some(12),
                b'(' => Some(b'('),
                b')' => Some(b')'),
                b'\\' => Some(b'\\'),
                _ => None,
            };
            if let Some(m) = mapped {
                out.push(m as u16);
                i += 2;
                continue;
            }
            if n.is_ascii_digit() {
                let mut k = 1;
                while k < 3 && i + 1 + k < raw.len() && raw[i + 1 + k].is_ascii_digit() {
                    k += 1;
                }
                if let Ok(v) = u32::from_str_radix(std::str::from_utf8(&raw[i + 1..i + 1 + k]).unwrap_or("0"), 8) {
                    out.push((v & 0xFF) as u16);
                }
                i += 1 + k;
                continue;
            }
            i += 2;
            continue;
        }
        out.push(b as u16);
        i += 1;
    }
    out
}

/// Codes from a hex string.
///
/// A single-byte font gives one code per byte pair. A Type0 font with an
/// Identity-H encoding draws two-byte codes, and reading those as bytes splits
/// every character in half: the high byte becomes a code of its own, the low byte
/// another, and neither decodes to the letter the page shows.
fn hex_codes(raw: &[u8]) -> Vec<u16> {
    hex_codes_for(raw, false)
}

fn hex_codes_for(raw: &[u8], two_byte: bool) -> Vec<u16> {
    let mut out = Vec::new();
    if two_byte {
        let mut i = 0;
        while i + 3 < raw.len() {
            if let Ok(v) = u16::from_str_radix(std::str::from_utf8(&raw[i..i + 4]).unwrap_or("0"), 16) {
                out.push(v);
            }
            i += 4;
        }
        return out;
    }
    let mut i = 0;
    while i + 1 < raw.len() {
        if let Ok(v) = u16::from_str_radix(std::str::from_utf8(&raw[i..i + 2]).unwrap_or("0"), 16) {
            out.push(v);
        }
        i += 2;
    }
    if raw.len() % 2 == 1 {
        if let Ok(v) = u16::from_str_radix(std::str::from_utf8(&raw[raw.len() - 1..]).unwrap_or("0"), 16) {
            out.push(v);
        }
    }
    out
}

fn num(tok: &Token) -> Option<f32> {
    std::str::from_utf8(&tok.bytes).ok()?.parse().ok()
}

fn parse_blocks(data: &[u8]) -> Vec<Block> {
    parse_blocks_with(data, &BTreeSet::new())
}

/// Parses the page, knowing which font resources draw two-byte codes.
fn parse_blocks_with(data: &[u8], two_byte_fonts: &BTreeSet<String>) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut ops: Vec<Token> = Vec::new();
    let mut in_bt = false;
    let mut segments: Vec<Segment> = Vec::new();
    let mut bt_start = 0usize;
    let mut tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut tlm = tm;
    let mut font = String::new();
    let mut size = 0.0f32;
    let mut tc = 0.0f32;
    let mut tw = 0.0f32;
    let mut tz = 1.0f32;
    // The graphics state stack: `q` pushes it, `Q` pops it, `cm` changes it.
    let mut ctm = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut ctm_stack: Vec<[f32; 6]> = Vec::new();
    // Set by Tm/Td/TD/T*/'/`"` and consumed by the next show, so a show that
    // follows one is placed on its own and cannot be shifted by an edit before it.
    let mut positioned = false;

    for tok in tokenize(data) {
        if tok.kind != TokKind::Operator {
            ops.push(tok);
            continue;
        }
        match tok.bytes.as_slice() {
            b"BT" => {
                in_bt = true;
                bt_start = tok.start;
                segments.clear();
                tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                tlm = tm;
                positioned = true;
                ops.clear();
            }
            b"ET" => {
                if in_bt {
                    blocks.push(Block { start: bt_start, end: tok.end, segments: std::mem::take(&mut segments) });
                }
                in_bt = false;
                ops.clear();
            }
            b"q" => {
                ctm_stack.push(ctm);
                ops.clear();
            }
            b"Q" => {
                if let Some(restored) = ctm_stack.pop() {
                    ctm = restored;
                }
                ops.clear();
            }
            b"cm" => {
                if ops.len() >= 6 {
                    let m = &ops[ops.len() - 6..];
                    let matrix = [
                        num(&m[0]).unwrap_or(1.0),
                        num(&m[1]).unwrap_or(0.0),
                        num(&m[2]).unwrap_or(0.0),
                        num(&m[3]).unwrap_or(1.0),
                        num(&m[4]).unwrap_or(0.0),
                        num(&m[5]).unwrap_or(0.0),
                    ];
                    ctm = mul(matrix, ctm);
                }
                ops.clear();
            }
            _ if !in_bt => ops.clear(),
            b"Tf" => {
                if ops.len() >= 2 && ops[ops.len() - 2].kind == TokKind::Name {
                    font = String::from_utf8_lossy(&ops[ops.len() - 2].bytes).into_owned();
                    size = num(&ops[ops.len() - 1]).unwrap_or(0.0);
                }
                ops.clear();
            }
            b"Td" | b"TD" => {
                if ops.len() >= 2 {
                    let tx = num(&ops[ops.len() - 2]).unwrap_or(0.0);
                    let ty = num(&ops[ops.len() - 1]).unwrap_or(0.0);
                    tlm = mul([1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                    tm = tlm;
                    positioned = true;
                }
                ops.clear();
            }
            b"Tm" => {
                if ops.len() >= 6 {
                    let m = &ops[ops.len() - 6..];
                    tm = [
                        num(&m[0]).unwrap_or(1.0),
                        num(&m[1]).unwrap_or(0.0),
                        num(&m[2]).unwrap_or(0.0),
                        num(&m[3]).unwrap_or(1.0),
                        num(&m[4]).unwrap_or(0.0),
                        num(&m[5]).unwrap_or(0.0),
                    ];
                    tlm = tm;
                    positioned = true;
                }
                ops.clear();
            }
            b"Tc" => {
                tc = ops.last().and_then(num).unwrap_or(0.0);
                ops.clear();
            }
            b"Tw" => {
                tw = ops.last().and_then(num).unwrap_or(0.0);
                ops.clear();
            }
            b"Tz" => {
                tz = ops.last().and_then(num).unwrap_or(100.0) / 100.0;
                ops.clear();
            }
            b"T*" => {
                tlm = mul([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], tlm);
                tm = tlm;
                positioned = true;
                ops.clear();
            }
            b"Tj" | b"'" | b"\"" | b"TJ" => {
                let mut items = Vec::new();
                let mut start = tok.start;
                let mut array_start = None;
                for t in &ops {
                    match t.kind {
                        TokKind::ArrayStart => {
                            if array_start.is_none() {
                                array_start = Some(t.start);
                            }
                        }
                        TokKind::HexString => {
                            if array_start.is_none() {
                                start = t.start;
                            }
                            items.push(Item::Codes(hex_codes_for(
                                &t.bytes,
                                two_byte_fonts.contains(&font),
                            )));
                        }
                        TokKind::LiteralString => {
                            if array_start.is_none() {
                                start = t.start;
                            }
                            items.push(Item::Codes(if two_byte_fonts.contains(&font) {
                                pair_bytes(&unescape(&t.bytes))
                            } else {
                                unescape(&t.bytes)
                            }));
                        }
                        TokKind::Number => {
                            if let Some(v) = num(t) {
                                items.push(Item::Kern(v));
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(a) = array_start {
                    start = a;
                }
                segments.push(Segment {
                    font: font.clone(),
                    size,
                    items,
                    start,
                    end: tok.end,
                    tm,
                    positioned,
                    ctm,
                    char_spacing: tc,
                    word_spacing: tw,
                    horizontal_scale: tz,
                });
                // ' and " move to the next line first, so they place themselves.
                positioned = tok.bytes.as_slice() == b"'" || tok.bytes.as_slice() == b"\"";
                ops.clear();
            }
            _ => ops.clear(),
        }
    }
    blocks
}

/// A literal string's bytes read as two-byte codes.
fn pair_bytes(bytes: &[u16]) -> Vec<u16> {
    bytes
        .chunks(2)
        .map(|pair| {
            let hi = pair[0] & 0xFF;
            let lo = pair.get(1).copied().unwrap_or(0) & 0xFF;
            (hi << 8) | lo
        })
        .collect()
}

fn format_codes(codes: &[u16], two_byte: bool) -> String {
    let mut out = String::from("<");
    for c in codes {
        if two_byte {
            out.push_str(&format!("{:04X}", *c));
        } else {
            out.push_str(&format!("{:02X}", *c & 0xFF));
        }
    }
    out.push('>');
    out
}

/// The `/ActualText` string for a run: its text in the order the page draws it.
///
/// A lam-alef is one glyph standing for two letters, and its `/ToUnicode` entry alone
/// gives the pair back reversed: the reader reorders the run right to left and the two
/// letters go with it. A marked-content span carrying `/ActualText` is the entry a
/// reader trusts instead, and every reader tested returns it as written here, after the
/// same reordering. So the text is handed over back to front, and comes back as it was
/// typed.
fn actual_text_string(text: &str) -> String {
    let mut out = String::from("<FEFF");
    for ch in text.chars().rev() {
        out.push_str(&format!("{:04X}", ch as u32));
    }
    out.push('>');
    out
}

fn build_array(items: &[Item], two_byte: bool) -> String {
    let mut parts = Vec::new();
    for item in items {
        match item {
            Item::Codes(c) => parts.push(format_codes(c, two_byte)),
            Item::Kern(k) => parts.push(format!("{k}")),
        }
    }
    format!("[{}]", parts.join(" "))
}

// ---------------------------------------------------------------------------
// PDF font model
// ---------------------------------------------------------------------------

/// How wide a font's character codes are, as far as the file confirms it.
///
/// Tw applies to the single-byte code 32, and only in a composite font when its
/// CMap gives 32 a one-byte code. Reading a composite font as two-byte when its
/// CMap also defines one-byte codes would put every width off by a byte, so that
/// case is a refusal rather than a guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Codespace {
    /// A simple font: every code is one byte.
    OneByte,
    /// A composite font whose CMap defines two-byte codes only, like Identity-H.
    TwoByte,
    /// A composite font whose CMap also defines one-byte codes.
    Mixed,
    /// A composite font whose encoding the file does not let us read.
    Unconfirmed,
}

/// The code widths an embedded CMap defines, read from its codespace ranges:
/// `<00> <80>` is one byte, `<0000> <FFFF>` is two.
fn codespace_of(cmap: &[u8]) -> Codespace {
    let text = String::from_utf8_lossy(cmap);
    let mut one = false;
    let mut two = false;
    let mut rest: &str = &text;
    while let Some(at) = rest.find("begincodespacerange") {
        let body = &rest[at + "begincodespacerange".len()..];
        let Some(end) = body.find("endcodespacerange") else { break };
        for entry in body[..end].split('<').skip(1) {
            let Some(close) = entry.find('>') else { continue };
            match entry[..close].trim().len() / 2 {
                1 => one = true,
                2 => two = true,
                _ => {}
            }
        }
        rest = &body[end..];
    }
    match (one, two) {
        (true, _) => Codespace::Mixed,
        (false, true) => Codespace::TwoByte,
        (false, false) => Codespace::Unconfirmed,
    }
}

/// The code widths a font dictionary's /Encoding defines.
fn codespace_of_font(doc: &Document, dict: &Dictionary, two_byte: bool) -> Codespace {
    if !two_byte {
        return Codespace::OneByte;
    }
    let Ok(obj) = dict.get(b"Encoding") else {
        return Codespace::Unconfirmed;
    };
    match resolve(doc, obj) {
        // Identity-H and Identity-V are two-byte by definition, so no single-byte
        // code 32 exists in them and Tw never applies.
        Object::Name(name) => match name.as_slice() {
            b"Identity-H" | b"Identity-V" => Codespace::TwoByte,
            _ => Codespace::Unconfirmed,
        },
        Object::Stream(_) => stream_bytes(doc, obj)
            .map(|data| codespace_of(&data))
            .unwrap_or(Codespace::Unconfirmed),
        _ => Codespace::Unconfirmed,
    }
}

pub(crate) struct FontInfo {
    base: String,
    two_byte: bool,
    to_unicode: BTreeMap<u16, char>,
    widths: BTreeMap<u16, f32>,
    missing_width: f32,
    program: Option<Vec<u8>>,
    identity_codes: bool,
    /// How wide the codes are, from the font's encoding: the word-spacing rule and
    /// the refusal for a CMap whose codes cannot be trusted both read this.
    codespace: Codespace,
    /// True when the file itself carries no `/ToUnicode` and the map above was read
    /// from the font's encoding instead. A page font like that can draw a new glyph
    /// but cannot name it, so an edit gives it a text map of its own.
    encoding_only: bool,
    /// Codes whose `/ToUnicode` entry names more than one character - a ligature
    /// standing for "fi", say. The map keeps the first character so the text layer
    /// still reads, but such a code must never be chosen to draw that character: it
    /// draws the whole ligature.
    multi_char_codes: BTreeSet<u16>,
    /// True when the font's `/Encoding` carries `/Differences`, which names glyphs
    /// rather than characters. The codes are then not glyph numbers, and the
    /// program's own cmap cannot be read as if they were.
    has_differences: bool,
    /// True when the font dictionary carries an `/Encoding` of any shape: a name
    /// like `/WinAnsiEncoding`, a dictionary with only a `/BaseEncoding`, or one
    /// with `/Differences`. Its presence is the file saying how its codes map to
    /// characters, which is the opposite of the codes being the program's own.
    encoding_present: bool,
    /// True when the descriptor marks the font symbolic (`/Flags` bit 3). A symbolic
    /// font is one whose codes are its own character set rather than a named one, so
    /// its own cmap is the map - which is the only footing on which a code may be
    /// asked of the program as a glyph number.
    symbolic: bool,
    /// The code range the file declares in `/FirstChar` and `/LastChar`. A code
    /// outside it is not part of this font.
    first_char: u16,
    last_char: u16,
}

impl FontInfo {
    /// The code's advance in thousandths of text space, from the font's own
    /// /Widths, or /W for a CID font, with /DW or /MissingWidth behind it.
    /// `None` when the file gives no width for the code at all, which the
    /// measuring path treats as a refusal rather than a number to guess.
    fn width_units(&self, code: u16) -> Option<f32> {
        if let Some(w) = self.widths.get(&code) {
            return Some(*w);
        }
        if self.missing_width.abs() > f32::EPSILON {
            return Some(self.missing_width);
        }
        None
    }

    /// The advance of one code in points at `size`, with the 1000/500 guess
    /// standing in for a code the file gives no width for. The editing path has
    /// always used this; measuring for the wrap does not, because a guessed width
    /// is exactly what moves glyphs to the wrong place. See `measure_run`.
    fn advance(&self, code: u16, size: f32) -> f32 {
        let fallback = if self.two_byte { 1000.0 } else { 500.0 };
        self.width_units(code).unwrap_or(fallback) / 1000.0 * size
    }

    /// Whether word spacing moves this code. Tw applies to the single-byte code
    /// 32 only; in a composite font the codes are not one byte, so a 32 there is
    /// part of a two-byte code and Tw leaves it alone.
    fn word_spacing_applies(&self, code: u16) -> bool {
        self.codespace == Codespace::OneByte && code == 32
    }

    /// Refuses when the embedded program says the code draws no glyph. A font
    /// with no program, or one whose cmap is not keyed by codes, gives no evidence
    /// either way and does not refuse: the advance still comes from the file's own
    /// /Widths.
    fn check_glyph(&self, code: u16, face: &ttf_parser::Face<'_>) -> Result<(), WidthRefusal> {
        /* A composite font's advance comes from /W and /DW, and the caller has
           already found it before asking this question; what the program thinks of
           the code cannot change the width. The check was written for simple fonts,
           where the program is the only thing that says a code draws anything, and
           applied to both: a CID font carrying a Macintosh cmap that answers every
           code with .notdef then refused a code whose width the file had stated
           plainly, and the page lost its edit for a glyph nobody was drawing. */
        if self.two_byte {
            return Ok(());
        }
        let Some(gid) = self.gid_for_code(code, face) else { return Ok(()) };
        let draws = gid.0 != 0
            && (face.glyph_bounding_box(gid).is_some() || face.glyph_hor_advance(gid).unwrap_or(0) > 0);
        if draws {
            Ok(())
        } else {
            Err(WidthRefusal::new(
                WidthRefusalKind::NoGlyph,
                format!("{}: code {code} draws no glyph in the embedded font", self.base),
            ))
        }
    }
    /// The glyph that draws `ch`, for a code that stands for it.
    ///
    /// A composite font's codes are glyph numbers, or are mapped to them by its own
    /// CMap. A simple font's codes are its encoding's, so the program is asked for the
    /// glyph of the character itself. Asking a simple font's program for glyph number
    /// `code` finds nothing on every subset PowerPoint and Word write, because those
    /// carry only Unicode cmap subtables - which is why every run in Arial or Times
    /// was drawn with a bundled substitute face.
    fn glyph_for(&self, ch: char, code: u16, face: &ttf_parser::Face<'_>) -> Option<ttf_parser::GlyphId> {
        if self.two_byte {
            return self.gid_for_code(code, face);
        }
        face.glyph_index(ch)
    }

    /// True when the embedded program carries a subtable keyed by Unicode points.
    ///
    /// LibreOffice and Word write their subsets with a Macintosh cmap and nothing
    /// else, so the program cannot be asked which glyph draws a character: every
    /// answer is "none". The /ToUnicode map is then the only evidence about the
    /// codes, and the program still answers about the code itself.
    fn has_unicode_cmap(&self, face: &ttf_parser::Face<'_>) -> bool {
        let Some(cmap) = face.tables().cmap else { return false };
        let mut unicode = false;
        for subtable in cmap.subtables {
            if subtable.is_unicode() {
                unicode = true;
            }
        }
        unicode
    }

    /// The glyph a code draws, asked of the character when the program can answer
    /// about characters and of the code when it cannot.
    fn glyph_for_candidate(
        &self,
        ch: char,
        code: u16,
        face: &ttf_parser::Face<'_>,
    ) -> Option<ttf_parser::GlyphId> {
        /* A composite font's codes are CIDs. `/CIDToGIDMap`, not the embedded
           program's own cmap, decides which glyph a code draws, and an Identity-H
           subset usually carries no Unicode cmap at all. Asking the cmap first refused
           every such font and sent the run to the substitute face - a font that worked
           in 0.1.54 stopped working. */
        if self.two_byte {
            return self.gid_for_code(code, face);
        }
        if self.has_unicode_cmap(face) {
            return self.glyph_for(ch, code, face);
        }
        /* No Unicode cmap, so the code itself has to draw the glyph. That is only
           true when the codes really are the program's own, and the file has to say
           so before it is believed: */
        if self.encoding_only {
            return None;
        }
        /* A `/Differences` array names glyphs by a route of its own, so the codes are
           not glyph numbers whatever else the font says. */
        if self.has_differences {
            return None;
        }
        /* A font that carries an `/Encoding` is telling us its codes are characters
           in a named set. The one font that may still be read this way is a symbolic
           one, whose codes are its own character set by declaration. */
        if self.encoding_present && !self.symbolic {
            return None;
        }
        /* The code has to be one the file gives a width for. That entry is the only
           evidence that the code belongs to this font's own set, and it is required
           outright: `/MissingWidth` is deliberately not consulted here, so a code the
           `/Widths` array leaves out cannot pass on a default width. */
        if !self.widths.get(&code).map(|w| *w > 0.0).unwrap_or(false) {
            return None;
        }
        /* Outside the range the file declares, the code is not part of this font. */
        if code < self.first_char || code > self.last_char {
            return None;
        }
        /* Code 0 is .notdef by definition in every table that maps it. */
        if code == 0 {
            return None;
        }
        self.gid_for_code_strict(code, face)
    }

    /// True when code 32 in this font can only ever be the space.
    ///
    /// Word spacing (`Tw`) is applied to a one-byte code 32 and to nothing else, so in
    /// a font whose codes are one byte wide a letter at code 32 would move whenever
    /// `Tw` is set. A composite font's codes are CIDs: 32 there is an ordinary number,
    /// and reserving it took a letter away.
    fn code_32_is_reserved_for_the_space(&self) -> bool {
        !self.two_byte
    }

    /// The code that draws `ch`, or `None` when the font cannot be trusted for it.
    fn code_for(&self, ch: char, face: &ttf_parser::Face<'_>) -> Option<u16> {
        let mut cands: Vec<u16> = self
            .to_unicode
            .iter()
            /* A code whose /ToUnicode entry names more than one character draws the
               whole entry - an "fi" ligature, say - so it must never stand for the
               one character the map keeps. */
            .filter(|(code, u)| **u == ch && !self.multi_char_codes.contains(code))
            .map(|(c, _)| *c)
            .collect();
        cands.sort_unstable();
        cands.dedup();
        /* Word spacing is applied to code 32 and to nothing else, and in a
           /FirstChar 0 subset code 32 can be an ordinary letter. Choosing it for a
           letter would move the line whenever Tw is set, so it is only ever used
           for a space. */
        /* Word spacing is applied to a one-byte code 32 and to nothing else. In a
           composite font 32 is an ordinary CID, and banning it took a letter away. */
        if self.code_32_is_reserved_for_the_space() && ch != ' ' && ch != '\u{a0}' {
            cands.retain(|code| *code != 32);
        }
        if ch == ' ' || ch == '\u{a0}' {
            let good: Vec<u16> = cands
                .into_iter()
                .filter(|c| {
                    self.glyph_for_candidate(ch, *c, face)
                        .and_then(|g| face.glyph_hor_advance(g))
                        .map(|a| a > 0)
                        .unwrap_or(false)
                })
                .collect();
            return if good.len() == 1 { Some(good[0]) } else { None };
        }
        let good: Vec<u16> = cands
            .into_iter()
            .filter(|c| {
                self.glyph_for_candidate(ch, *c, face)
                    .and_then(|g| face.glyph_bounding_box(g))
                    .is_some()
            })
            .collect();
        if good.len() == 1 {
            return Some(good[0]);
        }
        if good.len() > 1 {
            /* Two codes for one character are only interchangeable when they draw the
               same glyph and claim the same width; otherwise the answer would move the
               line by a width nobody chose. */
            let first = self.glyph_for_candidate(ch, good[0], face);
            let width = self.widths.get(&good[0]).copied();
            if good
                .iter()
                .all(|c| self.glyph_for_candidate(ch, *c, face) == first && self.widths.get(c).copied() == width)
            {
                return Some(good[0]);
            }
        }
        None
    }

    /// Glyph index for a raw code. Only subtables keyed by codes rather than
    /// Unicode points are usable here; anything else counts as unknown.
    fn gid_for_code(&self, code: u16, face: &ttf_parser::Face<'_>) -> Option<ttf_parser::GlyphId> {
        if let Some(cmap) = face.tables().cmap {
            for subtable in cmap.subtables {
                if subtable.is_unicode() {
                    continue;
                }
                if let Some(g) = subtable.glyph_index(code as u32) {
                    /* Glyph 0 is .notdef: a subtable that answers with it is a
                       subtable that does not know the code, not one that says the
                       code draws nothing. Liberation's Macintosh format 6 table maps
                       all of 0..255 that way, and taking it as an answer turned every
                       such code into a missing glyph. */
                    if g.0 != 0 {
                        return Some(g);
                    }
                }
            }
        }
        if self.identity_codes {
            return Some(ttf_parser::GlyphId(code));
        }
        None
    }

    /// Glyph index for a code, accepting only a real answer from the program's own
    /// table. The identity guess `gid_for_code` falls back to is not allowed here:
    /// a code nobody verified would draw a glyph nobody checked.
    fn gid_for_code_strict(&self, code: u16, face: &ttf_parser::Face<'_>) -> Option<ttf_parser::GlyphId> {
        let cmap = face.tables().cmap?;
        let mut answers: Vec<ttf_parser::GlyphId> = Vec::new();
        for subtable in cmap.subtables {
            if subtable.is_unicode() {
                continue;
            }
            if let Some(g) = subtable.glyph_index(code as u32) {
                answers.push(g);
            }
        }
        agreed_glyph(&answers)
    }

    /// Maps every character of `text` to a code, or names the first it cannot draw.
    fn plan(&self, text: &str) -> (Option<Vec<u16>>, Option<char>) {
        let Some(program) = &self.program else {
            return (None, text.chars().next());
        };
        let Ok(face) = ttf_parser::Face::parse(program, 0) else {
            return (None, text.chars().next());
        };
        let mut out = Vec::new();
        for ch in text.chars() {
            match self.code_for(ch, &face) {
                Some(c) => out.push(c),
                None => return (None, Some(ch)),
            }
        }
        (Some(out), None)
    }
}

/// The one glyph every table agrees the code draws.
///
/// Two tables that answer differently are two claims about what a code draws, and
/// nothing in the file chooses between them, so the answer is no answer. A glyph id
/// of 0 is .notdef - the code draws an empty box, not a letter - so that is no
/// answer either, whichever tables agree on it.
fn agreed_glyph(answers: &[ttf_parser::GlyphId]) -> Option<ttf_parser::GlyphId> {
    let first = *answers.first()?;
    if answers.iter().any(|g| *g != first) {
        return None;
    }
    if first.0 == 0 {
        return None;
    }
    Some(first)
}

fn parse_to_unicode(data: &[u8]) -> (BTreeMap<u16, char>, BTreeSet<u16>) {
    let text = String::from_utf8_lossy(data);
    let mut map = BTreeMap::new();
    /* A destination that names more than one character is a ligature or a similar
       many-to-one entry. The text layer keeps its first character, but the code is
       remembered so that no edit ever picks it to draw that character. */
    let mut multi: BTreeSet<u16> = BTreeSet::new();
    // A destination can name more than one character; the first one is what the
    // text layer can carry, so that is what is kept. The units are UTF-16, so a
    // destination of six bytes is three characters, not one number that overflowed.
    let first_char = |hex: &str| -> Option<char> {
        char::decode_utf16(hex_utf16(hex)).next().and_then(|r| r.ok())
    };
    for (open, close) in [("beginbfchar", "endbfchar"), ("beginbfrange", "endbfrange")] {
        let mut rest: &str = &text;
        while let Some(idx) = rest.find(open) {
            let after = &rest[idx + open.len()..];
            let Some(end) = after.find(close) else { break };
            let body = &after[..end];
            // Read the body as a run of hex strings and array brackets, in order.
            let mut tokens: Vec<Token2> = Vec::new();
            let mut current: Option<String> = None;
            for ch in body.chars() {
                match ch {
                    '<' => current = Some(String::new()),
                    '>' => {
                        if let Some(hex) = current.take() {
                            let hex = hex.trim().to_string();
                            if !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                                tokens.push(Token2::Hex(hex));
                            }
                        }
                    }
                    '[' => {
                        current = None;
                        tokens.push(Token2::Open);
                    }
                    ']' => {
                        current = None;
                        tokens.push(Token2::Close);
                    }
                    c if current.is_some() => {
                        if let Some(buf) = current.as_mut() {
                            buf.push(c);
                        }
                    }
                    _ => {}
                }
            }
            if open == "beginbfchar" {
                for pair in tokens.chunks(2) {
                    if let [Token2::Hex(src), Token2::Hex(dst)] = pair {
                        let Some(code) = u32::from_str_radix(src, 16).ok() else { continue };
                        if names_several_characters(dst) {
                            multi.insert(code as u16);
                        }
                        if let Some(ch) = first_char(dst) {
                            map.insert(code as u16, ch);
                        }
                    }
                }
            } else {
                // Either `<lo> <hi> <dst>` for a run, or `<lo> <hi> [<dst> ...]` for
                // a list. The list form is what most generators emit, and reading it
                // as a run would map every code in the range to the same letter.
                let mut i = 0usize;
                while i + 2 < tokens.len() {
                    let (Token2::Hex(lo_hex), Token2::Hex(hi_hex)) = (&tokens[i], &tokens[i + 1]) else {
                        i += 1;
                        continue;
                    };
                    let (Ok(lo), Ok(hi)) = (
                        u32::from_str_radix(lo_hex, 16),
                        u32::from_str_radix(hi_hex, 16),
                    ) else {
                        i += 1;
                        continue;
                    };
                    match &tokens[i + 2] {
                        Token2::Hex(dst) => {
                            let start = hex_utf16(dst).first().copied().unwrap_or(0) as u32;
                            let names_several = names_several_characters(dst);
                            for (offset, code) in (lo..=hi).enumerate() {
                                let value = start.wrapping_add(offset as u32);
                                if names_several {
                                    multi.insert(code as u16);
                                }
                                if let Some(ch) = char::from_u32(value) {
                                    map.insert(code as u16, ch);
                                }
                            }
                            i += 3;
                        }
                        Token2::Open => {
                            let mut j = i + 3;
                            let mut offset = 0u32;
                            while j < tokens.len() {
                                match &tokens[j] {
                                    Token2::Hex(dst) => {
                                        if names_several_characters(dst) {
                                            let code = lo.wrapping_add(offset);
                                            if code <= hi {
                                                multi.insert(code as u16);
                                            }
                                        }
                                        if let Some(ch) = first_char(dst) {
                                            let code = lo.wrapping_add(offset);
                                            if code <= hi {
                                                map.insert(code as u16, ch);
                                            }
                                        }
                                        offset = offset.wrapping_add(1);
                                        j += 1;
                                    }
                                    Token2::Close => {
                                        j += 1;
                                        break;
                                    }
                                    Token2::Open => j += 1,
                                }
                            }
                            i = j;
                        }
                        Token2::Close => i += 1,
                    }
                }
            }
            rest = &after[end..];
        }
    }
    (map, multi)
}

/// The UTF-16 units a destination hex string names. `006600660069` is three
/// characters; reading it as one number overflows and the entry is lost.
fn hex_utf16(hex: &str) -> Vec<u16> {
    let digits: Vec<u16> = hex
        .trim()
        .chars()
        .filter_map(|c| c.to_digit(16).map(|d| d as u16))
        .collect();
    digits
        .chunks(4)
        .filter(|unit| unit.len() == 4)
        .map(|unit| (unit[0] << 12) | (unit[1] << 8) | (unit[2] << 4) | unit[3])
        .collect()
}

/// True when a destination names more than one character. A surrogate pair is two
/// UTF-16 units and one character, so the units are decoded before they are counted;
/// counting units would mark an emoji as a ligature.
fn names_several_characters(hex: &str) -> bool {
    char::decode_utf16(hex_utf16(hex)).count() > 1
}

enum Token2 {
    /// The hex string exactly as the file wrote it. A destination can name several
    /// UTF-16 units - an "ffi" ligature is three - and a number cannot carry them.
    Hex(String),
    Open,
    Close,
}

fn resolve<'a>(doc: &'a Document, obj: &'a Object) -> &'a Object {
    let mut current = obj;
    for _ in 0..8 {
        match current {
            Object::Reference(id) => match doc.get_object(*id) {
                Ok(next) => current = next,
                Err(_) => return current,
            },
            _ => return current,
        }
    }
    current
}

fn stream_bytes(doc: &Document, obj: &Object) -> Option<Vec<u8>> {
    match resolve(doc, obj) {
        Object::Stream(s) => s.decompressed_content().ok(),
        _ => None,
    }
}

fn dict_number(dict: &Dictionary, key: &str) -> Option<f32> {
    match dict.get(key.as_bytes()).ok()? {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(r) => Some(*r as f32),
        _ => None,
    }
}

/// True when the font dictionary says its two-byte codes are glyph indices.
///
/// A Type0 font with an `Identity-H` or `Identity-V` encoding and an identity
/// `/CIDToGIDMap` draws each two-byte code as the glyph with that index: the
/// encoding says the code is the CID, and the map says the CID is the glyph index.
/// That is a statement about the file's own structure, so it is read from the font
/// dictionary. Proving it from the embedded program instead - which is what
/// `check_identity` below does - fails on every subset that carries only Unicode
/// cmap subtables, and that is what Canva and PowerPoint both write. On such a file
/// no run could ever be drawn in the page's own face, so every edit came out in a
/// bundled substitute: the text was right and the typeface was not.
fn declared_identity(doc: &Document, dict: &Dictionary) -> bool {
    let Ok(encoding) = dict.get(b"Encoding") else { return false };
    let Object::Name(name) = resolve(doc, encoding) else { return false };
    if !matches!(name.as_slice(), b"Identity-H" | b"Identity-V") {
        return false;
    }
    let Ok(Object::Array(descendants)) = dict.get(b"DescendantFonts") else { return false };
    let Some(first) = descendants.first() else { return false };
    let Ok(descendant) = resolve(doc, first).as_dict() else { return false };
    match descendant.get(b"CIDToGIDMap") {
        // Absent means Identity, which is the specification's default.
        Err(_) => true,
        Ok(map) => matches!(resolve(doc, map), Object::Name(n) if n.as_slice() == b"Identity"),
    }
}

/// True when the program maps every code the page uses to the glyph of the same
/// number, which is how subset fonts from common producers look.
///
/// This is the evidence available when the font dictionary does not say: a simple
/// font whose program happens to be keyed by code, or a CID font whose map is a
/// stream. A font that does say is answered by `declared_identity` instead.
fn check_identity(info: &FontInfo) -> bool {
    let Some(program) = &info.program else { return false };
    let Ok(face) = ttf_parser::Face::parse(program, 0) else { return false };
    let Some(cmap) = face.tables().cmap else { return false };
    let codes: Vec<u16> = info.to_unicode.keys().copied().filter(|c| *c <= 255).collect();
    if codes.is_empty() {
        return false;
    }
    let mut ok = 0;
    for code in &codes {
        let mut found = None;
        for subtable in cmap.subtables {
            if subtable.is_unicode() {
                continue;
            }
            if let Some(g) = subtable.glyph_index(*code as u32) {
                found = Some(g);
                break;
            }
        }
        if found.map(|g| g.0 == *code).unwrap_or(false) {
            ok += 1;
        }
    }
    ok * 100 >= codes.len() * 95
}

/// The character a byte stands for under WinAnsiEncoding, which is code page 1252.
///
/// A simple font that names no `/ToUnicode` still says which characters it draws:
/// its encoding does. Without this the codes of a font the file does not embed -
/// the usual case in a PowerPoint export - decode to nothing at all, and a run that
/// the page draws in plain sight cannot be proven to be the run the user selected.
fn win_ansi_char(code: u16) -> Option<char> {
    const HIGH: [char; 32] = [
        '\u{20AC}', '\u{FFFD}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
        '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{FFFD}', '\u{017D}', '\u{FFFD}',
        '\u{FFFD}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
        '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{FFFD}', '\u{017E}', '\u{0178}',
    ];
    match code {
        32..=126 => char::from_u32(u32::from(code)),
        128..=159 => Some(HIGH[(code - 128) as usize]).filter(|c| *c != '\u{FFFD}'),
        160..=255 => char::from_u32(u32::from(code)),
        _ => None,
    }
}

/// The character a byte stands for under StandardEncoding, the default for a simple
/// font that names no encoding. It agrees with ASCII except in the few places where
/// it does not, and those are the ones a handout actually carries.
fn standard_char(code: u16) -> Option<char> {
    match code {
        39 => Some('\u{2019}'),
        96 => Some('\u{2018}'),
        32..=126 => char::from_u32(u32::from(code)),
        _ => None,
    }
}

/// Fills a simple font's code-to-character map from its own `/Encoding` when it
/// carries no `/ToUnicode`, which is how a font the file does not embed is written.
///
/// `/Differences` is not consulted: it names glyphs, and a glyph name is not a
/// character this module can be sure of. A font whose encoding is one of the standard
/// ones is decoded; anything else is left as it was.
fn encoding_chars(doc: &Document, dict: &Dictionary) -> BTreeMap<u16, char> {
    let mut out = BTreeMap::new();
    let encoding = dict.get(b"Encoding").map(|o| resolve(doc, o));
    let named = match encoding {
        Ok(Object::Name(name)) => Some(String::from_utf8_lossy(name).into_owned()),
        Ok(Object::Dictionary(enc)) => match enc.get(b"BaseEncoding") {
            Ok(Object::Name(name)) => Some(String::from_utf8_lossy(name).into_owned()),
            _ => None,
        },
        _ => None,
    };
    let lookup: fn(u16) -> Option<char> = match named.as_deref() {
        Some("WinAnsiEncoding") => win_ansi_char,
        Some("StandardEncoding") | None => standard_char,
        _ => return out,
    };
    for code in 0u16..=255 {
        if let Some(ch) = lookup(code) {
            out.insert(code, ch);
        }
    }
    out
}

fn load_font(doc: &Document, resource: &str, dict: &Dictionary) -> FontInfo {
    let base = match dict.get(b"BaseFont") {
        Ok(Object::Name(n)) => String::from_utf8_lossy(n).into_owned(),
        _ => String::new(),
    };
    let two_byte = dict.get(b"DescendantFonts").is_ok();
    let codespace = codespace_of_font(doc, dict, two_byte);
    let mut multi_char_codes: BTreeSet<u16> = BTreeSet::new();
    let mut to_unicode = match dict.get(b"ToUnicode") {
        Ok(obj) => match stream_bytes(doc, obj).map(|d| parse_to_unicode(&d)) {
            Some((map, multi)) => {
                multi_char_codes = multi;
                map
            }
            None => BTreeMap::new(),
        },
        Err(_) => BTreeMap::new(),
    };
    /* A simple font with no `/ToUnicode` still names its characters through its
       encoding. Reading that is what lets a run in a font the file never embedded be
       matched from its text instead of guessed from where its glyphs sit. */
    let mut encoding_only = false;
    if to_unicode.is_empty() && !two_byte {
        to_unicode = encoding_chars(doc, dict);
        encoding_only = !to_unicode.is_empty();
    }
    let mut widths = BTreeMap::new();
    let mut missing_width = 0.0f32;
    // A simple font gives its widths as /FirstChar plus an array.
    /* `/Widths` and `/FirstChar` are usually indirect: without resolving them the
       array is never read, every code falls back to a guessed advance, and a run in a
       font that carries its widths all along refuses as if it had none. */
    let widths_entry = dict.get(b"Widths").map(|o| resolve(doc, o));
    let first_entry = dict.get(b"FirstChar").map(|o| resolve(doc, o));
    if let (Ok(Object::Array(ws)), Ok(Object::Integer(first))) = (widths_entry, first_entry) {
        for (i, w) in ws.iter().enumerate() {
            let value = match resolve(doc, w) {
                Object::Integer(v) => *v as f32,
                Object::Real(v) => *v as f32,
                _ => continue,
            };
            widths.insert((*first + i as i64) as u16, value);
        }
    }
    // A CID font keeps them in the descendant's /W, in two forms: c [w1 w2 ...]
    // and c_first c_last w. /DW is the default for anything the list leaves out.
    // Without this every glyph of a Type0 font advances by nothing and a
    // replacement stacks its letters on the origin.
    if two_byte {
        if let Ok(Object::Array(descendants)) = dict.get(b"DescendantFonts") {
            if let Some(first_desc) = descendants.first() {
                if let Ok(desc) = resolve(doc, first_desc).as_dict() {
                    if let Ok(Object::Integer(dw)) = desc.get(b"DW").map(|o| resolve(doc, o)) {
                        missing_width = *dw as f32;
                    }
                    if let Ok(Object::Array(w)) = desc.get(b"W").map(|o| resolve(doc, o)) {
                        let mut i = 0usize;
                        while i < w.len() {
                            let Object::Integer(start) = resolve(doc, &w[i]) else {
                                i += 1;
                                continue;
                            };
                            let start = *start as u16;
                            match w.get(i + 1).map(|o| resolve(doc, o)) {
                                Some(Object::Array(list)) => {
                                    for (k, item) in list.iter().enumerate() {
                                        let width = match resolve(doc, item) {
                                            Object::Integer(v) => *v as f32,
                                            Object::Real(v) => *v as f32,
                                            _ => continue,
                                        };
                                        widths.insert(start.wrapping_add(k as u16), width);
                                    }
                                    i += 2;
                                }
                                Some(Object::Integer(last)) => {
                                    let last = *last as u16;
                                    let width = match w.get(i + 2).map(|o| resolve(doc, o)) {
                                        Some(Object::Integer(v)) => *v as f32,
                                        Some(Object::Real(v)) => *v as f32,
                                        _ => 0.0,
                                    };
                                    let mut code = start;
                                    loop {
                                        widths.insert(code, width);
                                        if code >= last {
                                            break;
                                        }
                                        code = code.wrapping_add(1);
                                    }
                                    i += 3;
                                }
                                _ => i += 1,
                            }
                        }
                    }
                }
            }
        }
    }
    let descriptor = if two_byte {
        match dict.get(b"DescendantFonts") {
            Ok(Object::Array(arr)) => arr
                .first()
                .map(|o| resolve(doc, o))
                .and_then(|o| o.as_dict().ok())
                .and_then(|d| d.get(b"FontDescriptor").ok())
                .map(|o| resolve(doc, o)),
            _ => None,
        }
    } else {
        dict.get(b"FontDescriptor").ok().map(|o| resolve(doc, o))
    };
    let mut program = None;
    if let Some(Object::Dictionary(desc)) = descriptor {
        if let Some(mw) = dict_number(desc, "MissingWidth") {
            missing_width = mw;
        }
        for key in ["FontFile2", "FontFile3", "FontFile"] {
            if let Ok(obj) = desc.get(key.as_bytes()) {
                if let Some(bytes) = stream_bytes(doc, obj) {
                    program = Some(bytes);
                    break;
                }
            }
        }
    }
    /* `/Differences` names glyphs, not characters, so a font that carries it does not
       have codes that are glyph numbers and its own cmap cannot be read as if it did. */
    /* Any `/Encoding` at all, in any shape: a name, a dictionary with only a
       `/BaseEncoding`, or one carrying `/Differences`. */
    let encoding_present = dict.get(b"Encoding").is_ok();
    let has_differences = match dict.get(b"Encoding").map(|o| resolve(doc, o)) {
        Ok(Object::Dictionary(enc)) => enc.get(b"Differences").is_ok(),
        _ => false,
    };
    let mut symbolic = false;
    let mut first_char = 0u16;
    let mut last_char = u16::MAX;
    if let Some(Object::Dictionary(desc)) = descriptor {
        if let Some(flags) = dict_number(desc, "Flags") {
            symbolic = (flags as i64) & 4 != 0;
        }
    }
    if let Ok(Object::Integer(first)) = dict.get(b"FirstChar").map(|o| resolve(doc, o)) {
        first_char = *first as u16;
    }
    if let Ok(Object::Integer(last)) = dict.get(b"LastChar").map(|o| resolve(doc, o)) {
        last_char = *last as u16;
    }
    let declared = declared_identity(doc, dict);
    let mut info = FontInfo {
        base,
        two_byte,
        to_unicode,
        widths,
        missing_width,
        program,
        identity_codes: false,
        codespace,
        encoding_only,
        multi_char_codes,
        has_differences,
        encoding_present,
        symbolic,
        first_char,
        last_char,
    };
    info.identity_codes = declared || check_identity(&info);
    info
}

// ---------------------------------------------------------------------------
// Run resolution
// ---------------------------------------------------------------------------

struct StreamChar {
    ch: char,
    block: usize,
    segment: usize,
    code_index: usize,
    code: u16,
}

fn stream_chars(blocks: &[Block], fonts: &BTreeMap<String, FontInfo>) -> Vec<StreamChar> {
    let mut out = Vec::new();
    for (bi, block) in blocks.iter().enumerate() {
        for (si, seg) in block.segments.iter().enumerate() {
            let Some(font) = fonts.get(&seg.font) else { continue };
            for (ci, code) in seg.codes().iter().enumerate() {
                out.push(StreamChar {
                    ch: font.to_unicode.get(code).copied().unwrap_or('\u{fffd}'),
                    block: bi,
                    segment: si,
                    code_index: ci,
                    code: *code,
                });
            }
        }
    }
    out
}

fn is_spaceish(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '\r' | '\n' | '\t' | '\0')
}

/// True for the Arabic tatweel, the joining filler.
///
/// A handout's text layer can carry one where the content stream draws nothing: the
/// generator kept the character for its text and let the shaping absorb it. It has no
/// stroke of its own, so a run that cannot pair it is still the run the user selected.
fn is_tatweel(c: char) -> bool {
    c == '\u{0640}'
}

/// One segment's share of the run.
struct Piece {
    block: usize,
    segment: usize,
    code_start: usize,
    code_end: usize,
}

struct Geometry {
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
    baseline: f32,
    available: f32,
    /// True when `available` stops at another run on the line rather than at the
    /// page's margin, so growing past it would land on text that is already there.
    bounded: bool,
}

fn run_geometry(pm: &PdfiumChars, start: usize, end: usize) -> Geometry {
    /* A range that outlived the page it was measured on - a stale character index
       from a page that has since been rewritten - must not index past the text. */
    let end = end.min(pm.chars.len());
    let start = start.min(end.saturating_sub(1));
    let mut x0 = f32::MAX;
    let mut x1 = f32::MIN;
    let mut y0 = f32::MAX;
    let mut y1 = f32::MIN;
    let baseline = pm.chars[start].1;
    let size = pm.chars[start].2;
    for c in &pm.chars[start..end] {
        x0 = x0.min(c.0);
        x1 = x1.max(c.3);
        y0 = y0.min(c.5);
        y1 = y1.max(c.6);
    }
    let tol = (0.5 * size).max(0.5);
    /* The nearest text to the right of the run, whatever order the stream draws it
       in. A right-to-left run is laid out by its left edge and grows rightwards, and
       the word it grows towards sits earlier in the stream, so skipping everything
       before `end` measured the wrong side of the line and answered with the page
       margin. */
    let mut limit = pm.page_width;
    for (index, c) in pm.chars.iter().enumerate() {
        if index >= start && index < end {
            continue;
        }
        if is_spaceish(pm.kinds[index]) {
            continue;
        }
        /* Any text on this line at this size that starts at or after the run's own
           start bounds the run - whether it sits beyond the run's right edge or
           inside it. A neighbour drawn by its own show at a fixed place (the colon
           after a title, for one) does not move when the run's width changes, so a
           run that grows past it would be drawn over it. Refusing is the answer, and
           this is what makes the run see that neighbour at all: the old test only
           looked to the right of the run's right edge, which a title already
           overhanging its neighbour never reaches. */
        if (c.1 - baseline).abs() <= tol
            && (c.2 - size).abs() <= 0.01
            && c.0 >= x0 + 0.5
        {
            limit = limit.min(c.0);
        }
    }
    Geometry {
        x0,
        x1,
        y0,
        y1,
        baseline,
        available: limit - x0,
        bounded: limit < pm.page_width - 0.5,
    }
}

/// Char geometry as PDFium reports it: origin x, origin y, font size, right
/// edge, and the loose box's bottom and top, in unrotated page space.
struct PdfiumChars {
    chars: Vec<(f32, f32, f32, f32, f32, f32, f32)>,
    kinds: Vec<char>,
    page_width: f32,
}

fn collect_chars(page: &pdfium_render::prelude::PdfPage<'_>) -> Result<PdfiumChars, EditError> {
    let text = page.text().map_err(|e| EditError::Pdfium(e.to_string()))?;
    let mut chars = Vec::new();
    let mut kinds = Vec::new();
    for c in text.chars().iter() {
        let Some(ch) = c.unicode_char() else { continue };
        let Ok(rect) = c.loose_bounds() else { continue };
        let (_ox, oy) = c.get_translation();
        let size = c.scaled_font_size().value;
        // The character's own left edge, not the text object's origin. PDFium answers
        // `get_translation` with the run's origin for every character of some runs, so
        // every character of a line claimed the same x: the position match found nothing,
        // and the box built for the selection reached from the start of the line to the
        // selected word, which cut the whole line up to that word. The loose box is
        // per character and is the same box the interface draws from.
        chars.push((
            rect.left().value,
            oy.value,
            size,
            rect.right().value,
            rect.left().value,
            rect.bottom().value,
            rect.top().value,
        ));
        kinds.push(ch);
    }
    Ok(PdfiumChars { chars, kinds, page_width: page.width().value })
}

/// Where each stream character sits on the page, in the same order as
/// [`stream_chars`].
///
/// A run is not always one stretch of the stream: a line that starts with a bold
/// label is drawn by two different showing operators, and the second can come
/// earlier in the stream than the first. Matching on position rather than on
/// adjacency is what lets a whole line be edited or deleted.
fn stream_positions(blocks: &[Block], fonts: &BTreeMap<String, FontInfo>) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    for block in blocks {
        for seg in &block.segments {
            let Some(font) = fonts.get(&seg.font) else { continue };
            let mut x = 0.0f32;
            for item in &seg.items {
                match item {
                    Item::Codes(codes) => {
                        for code in codes {
                            out.push(seg.device_at(x));
                            x += font.advance(*code, seg.size) * seg.horizontal_scale
                                + seg.char_spacing * seg.horizontal_scale;
                            if matches!(font.to_unicode.get(code), Some(' ')) {
                                x += seg.word_spacing * seg.horizontal_scale;
                            }
                        }
                    }
                    Item::Kern(k) => {
                        x += -k / 1000.0 * seg.size * seg.horizontal_scale;
                    }
                }
            }
        }
    }
    out
}

/// Matches the run's characters to stream characters by where they sit on the page.
///
/// Each character of the selection is paired with the stream character that draws
/// the same character at the same place, so a run made of several pieces resolves
/// no matter what order the stream draws them in. Returns `None` when any
/// character has no counterpart, which sends the caller to the sequence search.
fn locate_by_position(
    stream: &[StreamChar],
    positions: &[(f32, f32)],
    pm: &PdfiumChars,
    start: usize,
    end: usize,
    strict: bool,
) -> Option<Pairing> {
    if positions.len() != stream.len() {
        return None;
    }
    let end = end.min(pm.chars.len());
    if start >= end {
        return None;
    }
    let mut glyph: Vec<Option<usize>> = Vec::with_capacity(end - start);
    let mut matched: Vec<usize> = Vec::new();
    let mut shared: BTreeSet<usize> = BTreeSet::new();
    for index in start..end {
        let ch = pm.kinds[index];
        if is_spaceish(ch) || is_placeholder(ch) {
            glyph.push(None);
            continue;
        }
        let (px, py, size) = (pm.chars[index].0, pm.chars[index].1, pm.chars[index].2);
        /* A lam-alef is two letters the text layer reports in one box and the page draws
           as one glyph. Which of the two letters that glyph decodes to depends on the
           order the run was reordered into, so either letter is accepted for it. */
        let paired = index + 1 < end
            && !is_spaceish(pm.kinds[index + 1])
            && !is_placeholder(pm.kinds[index + 1])
            && same_box(pm, index, index + 1);
        let other = if paired { Some(pm.kinds[index + 1]) } else { None };
        let tol_x = (0.35 * size).max(1.2);
        let tol_y = (0.35 * size).max(0.6);
        let mut best: Option<(f32, usize)> = None;
        for (k, sc) in stream.iter().enumerate() {
            if matched.contains(&k)
                || (strict
                    && sc.ch != ch
                    && Some(sc.ch) != other
                    && !is_placeholder(sc.ch)
                    && !is_placeholder(ch))
            {
                continue;
            }
            let (sx, sy) = positions[k];
            let dx = (sx - px).abs();
            let dy = (sy - py).abs();
            if dx <= tol_x && dy <= tol_y {
                let mut score = dx + dy * 3.0;
                if sc.ch != ch {
                    score += 6.0;
                }
                if best.map_or(true, |(b, _)| score < b) {
                    best = Some((score, k));
                }
            }
        }
        if best.is_none() && std::env::var("RN_DEBUG").is_ok() {
            eprintln!(
                "no match for {:?} at ({:.2},{:.2}) size {:.2} strict={} stream={}",
                ch, px, py, size, strict, stream.len()
            );
            let mut near: Vec<(f32, usize)> = positions
                .iter()
                .enumerate()
                .map(|(k, (sx, sy))| ((sx - px).abs() + (sy - py).abs(), k))
                .collect();
            near.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            for (d, k) in near.iter().take(5) {
                eprintln!(
                    "   near d={:.2} {:?} at ({:.2},{:.2}) block {} seg {}",
                    d, stream[*k].ch, positions[*k].0, positions[*k].1, stream[*k].block, stream[*k].segment
                );
            }
        }
        let Some((_, k)) = best else {
            /* The letter before this one claimed the glyph that draws both of them: the
               layer put the two in one box, and one glyph draws them. It is allowed only
               when the boxes are the same and the glyph decodes to one of the two. */
            if index > start {
                let before = index - 1;
                /* `glyph` is one entry per character of the selection, so it is
                   indexed from `start`, never by the absolute character index. The
                   entry and the stream index it holds are both checked: a pairing
                   that cannot be proven from the boxes is a refusal, not a guess. */
                let slot = before
                    .checked_sub(start)
                    .and_then(|at| glyph.get(at).copied())
                    .flatten();
                if let Some(previous) = slot {
                    if previous < stream.len()
                        && before < pm.kinds.len()
                        && same_box(pm, before, index)
                        && (stream[previous].ch == ch || stream[previous].ch == pm.kinds[before])
                    {
                        shared.insert(index);
                        glyph.push(Some(previous));
                        continue;
                    }
                }
            }
            if is_tatweel(ch) {
                // The layer carries a tatweel where the stream draws nothing. It has
                // no stroke of its own, so the run is still located by its other
                // characters, and the pairing says that nothing is drawn here.
                glyph.push(None);
                continue;
            }
            return None;
        };
        matched.push(k);
        glyph.push(Some(k));
    }
    if matched.is_empty() {
        return None;
    }
    matched.sort_unstable();
    matched.dedup();
    let mut flags = vec![false; glyph.len()];
    for at in &shared {
        if let Some(flag) = at.checked_sub(start).and_then(|i| flags.get_mut(i)) {
            *flag = true;
        }
    }
    Some(Pairing {
        glyph,
        shared: flags,
        matched,
    })
}

/// True when two characters of the text layer occupy the same box.
///
/// A lam-alef is reported as two letters with one box: the glyph covers both, so the
/// layer hands the pair the same left and right edge. A fraction of the size is the
/// tolerance, which is a tenth of a glyph at the sizes these handouts use.
fn same_box(pm: &PdfiumChars, a: usize, b: usize) -> bool {
    let (ax0, _, asize, ax1, ..) = pm.chars[a];
    let (bx0, _, _, bx1, ..) = pm.chars[b];
    let close = (0.05 * asize).max(0.05);
    (ax0 - bx0).abs() <= close && (ax1 - bx1).abs() <= close
}

/// The text a set of pieces draws, and how wide it is.
fn measure_pieces(
    pieces: &[Piece],
    blocks: &[Block],
    fonts: &BTreeMap<String, FontInfo>,
) -> Result<(String, f32), EditError> {
    let mut text = String::new();
    let mut width = 0.0f32;
    for piece in pieces {
        let seg = &blocks[piece.block].segments[piece.segment];
        let font = fonts
            .get(&seg.font)
            .ok_or_else(|| EditError::Pdf("font missing".to_string()))?;
        let codes: Vec<u16> = seg.codes()[piece.code_start..piece.code_end].to_vec();
        let piece_text: String = codes
            .iter()
            .map(|c| font.to_unicode.get(c).copied().unwrap_or('\u{fffd}'))
            .collect();
        width += width_of(font, &codes, seg, &piece_text);
        text.push_str(&piece_text);
    }
    Ok((text, width))
}

/// Where a piece starts on the page, so pieces can be put back into reading order.
fn piece_origin(piece: &Piece, blocks: &[Block], fonts: &BTreeMap<String, FontInfo>) -> (f32, f32) {
    let seg = &blocks[piece.block].segments[piece.segment];
    let mut x = 0.0f32;
    if let Some(font) = fonts.get(&seg.font) {
        let mut index = 0usize;
        'outer: for item in &seg.items {
            match item {
                Item::Codes(codes) => {
                    for code in codes {
                        if index >= piece.code_start {
                            break 'outer;
                        }
                        x += font.advance(*code, seg.size) * seg.horizontal_scale
                            + seg.char_spacing * seg.horizontal_scale;
                        index += 1;
                    }
                }
                Item::Kern(k) => {
                    if index >= piece.code_start {
                        break 'outer;
                    }
                    x += -k / 1000.0 * seg.size * seg.horizontal_scale;
                }
            }
        }
    }
    seg.device_at(x)
}

/// Matches a run to every glyph drawn inside its own box.
///
/// This is the delete path of last resort for text whose characters cannot be
/// paired one to one with glyphs: Arabic is drawn as shaped glyphs in visual order,
/// and several of the text layer's characters can share one glyph. What is inside
/// the box the selection occupies is what the reader sees there, so removing those
/// glyphs removes exactly what was selected.
fn locate_by_box(
    stream: &[StreamChar],
    positions: &[(f32, f32)],
    geom: &Geometry,
    blocks: &[Block],
) -> Option<Vec<usize>> {
    if positions.len() != stream.len() {
        return None;
    }
    let font_of = |k: usize| -> String {
        let sc = &stream[k];
        blocks
            .get(sc.block)
            .and_then(|b| b.segments.get(sc.segment))
            .map(|s| s.font.clone())
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for (k, (x, y)) in positions.iter().enumerate() {
        // A glyph whose origin sits at the box edge belongs to the run; the next
        // one along starts a whole advance further, so the right edge is tight.
        if *x >= geom.x0 - 0.2 && *x <= geom.x1 + 0.1 && *y >= geom.y0 - 0.5 && *y <= geom.y1 + 0.5 {
            out.push(k);
        }
    }
    if out.is_empty() {
        return None;
    }
    // Punctuation drawn beside a word in another face is not part of it: when most
    // of the box is one font, keep only that font's glyphs.
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for k in &out {
        *counts.entry(font_of(*k)).or_insert(0) += 1;
    }
    let mut best = String::new();
    let mut best_count = 0usize;
    for (font, count) in &counts {
        if *count > best_count {
            best = font.clone();
            best_count = *count;
        }
    }
    if best_count * 3 >= out.len() * 2 {
        out.retain(|k| font_of(*k) == best);
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Compares what the font draws with what the text layer says was selected.
///
/// They must agree character for character, with two exceptions that are not
/// disagreements about which glyphs are on the page: whitespace, which is drawn
/// wherever the gap falls, and a placeholder, which is the text layer admitting it
/// cannot name a glyph it knows is there. At a placeholder the drawn character is
/// accepted as it is, because there is nothing to check it against.
/// Which stream glyph draws each character of the selection.
///
/// One entry per character of the selection, in the selection's own order, holding
/// the stream index of the glyph drawn at that character's place, or `None` when
/// nothing is drawn there.
struct Pairing {
    glyph: Vec<Option<usize>>,
    /// True where a character shares the glyph the character before it claimed: a
    /// ligature is one glyph the text layer reports as two letters in one box.
    shared: Vec<bool>,
    /// The same stream indices, ascending and deduplicated.
    matched: Vec<usize>,
}

/// True when the pairing proves the span draws exactly the selection.
///
/// The string comparison cannot answer this for right-to-left text. A handout prints
/// Arabic as shaped glyphs in visual order, so the decoded span spells the word
/// backwards against the text layer's logical order, and two orders of one word never
/// agree character for character. The evidence that the span draws the selection is
/// the pairing itself: every selected character has its own glyph at its own place,
/// and every glyph inside the span is claimed by one of them.
///
/// Nothing here is a tolerance. A span that draws a glyph the user did not select
/// refuses, which is the guarantee the comparison gave; the claim is now made in
/// glyphs rather than in string order.
fn pairing_covers(
    pairing: &Pairing,
    stream: &[StreamChar],
    pieces: &[Piece],
    selected: &str,
) -> bool {
    let chars: Vec<char> = selected.chars().collect();
    if chars.len() != pairing.glyph.len() {
        // The two sequences disagree about how many characters this run has, so the
        // pairing is not evidence for the whole selection.
        return false;
    }
    let mut claimed: BTreeSet<usize> = BTreeSet::new();
    // Characters the text layer admits it cannot name may stand for a glyph no
    // selected character claimed, as they did before: the count is the allowance,
    // and it is spent only on glyphs inside the span.
    let mut spare = 0usize;
    for (at, (ch, glyph)) in chars.iter().zip(&pairing.glyph).enumerate() {
        let shares = pairing.shared.get(at).copied().unwrap_or(false);
        let leads = pairing.shared.get(at + 1).copied().unwrap_or(false);
        match glyph {
            Some(index) => {
                if !claimed.insert(*index) {
                    if shares {
                        // The letter before this one claimed the glyph, and the two share
                        // it: that is a ligature, and the run was located that way.
                        continue;
                    }
                    // Two characters pointing at one glyph, with nothing saying they
                    // should, means the pairing holds no evidence for one of them.
                    return false;
                }
                if shares || leads {
                    // One glyph, two letters, in the order the run was reordered into.
                    // They cannot be compared one at a time; the box they share, checked
                    // when the run was located, is the evidence.
                    continue;
                }
                let drawn = stream[*index].ch;
                if drawn != *ch && !is_placeholder(drawn) && !is_placeholder(*ch) {
                    return false;
                }
            }
            None => {
                if is_placeholder(*ch) {
                    spare += 1;
                    continue;
                }
                if is_spaceish(*ch) || is_tatweel(*ch) {
                    continue;
                }
                // A character the layer names and the stream does not draw: the span
                // cannot be shown to hold it, so the run is not ours to rewrite.
                return false;
            }
        }
    }
    for index in span_indices(pieces, stream) {
        if claimed.contains(&index) || is_spaceish(stream[index].ch) {
            continue;
        }
        if spare == 0 {
            return false;
        }
        spare -= 1;
    }
    true
}

/// True when the glyphs a match would remove sit, one for one, on the characters of
/// the selection.
///
/// The evidence is geometric: each glyph's own place against the box the text layer
/// gave that character. A file whose font maps its codes to nothing this module can
/// read still says where every word sits, so the run can be edited on that evidence
/// without ever accepting a glyph that stands somewhere else - which is what keeps a
/// PowerPoint export's runs editable instead of refusing three quarters of them.
fn pieces_sit_on_run(
    pm: &PdfiumChars,
    positions: &[(f32, f32)],
    matched: &[usize],
    start: usize,
    end: usize,
) -> bool {
    let chars: Vec<usize> = (start..end.min(pm.chars.len()))
        .filter(|index| !is_spaceish(pm.kinds[*index]))
        .collect();
    if chars.is_empty() || chars.len() != matched.len() {
        return false;
    }
    for (char_index, glyph_index) in chars.iter().zip(matched) {
        let Some((sx, sy)) = positions.get(*glyph_index) else { return false };
        let (x, y, size) = (
            pm.chars[*char_index].0,
            pm.chars[*char_index].1,
            pm.chars[*char_index].2,
        );
        let tol_x = (0.6 * size).max(2.0);
        let tol_y = (0.5 * size).max(1.5);
        if (sx - x).abs() > tol_x || (sy - y).abs() > tol_y {
            return false;
        }
    }
    true
}

/// The stream indices the pieces remove, in stream order.
///
/// A glyph is in the span when it sits in one of the pieces' code ranges, so the span
/// is exactly what the replacement deletes.
fn span_indices(pieces: &[Piece], stream: &[StreamChar]) -> Vec<usize> {
    let mut out = Vec::new();
    for (index, sc) in stream.iter().enumerate() {
        if pieces.iter().any(|p| {
            p.block == sc.block
                && p.segment == sc.segment
                && sc.code_index >= p.code_start
                && sc.code_index < p.code_end
        }) {
            out.push(index);
        }
    }
    out
}

fn agrees_with_placeholders(drawn: &str, selected: &str) -> bool {
    let keep = |c: &char| !c.is_whitespace() && *c != '\u{a0}';
    let d: Vec<char> = drawn.chars().filter(keep).collect();
    let s: Vec<char> = selected.chars().filter(keep).collect();
    if d.len() != s.len() {
        return false;
    }
    // The text layer's own placeholder may stand in for a glyph it cannot name.
    // Our decode's placeholder may too, but only as a minority: a run we cannot
    // read is not evidence of anything, and a line of U+FFFD would otherwise match
    // any line of the same length and the wrong run would be the one rewritten.
    let readable = d.iter().filter(|c| !is_placeholder(**c)).count();
    if readable * 2 < d.len() {
        return false;
    }
    d.iter()
        .zip(s.iter())
        .all(|(a, b)| a == b || is_placeholder(*a) || is_placeholder(*b))
}

/// True when a character is a stand-in rather than a character the page draws.
///
/// A glyph whose font gives it no Unicode mapping comes back as U+FFFD, and some
/// generators leave U+FFFE or a control code in the text layer instead. Whichever
/// form it takes, the text layer is saying "something is drawn here and I cannot
/// name it", so it must never be the reason an otherwise ordinary line refuses.
fn is_placeholder(c: char) -> bool {
    matches!(c, '\u{fffd}' | '\u{fffe}' | '\u{ffff}') || c.is_control()
}

/// Finds the run in the content stream by matching its own characters.
///
/// A page-wide walk is not reliable: a handout can carry text the page's stream
/// does not draw at all (Arabic notes drawn as shaped glyphs are the common case
/// here), and once the two sequences disagree the walk never recovers, so a run
/// further down the page looks missing. Searching for the run's own character
/// sequence does not care what the rest of the page does.
///
/// Returns the stream index of every character of the run, in page order, plus
/// how many other places the same sequence also appears.
fn locate_run(
    stream: &[StreamChar],
    positions: &[(f32, f32)],
    pm: &PdfiumChars,
    blocks: &[Block],
    fonts: &BTreeMap<String, FontInfo>,
    page_text: &str,
    start: usize,
    end: usize,
    baseline: f32,
    run_x: f32,
    allow_loose: bool,
) -> Result<(Vec<usize>, usize, bool, Option<Pairing>), EditError> {
    // Position first: it does not care what order the stream draws the pieces in.
    if let Some(pairing) = locate_by_position(stream, positions, pm, start, end, true) {
        let matched = pairing.matched.clone();
        return Ok((matched, 0, false, Some(pairing)));
    }
    // A run whose characters the text layer spells differently from the font's own
    // mapping - Arabic drawn as shaped glyphs is the common case - can still be found
    // by place alone. That is only safe when the glyphs are removed, not replaced.
    if allow_loose {
        if let Some(pairing) = locate_by_position(stream, positions, pm, start, end, false) {
            let matched = pairing.matched.clone();
            return Ok((matched, 0, true, Some(pairing)));
        }
    }
    let chars: Vec<char> = page_text.chars().collect();
    let selection: Vec<char> = chars.get(start..end).unwrap_or(&[]).to_vec();
    let run: Vec<char> = selection.iter().copied().filter(|c| !is_spaceish(*c)).collect();
    if run.is_empty() {
        /* A file whose font maps its codes to nothing usable comes back from the
           text layer as characters it cannot name: an Arabic handout is the case
           that matters, where every letter of a word the page plainly shows is a
           placeholder. The selection is not empty - it has boxes - so the run is
           found by place and the typed text decides what is written. Refusing here
           is what told him a printable word had "no printable characters". */
        let has_body = selection.iter().any(|c| !c.is_whitespace());
        if has_body {
            if let Some(pairing) = locate_by_position(stream, positions, pm, start, end, false) {
                let matched = pairing.matched.clone();
                return Ok((matched, 0, true, Some(pairing)));
            }
        }
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::NoPrintableChars,
            "the selection has no printable characters",
        )));
    }
    // A glyph with no mapping of its own still occupies a place in the run, and
    // dropping it here would misalign the rest of the search, so it stays and is
    // allowed to stand in for whichever character the text layer reports there.
    let printable: Vec<(usize, char)> = stream
        .iter()
        .enumerate()
        .filter(|(_, c)| !is_spaceish(c.ch))
        .map(|(index, c)| (index, c.ch))
        .collect();

    let agrees = |a: char, b: char| a == b || is_placeholder(a) || is_placeholder(b);
    let mut candidates: Vec<usize> = Vec::new();
    if printable.len() >= run.len() {
        for k in 0..=printable.len() - run.len() {
            if printable[k..k + run.len()].iter().zip(&run).all(|(a, b)| agrees(a.1, *b)) {
                candidates.push(k);
            }
        }
    }
    if candidates.is_empty() {
        if std::env::var("RN_DEBUG").is_ok() {
            let run_s: String = run.iter().collect();
            let print_s: String = printable.iter().map(|p| p.1).collect();
            eprintln!("RUN={:?}\nSTREAM={:?}", run_s, print_s);
        }
        // Arabic notes are drawn as shaped glyphs in visual order, so their codes
        // never spell the characters the text layer reports.
        if run.iter().any(|c| ('\u{0600}'..='\u{06ff}').contains(c)) {
            return Err(EditError::Refused(Refusal::new(
                RefusalKind::UnsupportedLayout,
                "editing Arabic text is not supported yet",
            )));
        }
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::AlignmentFailed,
            "the selected run could not be located in the content stream",
        )));
    }
    // Where the run would be if this candidate were the one the user selected. A
    // phrase can appear more than once on a page, and taking the wrong one is not a
    // near miss: it deletes a line the user never touched. Only a candidate that
    // sits on the selected line, at the selected place, is allowed through.
    let size = pm.chars.get(start).map_or(10.0, |c| c.2);
    let placed = |k: usize| -> (f32, f32) {
        let sc = &stream[printable[k].0];
        let seg = &blocks[sc.block].segments[sc.segment];
        let mut offset = 0.0f32;
        if let Some(font) = fonts.get(&seg.font) {
            for code in seg.codes().iter().take(sc.code_index) {
                offset += font.advance(*code, seg.size);
            }
        }
        seg.device_at(offset)
    };
    let near: Vec<usize> = candidates
        .iter()
        .copied()
        .filter(|k| {
            let (x, y) = placed(*k);
            // The selected line, and the selected place on it. A run one line away
            // is a different line, however alike the text looks.
            // Same line, and near the selected place. The horizontal bound is wide
            // because the offset is computed from the font's widths, and a subset
            // without /W drifts; the line is what separates one run from another.
            (y - baseline).abs() <= (1.5 * size).max(3.0) && (x - run_x).abs() <= (12.0 * size).max(80.0)
        })
        .collect();
    if near.is_empty() {
        if run.iter().any(|c| ('\u{0600}'..='\u{06ff}').contains(c)) {
            return Err(EditError::Refused(Refusal::new(
                RefusalKind::UnsupportedLayout,
                "editing Arabic text is not supported yet",
            )));
        }
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::AlignmentFailed,
            "the selected run could not be located where it was selected, so nothing was changed",
        )));
    }
    let chosen = if near.len() == 1 {
        near[0]
    } else {
        // Several identical phrases on the same line: keep the nearest.
        let mut best = near[0];
        let mut best_score = f32::MAX;
        for k in &near {
            let (x, y) = placed(*k);
            let score = (y - baseline).abs() * 10.0 + (x - run_x).abs();
            if score < best_score {
                best_score = score;
                best = *k;
            }
        }
        best
    };
    let matched: Vec<usize> = printable[chosen..chosen + run.len()].iter().map(|p| p.0).collect();
    Ok((matched, candidates.len() - 1, false, None))
}

fn block_index_of(blocks: &[Block], block: &Block) -> usize {
    blocks
        .iter()
        .position(|b| std::ptr::eq(b, block))
        .unwrap_or(usize::MAX)
}

/// True when two boxes in unrotated page space overlap by more than a hair.
fn boxes_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    const INSET: f32 = 0.5;
    a[0] + INSET < b[2] - INSET
        && b[0] + INSET < a[2] - INSET
        && a[1] + INSET < b[3] - INSET
        && b[1] + INSET < a[3] - INSET
}

/// Groups the run's characters into one piece per showing operator.
fn pieces_for_run(
    matched: &[usize],
    stream: &[StreamChar],
    blocks: &[Block],
    fonts: &BTreeMap<String, FontInfo>,
    absorb_trailing_space: bool,
) -> Result<Vec<Piece>, EditError> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut last: Option<usize> = None;
    for k in matched.iter().copied() {
        let sc = &stream[k];
        if let Some(previous) = last {
            if k <= previous {
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::MultiRun,
                    "the selection skips characters",
                )));
            }
        }
        last = Some(k);
        match pieces.last_mut() {
            Some(p) if p.block == sc.block && p.segment == sc.segment => {
                p.code_start = p.code_start.min(sc.code_index);
                p.code_end = p.code_end.max(sc.code_index + 1);
            }
            _ => pieces.push(Piece {
                block: sc.block,
                segment: sc.segment,
                code_start: sc.code_index,
                code_end: sc.code_index + 1,
            }),
        }
    }
    if pieces.is_empty() {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::NoPrintableChars,
            "the selection has no printable characters",
        )));
    }
    /* A word gap can be a real space glyph that PDFium reports as a synthetic
       space at the run boundary. Removing a word has to take that space with it, or
       the gap it leaves is the width of the word plus the gap after it. Replacing a
       word must not: the caller sends the word's replacement and nothing else, so a
       space absorbed here is a space the page loses - the word and the one after it
       run together, which is a character deleted with no refusal and no warning. */
    if !absorb_trailing_space {
        return Ok(pieces);
    }
    let count = pieces.len();
    for piece in pieces.iter_mut().take(count.saturating_sub(1)) {
        let seg = &blocks[piece.block].segments[piece.segment];
        if let Some(font) = fonts.get(&seg.font) {
            let codes = seg.codes();
            while piece.code_end < codes.len()
                && matches!(font.to_unicode.get(&codes[piece.code_end]), Some(' ') | Some('\u{a0}'))
            {
                piece.code_end += 1;
            }
        }
    }
    Ok(pieces)
}

/// The runs that draw a range of the page's characters.
///
/// The range is a slice of the page's text layer, so it is paired with the stream by
/// place first and by the characters it spells second, the same way a run is found for
/// removal. What comes back is one piece per showing operator, which is what a caller
/// needs to take those codes and no others.
fn pieces_of_range(
    pm: &PdfiumChars,
    positions: &[(f32, f32)],
    stream: &[StreamChar],
    blocks: &[Block],
    fonts: &BTreeMap<String, FontInfo>,
    from: usize,
    to: usize,
    line_baseline: f32,
    first_of_line: bool,
) -> Result<Vec<Piece>, EditError> {
    if from >= to || to > pm.chars.len() {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::MultiRun,
            "the added line names a range of characters the page does not have",
        )));
    }
    /* A gap between words can be a real space the page draws, or one the reader inserts
       at a run boundary, so only the words themselves are traced. The gap is then taken
       from the space codes the run holds in front of its first word, which is where the
       page keeps it when it draws one. */
    /* The words of an added line all come from the line the box is on. A range from
       another line would put words there that the box never held, so it is refused
       rather than drawn in the wrong place. */
    let geom = run_geometry(pm, from, to);
    if (geom.baseline - line_baseline).abs() > 1.5 {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::MultiRun,
            "a word of the added line is on another line of the page, not in the box",
        )));
    }
    let chars = &pm.kinds[from..to];
    let first = chars.iter().position(|c| !c.is_whitespace());
    let last = chars.iter().rposition(|c| !c.is_whitespace());
    let (Some(first), Some(last)) = (first, last) else {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::MultiRun,
            "the added line names a gap the page does not draw",
        )));
    };
    let (from_words, to_words) = (from + first, from + last + 1);
    let pairing = locate_by_position(stream, positions, pm, from_words, to_words, true)
        .or_else(|| locate_by_position(stream, positions, pm, from_words, to_words, false));
    let Some(pairing) = pairing else {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::MultiRun,
            "the words of the added line cannot be traced back to the runs that draw them",
        )));
    };
    let mut pieces = pieces_for_run(&pairing.matched, stream, blocks, fonts, true)?;
    /* A word the page draws in two runs is a word whose glyphs are split across two
       fonts. Taking it whole would mean choosing which run draws it, and either choice
       is a substitution, so it is refused and the reason names the word. Whether the two
       characters are in one word is read from the page's own characters: a space between
       them makes it a word gap, and no space makes it one word drawn twice. */
    let nonspace: Vec<usize> = (from_words..to_words).filter(|i| !is_spaceish(pm.kinds[*i])).collect();
    if nonspace.len() == pairing.matched.len() {
        for pair in 0..nonspace.len().saturating_sub(1) {
            let (this, next) = (nonspace[pair], nonspace[pair + 1]);
            if next == this + 1
                && stream[pairing.matched[pair]].segment != stream[pairing.matched[pair + 1]].segment
            {
                let mut from = this;
                while from > from_words && !is_spaceish(pm.kinds[from - 1]) {
                    from -= 1;
                }
                let mut to = next;
                while to + 1 < to_words && !is_spaceish(pm.kinds[to + 1]) {
                    to += 1;
                }
                let word: String = pm.kinds[from..=to].iter().collect();
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::MultiRun,
                    format!("the word {word:?} is drawn by two runs, so its glyphs cannot be taken whole"),
                )));
            }
        }
    }
    /* A range that follows another one takes the gap in front of it, unless it is the
       line's first range: a line starts at the box's own left edge. */
    if !first_of_line && from_words > 0 && is_spaceish(pm.kinds[from_words - 1]) {
        if let Some(first) = pieces.first_mut() {
            let seg = &blocks[first.block].segments[first.segment];
            if let Some(font) = fonts.get(&seg.font) {
                let codes = seg.codes();
                while first.code_start > 0
                    && matches!(font.to_unicode.get(&codes[first.code_start - 1]), Some(' ') | Some('\u{a0}'))
                {
                    first.code_start -= 1;
                }
            }
        }
    }
    /* Every slice after the first takes the gap in front of it from its own run's space
       codes, which is where the page keeps a word gap. A line whose words all come from
       one run has no such boundary, so nothing changes for it. */
    let mut last: Option<(usize, usize)> = None;
    for (index, k) in pairing.matched.iter().enumerate() {
        let sc = &stream[*k];
        let segment = (sc.block, sc.segment);
        let changed = last != Some(segment);
        last = Some(segment);
        if !changed || index == 0 {
            continue;
        }
        let gap = (nonspace[index - 1] + 1..nonspace[index]).any(|at| is_spaceish(pm.kinds[at]));
        if !gap {
            continue;
        }
        let Some(piece) = pieces
            .iter_mut()
            .find(|p| p.block == sc.block && p.segment == sc.segment && p.code_start <= sc.code_index && sc.code_index < p.code_end)
        else {
            continue;
        };
        let seg = &blocks[piece.block].segments[piece.segment];
        if let Some(font) = fonts.get(&seg.font) {
            let codes = seg.codes();
            while piece.code_start > 0
                && matches!(font.to_unicode.get(&codes[piece.code_start - 1]), Some(' ') | Some('\u{a0}'))
            {
                piece.code_start -= 1;
            }
        }
    }
    Ok(pieces)
}

/// The width of a line
/// The width of a line assembled from several runs, in page points.
fn measure_slices(
    blocks: &[Block],
    fonts: &BTreeMap<String, FontInfo>,
    slices: &[(usize, usize, usize, usize)],
) -> Result<f32, WidthRefusal> {
    let mut total = 0.0f32;
    for (block, segment, from, to) in slices {
        let seg = &blocks[*block].segments[*segment];
        let Some(font) = fonts.get(&seg.font) else {
            return Err(WidthRefusal::new(
                WidthRefusalKind::NoWidth,
                format!("{}: the run's font is not on the page", seg.font),
            ));
        };
        let codes = seg.codes();
        let to = (*to).min(codes.len());
        let from = (*from).min(to);
        if from == to {
            continue;
        }
        total += measure_run(font, &seg.items, from, to, seg)?;
    }
    Ok(total)
}

fn width_of(font: &FontInfo, codes: &[u16], seg: &Segment, text: &str) -> f32 {
    let mut total = 0.0;
    for c in codes {
        total += font.advance(*c, seg.size);
    }
    let spaces = text.chars().filter(|c| *c == ' ').count() as f32;
    (total + seg.char_spacing * codes.len() as f32 + seg.word_spacing * spaces) * seg.horizontal_scale
}

// ---------------------------------------------------------------------------
// Measuring a piece of a run
// ---------------------------------------------------------------------------
//
// The wrap has to know how wide a stretch of a run is before it moves anything,
// and the number has to be the one the page will draw. Every term comes from the
// file: the code's advance from the font's own /Widths, or from /W and /DW for a
// CID font; Tc, Tw and Tz from the text state in force at the showing operator;
// the TJ numbers from the array itself. The text matrix and the CTM then carry
// text space to the page. Where the file does not give a term, the answer is a
// refusal with a reason, never a plausible number.

/// Why a width could not be measured from the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidthRefusalKind {
    /// The code has no width in /Widths, and nothing behind it in /DW or
    /// /MissingWidth.
    NoWidth,
    /// The embedded program has no glyph for the code, so the page would draw a
    /// blank box whatever the width says.
    NoGlyph,
    /// A composite font whose code widths the file does not confirm: a CMap that
    /// mixes one-byte and two-byte codes, or an encoding name this build cannot
    /// read. Read as two-byte, its codes could land off by a byte.
    CodeBoundaries,
    /// The requested code range does not lie inside the run.
    OutsideRun,
    /// The requested substring does not start and end on code boundaries, or is
    /// not the run's own text.
    NotOnBoundary,
}

impl WidthRefusalKind {
    /// A stable short name, for the log and the UI.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoWidth => "no_width",
            Self::NoGlyph => "no_glyph",
            Self::CodeBoundaries => "code_boundaries",
            Self::OutsideRun => "outside_run",
            Self::NotOnBoundary => "not_on_boundary",
        }
    }
}

/// A refusal to measure, with the reason in words a person can act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidthRefusal {
    /// Category of refusal.
    pub kind: WidthRefusalKind,
    /// Human-readable explanation, naming the font and the code.
    pub message: String,
}

impl WidthRefusal {
    fn new(kind: WidthRefusalKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }
}

impl std::fmt::Display for WidthRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.kind.code(), self.message)
    }
}

/// Every code of a run, in the order the showing operator draws them.
fn run_codes(items: &[Item]) -> Vec<u16> {
    let mut out = Vec::new();
    for item in items {
        if let Item::Codes(codes) = item {
            out.extend_from_slice(codes);
        }
    }
    out
}

/// The TJ adjustment that belongs to each code: the number preceding it in the
/// array, which ISO 32000-1 9.4.4 subtracts from that code's advance. A trailing
/// number moves the pen past the last code and belongs to no code.
/// The items a rewritten run is built from, and the one kern that compensates it.
///
/// The operator has to advance exactly as much as the one it replaces, so that no
/// glyph outside the edit moves: the items before the replaced codes, the new codes,
/// the compensating kern, then the items after them, every TJ adjustment outside the
/// edit kept as it was written.
///
/// The advance of the replaced codes comes from `measure_run`, which counts the TJ
/// kerns inside the range and refuses when the file gives a code no width. It answers
/// in page points, and the kern is built in text space, so the run's own device scale
/// divides it back.
///
/// The kern immediately in front of the replaced codes belongs to the gap before
/// them, and `items_before` keeps it in the output. `measure_run` counts it inside the
/// range, so it is taken back out here: left in, the compensation counts it twice and
/// everything after the edit moves by exactly that kern.
///
/// # Errors
///
/// Returns the measurement's refusal when the run's own advance cannot be measured.
fn rewritten_items(
    font: &FontInfo,
    seg: &Segment,
    code_start: usize,
    code_end: usize,
    new_codes: &[u16],
    advance_new: f32,
) -> Result<(Vec<Item>, f32), WidthRefusal> {
    let device = {
        let m = seg.device();
        (m[0] * m[0] + m[1] * m[1]).sqrt()
    };
    let lead = kerns_before(&seg.items).get(code_start).copied().unwrap_or(0.0);
    /* Negative for the usual negative kern, which is what takes the kern back out of
       the measurement rather than adding it a second time. */
    let lead_points = lead / 1000.0 * seg.size * seg.horizontal_scale;
    let measured = measure_run(font, &seg.items, code_start, code_end, seg)?;
    let advance_old = if device.abs() > 1e-6 {
        measured / device + lead_points
    } else {
        measured + lead_points
    };
    let scale = seg.size * seg.horizontal_scale;
    /* A wider replacement takes a positive kern: a positive TJ number moves the glyphs
       after it back to the left, which is the direction that cancels the growth and
       keeps the rest of the line where it was. A narrower one takes no kern at all.
       The negative number this used to write moved everything after the edit to the
       right, opening a hole the width of the letters that left the word. Where the
       word gap is a real space glyph, that hole is what PDFium stops reading as a
       space: the page comes back as "Rejothe", one word, with the space gone and no
       refusal and no warning. The text after the edit follows the shorter word
       instead, which is what a word processor does and what keeps the gap a gap. */
    let kern = if scale.abs() < 1e-6 {
        0.0
    } else {
        let delta = (advance_new - advance_old) * 1000.0 / scale;
        if delta > 0.0 {
            delta
        } else {
            0.0
        }
    };
    let mut items: Vec<Item> = items_before(&seg.items, code_start);
    if !new_codes.is_empty() {
        items.push(Item::Codes(new_codes.to_vec()));
    }
    if kern.abs() > 0.01 {
        items.push(Item::Kern(kern));
    }
    items.extend(items_after(&seg.items, code_end));
    if items.iter().all(|i| matches!(i, Item::Kern(_))) {
        items.clear();
    }
    Ok((items, kern))
}

fn kerns_before(items: &[Item]) -> Vec<f32> {
    let mut out = Vec::new();
    let mut pending = 0.0f32;
    for item in items {
        match item {
            Item::Kern(k) => pending += k,
            Item::Codes(codes) => {
                for _ in codes {
                    out.push(pending);
                    pending = 0.0;
                }
            }
        }
    }
    out
}

/// Advance width of `codes[code_start..code_end]` in page points.
///
/// Per code, in text space, then scaled by Tz with everything else:
/// `((w - J) / 1000 * Tfs + Tc + Tw) * Tz`, where `w` is the code's advance from
/// the font's own widths, `J` is the TJ number attached to that code, and `Tw`
/// applies only to the single-byte code 32. The sum is then carried through the
/// text matrix and the CTM: a text-space displacement `(tx, 0)` lands as
/// `(a * tx, b * tx)`, so its length on the page is `|tx|` times the length of the
/// matrix's first column.
#[allow(dead_code)]
pub(crate) fn measure_run(
    font: &FontInfo,
    items: &[Item],
    code_start: usize,
    code_end: usize,
    seg: &Segment,
) -> Result<f32, WidthRefusal> {
    let codes = run_codes(items);
    if code_start > code_end || code_end > codes.len() {
        return Err(WidthRefusal::new(
            WidthRefusalKind::OutsideRun,
            format!(
                "codes {code_start}..{code_end} are not inside this run, which has {} of them",
                codes.len()
            ),
        ));
    }
    match font.codespace {
        Codespace::OneByte | Codespace::TwoByte => {}
        Codespace::Mixed => {
            return Err(WidthRefusal::new(
                WidthRefusalKind::CodeBoundaries,
                format!(
                    "{}: its CMap mixes one-byte and two-byte codes, so the width of a code cannot be confirmed",
                    font.base
                ),
            ))
        }
        Codespace::Unconfirmed => {
            return Err(WidthRefusal::new(
                WidthRefusalKind::CodeBoundaries,
                format!(
                    "{}: its encoding is not readable from the file, so its code widths cannot be confirmed",
                    font.base
                ),
            ))
        }
    }
    let face = font
        .program
        .as_ref()
        .and_then(|program| ttf_parser::Face::parse(program.as_slice(), 0).ok());
    let kerns = kerns_before(items);
    let mut text_space = 0.0f32;
    for index in code_start..code_end {
        let code = codes[index];
        /* The file's own /Widths first. A subset often carries no entry for a code it
           still draws, and the advance the reader will use is then the one in the
           embedded program: that is where it is read from, not guessed, and a line the
           page can draw is not refused for a hole in a table. */
        let units = match font.width_units(code) {
            Some(units) => units,
            None => match face.as_ref().and_then(|face| {
                /* The glyph the code draws, read from the program itself: by the
                   character the code stands for when the file says which that is, and
                   otherwise by the code, which is how a simple font's encoding works. */
                let glyph = font
                    .to_unicode
                    .get(&code)
                    .and_then(|character| font.glyph_for(*character, code, face))
                    .or_else(|| {
                        /* A subset can leave a code out of both /Widths and /ToUnicode
                           and still draw it: the code then means what the font's own
                           encoding says it means, which is the table a reader uses too. */
                        win_ansi_char(code)
                            .or_else(|| standard_char(code))
                            .and_then(|character| font.glyph_for(character, code, face))
                    })
                    .or_else(|| font.gid_for_code(code, face))?;
                let advance = face.glyph_hor_advance(glyph)?;
                Some(f32::from(advance) / f32::from(face.units_per_em()) * 1000.0)
            }) {
                Some(units) => units,
                None => {
                    return Err(WidthRefusal::new(
                        WidthRefusalKind::NoWidth,
                        format!(
                            "{}: code {code} has no width in the font's /Widths and no glyph in the embedded program to read one from",
                            font.base
                        ),
                    ))
                }
            },
        };
        if let Some(face) = &face {
            font.check_glyph(code, face)?;
        }
        let mut spacing = seg.char_spacing;
        if font.word_spacing_applies(code) {
            spacing += seg.word_spacing;
        }
        text_space += ((units - kerns[index]) / 1000.0 * seg.size + spacing) * seg.horizontal_scale;
    }
    let m = seg.device();
    Ok(text_space * (m[0] * m[0] + m[1] * m[1]).sqrt())
}

/// Advance width of `text[from..to]` in page points, where `text` is the run's own
/// decoded text and `from` and `to` are byte offsets into it.
///
/// The offsets have to land on code boundaries: one code can map to several
/// characters, and a range that cuts through one cannot be measured per code. New
/// text is not measured here; it is planned to codes first and measured with
/// `measure_run`, which is why text that is not this run's own is refused.
#[allow(dead_code)]
pub(crate) fn measure_substring(
    font: &FontInfo,
    items: &[Item],
    seg: &Segment,
    text: &str,
    from: usize,
    to: usize,
) -> Result<f32, WidthRefusal> {
    if from > to || to > text.len() || !text.is_char_boundary(from) || !text.is_char_boundary(to) {
        return Err(WidthRefusal::new(
            WidthRefusalKind::NotOnBoundary,
            format!("bytes {from}..{to} are not a character range of the run's text"),
        ));
    }
    let codes = run_codes(items);
    // Decoded the way the rest of this module decodes a run, so the offsets the
    // caller holds are the offsets used here.
    let decoded: String = codes
        .iter()
        .map(|code| font.to_unicode.get(code).copied().unwrap_or('\u{fffd}'))
        .collect();
    if decoded != text {
        return Err(WidthRefusal::new(
            WidthRefusalKind::NotOnBoundary,
            "the text is not this run's own text; new text is measured through the codes it was planned to"
                .to_string(),
        ));
    }
    if from == to {
        return Ok(0.0);
    }
    let mut offset = 0usize;
    let mut code_start = None;
    let mut code_end = None;
    for (index, code) in codes.iter().enumerate() {
        if offset == from {
            code_start = Some(index);
        }
        if offset == to {
            code_end = Some(index);
        }
        offset += font.to_unicode.get(code).copied().unwrap_or('\u{fffd}').len_utf8();
    }
    if offset == to {
        code_end = Some(codes.len());
    }
    match (code_start, code_end) {
        (Some(start), Some(end)) => measure_run(font, items, start, end, seg),
        _ => Err(WidthRefusal::new(
            WidthRefusalKind::NotOnBoundary,
            format!("bytes {from}..{to} fall inside a code, which cannot be split"),
        )),
    }
}

/// Replaces the codes of `[code_start, code_end)` inside a showing operator.
fn splice(items: &[Item], code_start: usize, code_end: usize, new_codes: &[u16]) -> Vec<Item> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut placed = false;
    for item in items {
        match item {
            Item::Kern(k) => {
                if !(code_start <= pos && pos < code_end) {
                    out.push(Item::Kern(*k));
                }
            }
            Item::Codes(codes) => {
                let mut chunk = Vec::new();
                for c in codes {
                    if code_start <= pos && pos < code_end {
                        if !placed {
                            chunk.extend_from_slice(new_codes);
                            placed = true;
                        }
                    } else {
                        chunk.push(*c);
                    }
                    pos += 1;
                }
                if !chunk.is_empty() {
                    out.push(Item::Codes(chunk));
                }
            }
        }
    }
    out
}

/// Gives a simple font that carries no `/ToUnicode` a text map of its own.
///
/// The new codes draw correctly either way - the page font has the glyphs - but a
/// font with no text map cannot name them, so the word he typed renders and does not
/// extract or search. A CMap naming the characters the font's own encoding declares
/// is a few hundred bytes and changes nothing about how the page looks; embedding a
/// face to get the same names would add a whole font program per edit.
fn install_text_map(doc: &mut Document, page_id: lopdf::ObjectId, resource: &str) -> Result<(), EditError> {
    let bad = |e: lopdf::Error| EditError::Pdf(e.to_string());
    let mut resources: Dictionary = {
        let page = doc.get_object(page_id).map_err(bad)?.as_dict().map_err(bad)?;
        match page.get(b"Resources") {
            Ok(Object::Reference(id)) => doc.get_object(*id).map_err(bad)?.as_dict().map_err(bad)?.clone(),
            Ok(Object::Dictionary(dict)) => dict.clone(),
            _ => return Ok(()),
        }
    };
    /* `/Font` may be inline or indirect, and a page that keeps it inline is common in
       a PowerPoint export. Either way it is copied, changed and put back, so the
       dictionary other pages share is never touched. */
    let mut fonts: Dictionary = match resources.get(b"Font") {
        Ok(Object::Reference(id)) => doc.get_object(*id).map_err(bad)?.as_dict().map_err(bad)?.clone(),
        Ok(Object::Dictionary(dict)) => dict.clone(),
        _ => return Ok(()),
    };
    let font_id = match fonts.get(resource.as_bytes()) {
        Ok(Object::Reference(id)) => *id,
        Ok(Object::Dictionary(dict)) => {
            let id = doc.add_object(Object::Dictionary(dict.clone()));
            fonts.set(resource, Object::Reference(id));
            id
        }
        _ => return Ok(()),
    };
    let dict = doc.get_object(font_id).map_err(bad)?.as_dict().map_err(bad)?.clone();
    if dict.get(b"ToUnicode").is_ok() {
        return Ok(());
    }
    let chars = encoding_chars(doc, &dict);
    if chars.is_empty() {
        return Ok(());
    }
    let mut cmap = String::new();
    cmap.push_str("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n");
    cmap.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
    cmap.push_str("/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n");
    cmap.push_str("1 begincodespacerange\n<00> <FF>\nendcodespacerange\n");
    cmap.push_str(&format!("{} beginbfchar\n", chars.len()));
    for (code, ch) in &chars {
        let mut utf16 = String::new();
        let mut units = [0u16; 2];
        for unit in ch.encode_utf16(&mut units).iter() {
            utf16.push_str(&format!("{unit:04X}"));
        }
        cmap.push_str(&format!("<{code:02X}> <{utf16}>\n"));
    }
    cmap.push_str("endbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    let stream = doc.add_object(Stream::new(Dictionary::new(), cmap.into_bytes()));
    doc.get_object_mut(font_id)
        .map_err(bad)?
        .as_dict_mut()
        .map_err(bad)?
        .set("ToUnicode", Object::Reference(stream));
    let fonts_id = doc.add_object(fonts);
    resources.set("Font", Object::Reference(fonts_id));
    let resources_id = doc.add_object(resources);
    doc.get_object_mut(page_id)
        .map_err(bad)?
        .as_dict_mut()
        .map_err(bad)?
        .set("Resources", Object::Reference(resources_id));
    Ok(())
}

/// Puts an embedded face into the page's own copy of `/Resources`.
///
/// `/Resources` and its `/Font` are usually indirect and often shared with other
/// pages, so both are copied before anything is added: the new face lands on this
/// page alone and no existing entry is ever overwritten.
///
/// The name is the bare one the face is known by (`RNArabicSansBold`) whenever it
/// is free, so a second edit on the page finds the first edit's entry instead of
/// adding a second name for the same font. A name already taken by a *different*
/// font is left alone and the face is numbered instead (`RNFallback0`, ...).
fn install_font_resource(
    doc: &mut Document,
    page_id: lopdf::ObjectId,
    font_id: lopdf::ObjectId,
    prefix: &str,
) -> Result<String, EditError> {
    let bad = |e: lopdf::Error| EditError::Pdf(e.to_string());
    let mut resources: Dictionary = {
        let page = doc.get_object(page_id).map_err(bad)?.as_dict().map_err(bad)?;
        match page.get(b"Resources") {
            Ok(Object::Reference(id)) => {
                doc.get_object(*id).map_err(bad)?.as_dict().map_err(bad)?.clone()
            }
            Ok(Object::Dictionary(dict)) => dict.clone(),
            _ => Dictionary::new(),
        }
    };
    let mut fonts: Dictionary = match resources.get(b"Font") {
        Ok(Object::Reference(id)) => doc.get_object(*id).map_err(bad)?.as_dict().map_err(bad)?.clone(),
        Ok(Object::Dictionary(dict)) => dict.clone(),
        _ => Dictionary::new(),
    };
    /* An entry that already points at this very font is the one to keep: two edits
       on one page must not leave two names for one face. */
    let mut existing_name: Option<String> = None;
    for (key, value) in fonts.iter() {
        if let Object::Reference(id) = value {
            if *id == font_id {
                existing_name = Some(String::from_utf8_lossy(key).into_owned());
            }
        }
    }
    let name = match existing_name {
        Some(name) => name,
        None => {
            if fonts.get(prefix.as_bytes()).is_err() {
                prefix.to_string()
            } else {
                let mut index = 0usize;
                loop {
                    let candidate = format!("{prefix}{index}");
                    if fonts.get(candidate.as_bytes()).is_err() {
                        break candidate;
                    }
                    index += 1;
                }
            }
        }
    };
    fonts.set(name.as_str(), Object::Reference(font_id));
    let fonts_id = doc.add_object(fonts);
    resources.set("Font", Object::Reference(fonts_id));
    let resources_id = doc.add_object(resources);
    doc.get_object_mut(page_id)
        .map_err(bad)?
        .as_dict_mut()
        .map_err(bad)?
        .set("Resources", Object::Reference(resources_id));
    Ok(name)
}

/// Finds a fallback face this module already wrote into the document.
///
/// Every edit that needs a bundled face used to write a fresh copy of the program:
/// a handout edited twice grew by a third of its size, and every edit after that
/// added another copy. The faces are ours and their BaseFont names are unique to
/// this module, so a name match cannot pick up a page font. The scan covers the
/// whole document rather than one page's resources, because two edits usually land
/// on different pages and the font object is shareable while the resource entry is
/// not.
fn find_embedded_fallback(
    doc: &Document,
    basefont: &str,
) -> Option<(lopdf::ObjectId, lopdf::ObjectId, lopdf::ObjectId)> {
    let wanted = basefont.as_bytes();
    for (id, object) in &doc.objects {
        let Ok(dict) = object.as_dict() else { continue };
        if dict.get(b"Type").and_then(Object::as_name).map(|name| name != b"Font").unwrap_or(true) {
            continue;
        }
        if dict.get(b"Subtype").and_then(Object::as_name).map(|name| name != b"Type0").unwrap_or(true) {
            continue;
        }
        if dict.get(b"BaseFont").and_then(Object::as_name).map(|name| name != wanted).unwrap_or(true) {
            continue;
        }
        let Ok(descendants) = dict.get(b"DescendantFonts").and_then(Object::as_array) else { continue };
        let Some(Object::Reference(cid_id)) = descendants.first() else { continue };
        let Ok(Object::Reference(to_unicode_id)) = dict.get(b"ToUnicode") else { continue };
        return Some((*id, *cid_id, *to_unicode_id));
    }
    None
}

/// Adds the codes one edit needs to a fallback face that is already in the file:
/// the text-layer pairs it does not carry, and the widths for glyphs it has no
/// width for. The program, the descriptor and the font object are the first
/// edit's, so the file does not grow by a copy of the face.
fn extend_embedded_fallback(
    doc: &mut Document,
    cid_id: lopdf::ObjectId,
    to_unicode_id: lopdf::ObjectId,
    seen: &BTreeMap<u16, String>,
    widths: &BTreeMap<u16, f32>,
) -> Result<(), EditError> {
    let bad = |e: lopdf::Error| EditError::Pdf(e.to_string());
    let cmap = match doc.get_object(to_unicode_id).map_err(bad)? {
        Object::Stream(stream) => String::from_utf8_lossy(
            &stream.decompressed_content().unwrap_or_else(|_| stream.content.clone()),
        )
        .into_owned(),
        _ => return Err(EditError::Pdf("the embedded fallback has no text map".to_string())),
    };
    let mut mapped: BTreeSet<u16> = BTreeSet::new();
    for line in cmap.lines() {
        let line = line.trim();
        if !line.starts_with('<') {
            continue;
        }
        if let Some(close) = line.find('>') {
            if let Ok(code) = u16::from_str_radix(&line[1..close], 16) {
                mapped.insert(code);
            }
        }
    }
    let mut additions = String::new();
    let mut added = 0usize;
    for (code, text) in seen {
        if mapped.contains(code) {
            continue;
        }
        let utf16: String = text.chars().map(|c| format!("{:04X}", c as u32)).collect();
        additions.push_str(&format!("<{code:04X}> <{utf16}>\n"));
        added += 1;
    }
    if added > 0 {
        let marker = cmap
            .find("beginbfchar")
            .ok_or_else(|| EditError::Pdf("the embedded fallback has no bfchar block".to_string()))?;
        let end = cmap
            .find("endbfchar")
            .ok_or_else(|| EditError::Pdf("the embedded fallback has no bfchar block".to_string()))?;
        let head = &cmap[..marker];
        let line_start = head.rfind('\n').map(|index| index + 1).unwrap_or(0);
        let already: usize = head[line_start..].trim().parse().unwrap_or(0);
        let mut updated = String::new();
        updated.push_str(&cmap[..line_start]);
        updated.push_str(&format!("{} beginbfchar", already + added));
        updated.push_str(&cmap[marker + "beginbfchar".len()..end]);
        updated.push_str(&additions);
        updated.push_str(&cmap[end..]);
        *doc.get_object_mut(to_unicode_id).map_err(bad)? =
            Object::Stream(Stream::new(Dictionary::new(), updated.into_bytes()));
    }
    let cid = doc.get_object_mut(cid_id).map_err(bad)?.as_dict_mut().map_err(bad)?;
    let mut has_width: BTreeSet<i64> = BTreeSet::new();
    if let Ok(Object::Array(array)) = cid.get(b"W") {
        for (index, item) in array.iter().enumerate() {
            if index % 2 == 0 {
                if let Ok(code) = item.as_i64() {
                    has_width.insert(code);
                }
            }
        }
    }
    let mut pairs: Vec<Object> = Vec::new();
    for (code, width) in widths {
        if has_width.contains(&i64::from(*code)) {
            continue;
        }
        pairs.push(Object::Integer(i64::from(*code)));
        pairs.push(Object::Array(vec![Object::Real(f64::from(*width))]));
    }
    if !pairs.is_empty() {
        match cid.get_mut(b"W") {
            Ok(Object::Array(array)) => array.extend(pairs),
            _ => {
                cid.set("W", Object::Array(pairs));
            }
        }
    }
    Ok(())
}

/// Embeds the bundled fallback font as a Type0/Identity-H font with its own/// Embeds the bundled fallback font as a Type0/Identity-H font with its own
/// `/ToUnicode`, so the new text extracts and searches like any other.
fn embed_fallback(
    doc: &mut Document,
    page_id: lopdf::ObjectId,
    text: &str,
    serif: bool,
    arabic: bool,
    bold: bool,
) -> Result<(Vec<u16>, BTreeMap<u16, f32>, String), EditError> {
    let (subset, full, mut basefont, mut resource): (&'static [u8], &'static [u8], &'static str, &'static str) =
        if arabic {
            // The page-matched face first: the run's own font name says which cut.
            if bold {
                (ARABIC_SANS_BOLD, ARABIC_SANS_BOLD, ARABIC_SANS_BOLD_BASEFONT, ARABIC_SANS_BOLD_RESOURCE)
            } else {
                (ARABIC_SANS, ARABIC_SANS, ARABIC_SANS_BASEFONT, ARABIC_SANS_RESOURCE)
            }
        } else if serif && bold {
            (FALLBACK_SERIF_BOLD, FALLBACK_SERIF_BOLD, FALLBACK_BASEFONT, FALLBACK_RESOURCE)
        } else if serif {
            (FALLBACK_SERIF, FALLBACK_SERIF_FULL, FALLBACK_BASEFONT, FALLBACK_RESOURCE)
        } else if bold {
            (FALLBACK_SANS_BOLD, FALLBACK_SANS_BOLD, FALLBACK_BASEFONT, FALLBACK_RESOURCE)
        } else {
            (FALLBACK_SANS, FALLBACK_SANS_FULL, FALLBACK_BASEFONT, FALLBACK_RESOURCE)
        };
    // Use the bundled subset unless the text needs a character it does not carry.
    let covers = |program: &[u8]| {
        ttf_parser::Face::parse(program, 0)
            .map(|face| text.chars().all(|c| face.glyph_index(c).is_some()))
            .unwrap_or(false)
    };
    let mut program: &'static [u8] = if arabic || covers(subset) { subset } else { full };
    /* The metric-matched faces carry Latin and its punctuation. A character they
       cannot draw at all would come out as a missing glyph, which costs the reader
       the word; a face that draws it at another width costs him the line's rhythm.
       The word wins. */
    if !arabic && !covers(program) {
        /* Before the untouched Noto last resort, the DejaVu face: the marks his
           handouts use as bullets and emphasis - the star, the pencil, the small
           square - are added to DejaVu (assets/symbols/add-symbols.py) and to no
           other bundled face, so a modified file stays a DejaVu file under
           DejaVu's licence. The same bytes and the same name as the Arabic
           fallback, so a file that gets both kinds of edit still carries one copy
           of the program. */
        let (symbols, symbol_basefont, symbol_resource) = if bold {
            (ARABIC_SANS_BOLD, ARABIC_SANS_BOLD_BASEFONT, ARABIC_SANS_BOLD_RESOURCE)
        } else {
            (ARABIC_SANS, ARABIC_SANS_BASEFONT, ARABIC_SANS_RESOURCE)
        };
        if covers(symbols) {
            program = symbols;
            basefont = symbol_basefont;
            resource = symbol_resource;
        } else {
            program = FALLBACK_LAST_RESORT;
        }
    }
    if arabic {
        // The shapes the joiner produces decide this, not the letters: it is the
        // presentation forms that have to be in the face. Noto Naskh takes over
        // only when the page-matched face cannot draw one of them.
        let draws_all = |program: &[u8]| {
            ttf_parser::Face::parse(program, 0)
                .map(|face| {
                    super::arabic::visual(text)
                        .iter()
                        .all(|glyph| face.glyph_index(glyph.form).is_some())
                })
                .unwrap_or(false)
        };
        if !draws_all(program) {
            program = ARABIC_SUBSET;
            basefont = ARABIC_BASEFONT;
            resource = ARABIC_RESOURCE;
        }
    }
    let face = ttf_parser::Face::parse(program, 0).map_err(|e| EditError::Pdf(format!("bundled font: {e}")))?;
    let mut codes = Vec::new();
    let mut widths = BTreeMap::new();
    let mut seen: BTreeMap<u16, String> = BTreeMap::new();
    if arabic {
        // The glyphs are drawn right to left: shape the letters into their joined
        // forms, then hand them over in the order the page draws them.
        for glyph in super::arabic::visual(text) {
            let gid = face.glyph_index(glyph.form).ok_or_else(|| {
                EditError::Pdf(format!("the bundled Arabic font lacks {:?}", glyph.form))
            })?;
            codes.push(gid.0);
            let adv = face.glyph_hor_advance(gid).unwrap_or(0) as f32;
            widths.insert(gid.0, adv * 1000.0 / face.units_per_em() as f32);
            // The text layer keeps the letters, not the forms, so the run copies
            // back as the word that was typed.
            seen.insert(gid.0, glyph.text);
        }
    } else {
        for ch in text.chars() {
            let gid = face
                .glyph_index(ch)
                .ok_or_else(|| EditError::Pdf(format!("bundled font lacks {ch:?}")))?;
            codes.push(gid.0);
            let adv = face.glyph_hor_advance(gid).unwrap_or(0) as f32;
            widths.insert(gid.0, adv * 1000.0 / face.units_per_em() as f32);
            seen.insert(gid.0, ch.to_string());
        }
    }
    /* A face this module already wrote into the document is extended, not copied:
       the second Arabic edit on a handout must cost its own glyphs, not another
       copy of the program. */
    if let Some((font_id, cid_id, to_unicode_id)) = find_embedded_fallback(doc, basefont) {
        extend_embedded_fallback(doc, cid_id, to_unicode_id, &seen, &widths)?;
        let name = install_font_resource(doc, page_id, font_id, resource)?;
        return Ok((codes, widths, name));
    }

    let bbox = face.global_bounding_box();
    let scale = 1000.0 / face.units_per_em() as f32;

    let mut font_dict = Dictionary::new();
    font_dict.set("Length1", program.len() as i64);
    let font_stream = doc.add_object(Stream::new(font_dict, program.to_vec()));
    // Flate the embedded program: a TrueType face roughly halves, and this is the
    // bulk of what a fallback edit adds to the file.
    if let Ok(Object::Stream(stream)) = doc.get_object_mut(font_stream) {
        let _ = stream.compress();
    }
    let mut descriptor = Dictionary::new();
    descriptor.set("Type", Object::Name(b"FontDescriptor".to_vec()));
    descriptor.set("FontName", Object::Name(basefont.as_bytes().to_vec()));
    descriptor.set("Flags", 32);
    descriptor.set(
        "FontBBox",
        Object::Array(vec![
            Object::Real(f64::from(bbox.x_min as f32 * scale)),
            Object::Real(f64::from(bbox.y_min as f32 * scale)),
            Object::Real(f64::from(bbox.x_max as f32 * scale)),
            Object::Real(f64::from(bbox.y_max as f32 * scale)),
        ]),
    );
    descriptor.set("ItalicAngle", 0);
    descriptor.set("Ascent", Object::Real(f64::from(face.ascender() as f32 * scale)));
    descriptor.set("Descent", Object::Real(f64::from(face.descender() as f32 * scale)));
    descriptor.set(
        "CapHeight",
        Object::Real(f64::from(face.capital_height().unwrap_or(face.ascender()) as f32 * scale)),
    );
    descriptor.set("StemV", 80);
    descriptor.set("FontFile2", Object::Reference(font_stream));
    let desc_id = doc.add_object(descriptor);

    let mut cmap = String::new();
    cmap.push_str("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n");
    cmap.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
    cmap.push_str("/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n");
    cmap.push_str("1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
    cmap.push_str(&format!("{} beginbfchar\n", seen.len()));
    for (gid, text) in &seen {
        let utf16: String = text.chars().map(|c| format!("{:04X}", c as u32)).collect();
        cmap.push_str(&format!("<{gid:04X}> <{utf16}>\n"));
    }
    cmap.push_str("endbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    let to_unicode = doc.add_object(Stream::new(Dictionary::new(), cmap.into_bytes()));

    let mut w_array: Vec<Object> = Vec::new();
    for (gid, w) in &widths {
        w_array.push(Object::Integer(*gid as i64));
        w_array.push(Object::Array(vec![Object::Real(f64::from(*w))]));
    }
    let mut system_info = Dictionary::new();
    system_info.set("Registry", Object::String(b"Adobe".to_vec(), lopdf::StringFormat::Literal));
    system_info.set("Ordering", Object::String(b"Identity".to_vec(), lopdf::StringFormat::Literal));
    system_info.set("Supplement", 0);
    let mut cid = Dictionary::new();
    cid.set("Type", Object::Name(b"Font".to_vec()));
    cid.set("Subtype", Object::Name(b"CIDFontType2".to_vec()));
    cid.set("BaseFont", Object::Name(basefont.as_bytes().to_vec()));
    cid.set("CIDSystemInfo", Object::Dictionary(system_info));
    cid.set("FontDescriptor", Object::Reference(desc_id));
    cid.set("W", Object::Array(w_array));
    cid.set("CIDToGIDMap", Object::Name(b"Identity".to_vec()));
    cid.set("DW", 1000);
    let cid_id = doc.add_object(cid);
    let mut type0 = Dictionary::new();
    type0.set("Type", Object::Name(b"Font".to_vec()));
    type0.set("Subtype", Object::Name(b"Type0".to_vec()));
    type0.set("BaseFont", Object::Name(basefont.as_bytes().to_vec()));
    type0.set("Encoding", Object::Name(b"Identity-H".to_vec()));
    type0.set("DescendantFonts", Object::Array(vec![Object::Reference(cid_id)]));
    type0.set("ToUnicode", Object::Reference(to_unicode));
    let font_id = doc.add_object(type0);

    let resource = install_font_resource(doc, page_id, font_id, resource)?;
    Ok((codes, widths, resource))
}

/// One character of a page's text layer, for turning a click into a run to edit.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PageChar {
    /// Index to pass back in [`RunTarget`].
    pub index: usize,
    /// The character itself, empty for a synthetic line break.
    pub text: String,
    /// Box in unrotated page space `[x0, y0, x1, y1]`.
    pub bbox: [f32; 4],
    /// Base font name of the run this character belongs to, so the UI can type in
    /// the page's own face before anything has been edited.
    pub font: String,
    /// Font size of the run, in points.
    pub font_size: f32,
    /// Fill colour of the run as `[r, g, b, a]`.
    pub color: [u8; 4],
}

/// Lists the page's characters with their boxes.
///
/// # Errors
///
/// Returns [`EditError::PageOutOfRange`] when the page does not exist, or
/// [`EditError::Pdfium`] when the page has no text layer.
pub fn page_chars(document: &PdfDocument<'_>, page_index: usize) -> Result<Vec<PageChar>, EditError> {
    let pages = document.pages();
    if page_index >= usize::from(pages.len()) {
        return Err(EditError::PageOutOfRange(page_index));
    }
    let page = pages.get(page_index as u16).map_err(|e| EditError::Pdfium(e.to_string()))?;
    let text = page.text().map_err(|e| EditError::Pdfium(e.to_string()))?;
    let mut out = Vec::new();
    for c in text.chars().iter() {
        let Some(ch) = c.unicode_char() else { continue };
        let Ok(rect) = c.loose_bounds() else { continue };
        let (font, color) = match c.text_object() {
            Ok(object) => {
                let font = object.font().name();
                let color = match object.fill_color() {
                    Ok(c) => [c.red(), c.green(), c.blue(), c.alpha()],
                    Err(_) => [0, 0, 0, 255],
                };
                (font, color)
            }
            Err(_) => (String::new(), [0, 0, 0, 255]),
        };
        out.push(PageChar {
            index: usize::try_from(c.index()).unwrap_or(0),
            text: ch.to_string(),
            bbox: [
                rect.left().value,
                rect.bottom().value,
                rect.right().value,
                rect.top().value,
            ],
            font,
            font_size: c.scaled_font_size().value,
            color,
        });
    }
    Ok(out)
}

/// Rewrites one run of text on one page.
///
/// # Errors
///
/// Returns [`EditError::PageOutOfRange`] when the page does not exist,
/// [`EditError::Refused`] when the run cannot be rewritten safely (in which case
/// nothing is changed), and [`EditError::Pdf`] or [`EditError::Pdfium`] when the
/// document cannot be read or the page has no text layer.
pub fn edit_text(
    document: &PdfDocument<'_>,
    pdf_path: &Path,
    target: RunTarget,
    new_text: &str,
) -> Result<EditOutcome, EditError> {
    edit_text_with_style(document, pdf_path, target, new_text, EditStyle::default())
}

/// Rewrites one run of text on one page, optionally recolouring, resizing or
/// moving it at the same time.
///
/// # Errors
///
/// Same as [`edit_text`].
fn edit_on_doc(
    document: &PdfDocument<'_>,
    doc: &mut Document,
    target: RunTarget,
    new_text: &str,
    style: EditStyle,
    delete: bool,
    collect: &mut Vec<(usize, usize, String)>,
    all_moves: &mut Vec<Move>,
    all_expected: &mut Vec<ExpectedMove>,
    extra_lines: &[String],
    sources: &[Vec<(usize, usize)>],
    added: &mut Vec<AddedLine>,
) -> Result<EditReport, EditError> {
    if !delete && new_text.trim().is_empty() {
        return Err(EditError::Refused(Refusal::new(RefusalKind::EmptyText, "the new text is empty")));
    }
    let pages = document.pages();
    if target.page_index >= usize::from(pages.len()) {
        return Err(EditError::PageOutOfRange(target.page_index));
    }
    let page = pages
        .get(target.page_index as u16)
        .map_err(|e| EditError::Pdfium(e.to_string()))?;
    let page_text = page_text_all(&page)?;
    let pm = collect_chars(&page)?;
    let rotation = match page.rotation() {
        Ok(pdfium_render::prelude::PdfPageRenderRotation::Degrees90) => 1u8,
        Ok(pdfium_render::prelude::PdfPageRenderRotation::Degrees180) => 2,
        Ok(pdfium_render::prelude::PdfPageRenderRotation::Degrees270) => 3,
        Ok(pdfium_render::prelude::PdfPageRenderRotation::None) => 0,
        Err(e) => return Err(EditError::Pdfium(e.to_string())),
    };

    let page_map = doc.get_pages();
    let page_id = *page_map
        .get(&(target.page_index as u32 + 1))
        .ok_or(EditError::PageOutOfRange(target.page_index))?;
    let content = doc.get_page_content(page_id);
    let mut fonts: BTreeMap<String, FontInfo> = BTreeMap::new();
    if let Ok(page_dict) = doc.get_object(page_id).and_then(|o| o.as_dict()) {
        if let Ok(Object::Dictionary(res)) = page_dict.get(b"Resources").map(|o| resolve(&doc, o)) {
            if let Ok(Object::Dictionary(font_dict)) = res.get(b"Font").map(|o| resolve(&doc, o)) {
                for (name, value) in font_dict.iter() {
                    if let Object::Dictionary(d) = resolve(&doc, value) {
                        let key = String::from_utf8_lossy(name).into_owned();
                        let info = load_font(&doc, &key, d);
                        fonts.insert(key, info);
                    }
                }
            }
        }
    }
    let two_byte_fonts: BTreeSet<String> = fonts
        .iter()
        .filter(|(_, info)| info.two_byte)
        .map(|(name, _)| name.clone())
        .collect();
    let blocks = parse_blocks_with(&content, &two_byte_fonts);
    let stream = stream_chars(&blocks, &fonts);
    if std::env::var("RN_DEBUG").is_ok() {
        eprintln!("fonts={:?} stream={} pdfium_chars={}", fonts.keys().collect::<Vec<_>>(), stream.len(), pm.chars.len());
    }
    let geom = run_geometry(&pm, target.start, target.end);
    let positions = stream_positions(&blocks, &fonts);
    let located = locate_run(
        &stream,
        &positions,
        &pm,
        &blocks,
        &fonts,
        &page_text,
        target.start,
        target.end,
        geom.baseline,
        geom.x0,
        delete,
    );
    let (matched, other_matches, mut loose, pairing) = match located {
        Ok(found) => found,
        // Removing text does not need the characters to agree: whatever is drawn in
        // the box the selection occupies is what leaves the page. Replacing text does:
        // a wrong decode must never take glyphs away, so an edit that cannot be
        // resolved refuses instead of sweeping the box.
        Err(EditError::Refused(refusal)) if delete => match locate_by_box(&stream, &positions, &geom, &blocks) {
            Some(found) => (found, 0, true, None),
            None => return Err(EditError::Refused(refusal)),
        },
        Err(other) => return Err(other),
    };
    let alignment_divergences = other_matches;
    // The pieces are already in the text layer's own order: they were built from the
    // characters in the order the text layer reports them. Sorting them by baseline
    // instead put a run drawn a hair higher than the rest of its line - a bold label,
    // a run in a smaller size - after the words it sits between, so a perfectly
    // ordinary line decoded as "difficult to determine, is since a" against the
    // page's "is difficult to determine, since a" and the edit refused.
    /* A selection that ends with a space asks for that space to be replaced as well.
       The piece has to cover it: left in place, the page keeps its own space code and
       the caller's replacement puts the space it sent beside it, and a selection that
       had one space comes back with two. */
    /* How many space codes the selection itself names at its end. One is the ordinary
       case - "Rejoin " - and the piece covers exactly that many: a page that carries two
       spaces there keeps the one the selection did not name, which is not the editor's
       to take. */
    let selected: Vec<char> = page_text
        .chars()
        .skip(target.start)
        .take(target.end - target.start)
        .collect();
    let named_trailing_spaces = selected.iter().rev().take_while(|c| c.is_whitespace()).count();
    let mut pieces = pieces_for_run(&matched, &stream, &blocks, &fonts, false)?;
    if named_trailing_spaces > 0 {
        if let Some(last) = pieces.last_mut() {
            let seg = &blocks[last.block].segments[last.segment];
            if let Some(font) = fonts.get(&seg.font) {
                let codes = seg.codes();
                let mut taken = 0;
                while taken < named_trailing_spaces
                    && last.code_end < codes.len()
                    && matches!(font.to_unicode.get(&codes[last.code_end]), Some(' ') | Some('\u{a0}'))
                {
                    last.code_end += 1;
                    taken += 1;
                }
            }
        }
    }

    let first = &pieces[0];
    let first_seg = &blocks[first.block].segments[first.segment];
    let Some(first_font) = fonts.get(&first_seg.font) else {
        return Err(EditError::Pdf(format!("font {} is missing", first_seg.font)));
    };
    let (mut old_text, mut width_old) = measure_pieces(&pieces, &blocks, &fonts)?;
    let selected: String = page_text.chars().skip(target.start).take(target.end - target.start).collect();
    if std::env::var("RN_DEBUG").is_ok() {
        let spans: Vec<(usize, usize, usize, usize)> =
            pieces.iter().map(|p| (p.block, p.segment, p.code_start, p.code_end)).collect();
        eprintln!(
            "old={:?}\nsel={:?}\npieces={:?} matched={:?}",
            old_text, selected, spans, matched
        );
    }
    // The resolved run must be the text the user selected. When it is not, the page
    // is left exactly as it is: a decode that cannot be trusted must never take
    // glyphs away, because the wrong glyphs cost the user his handout.
    //
    // Right-to-left text is where comparing the two strings cannot answer this: the
    // stream draws the word in visual order and the text layer reports it in logical
    // order, so the two never agree character for character. Where the run was found
    // by place, the pairing is the evidence, and it is held to the same standard: the
    // span may draw nothing the selection did not claim.
    let covered = match &pairing {
        Some(pairing) => pairing_covers(pairing, &stream, &pieces, &selected),
        None => agrees_with_placeholders(&old_text, &selected),
    };
    /* When the font maps its codes to nothing readable, the characters cannot be
       compared - and that is a property of the file, not of the run: a PowerPoint
       export draws four fifths of its runs that way. Their places still say which
       glyphs are which, so a match whose glyphs sit one for one on the selection's
       boxes is the selection. */
    /* Whether the characters themselves proved the match, before place was allowed
       to stand in for them. */
    let proved_by_text = covered;
    let covered = covered || pieces_sit_on_run(&pm, &positions, &matched, target.start, target.end);
    if !loose && !covered {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::AlignmentFailed,
            "the resolved run does not match the selection",
        )));
    }
    /* A run resolved by its box is only the selection while every glyph that would
       leave the page sits inside that box. One glyph outside it belongs to text the
       user did not select, and taking it is how a whole character disappeared from a
       word with the edit reporting success: the page came back missing a letter
       nobody had asked to remove. Nothing is written when that happens. */
    /* The box check is the guard for a run whose characters could not be compared.
       Where they were, the text is the stronger evidence and the boxes - built from
       a pen that kerns, and from kerning the text layer does not report - are the
       weaker one: holding a proven match to them refused long URLs and lines on his
       own deck for no gain. */
    let tol = (0.6 * (geom.y1 - geom.y0).abs()).max(1.0);
    /* A glyph's own place is the pen it was set from, and the run's box is the ink
       the text layer measured: they differ by a fraction of a character, never by a
       whole one. The allowance is a quarter of the size, so a neighbour - a full
       advance away - is still outside it, while the run's own glyphs are not. */
    let size = pm.chars.get(target.start).map_or(10.0, |c| c.2);
    let pad = (0.25 * size).max(0.75);
    for index in matched.iter().filter(|_| !proved_by_text) {
        let Some((x, y)) = positions.get(*index) else { continue };
        let inside = *x >= geom.x0 - pad && *x <= geom.x1 + pad && (*y - geom.baseline).abs() <= tol;
        if !inside {
            return Err(EditError::Refused(Refusal::new(
                RefusalKind::AlignmentFailed,
                "the glyphs under the selection reach past it, so removing them could take a character you did not select",
            )));
        }
    }

    // The page's fonts carry no shaping rules and no Unicode cmap, so Arabic is
    // always drawn with the bundled face.
    let arabic = new_text.chars().any(super::arabic::is_arabic);
    /* A code the file gives no character for reaches this point as a placeholder or
       a control character, and no face can draw one. Left to the font embedder the
       edit fails as a pdf error naming a missing glyph, which says nothing a reader
       of the message can act on. Say what is wrong instead. */
    if !delete {
        if let Some(bad) = new_text.chars().find(|c| is_placeholder(*c)) {
            return Err(EditError::Refused(Refusal::new(
                RefusalKind::UnnamedGlyph,
                format!(
                    "the file gives no character for one of the glyphs in this run (U+{:04X}), so there is no text to write back",
                    bad as u32
                ),
            )));
        }
    }
    /* A lam-alef is written as one glyph standing for two letters, and its
       `/ToUnicode` entry alone gives the pair back reversed. The run carries a
       marked-content span with `/ActualText` instead, which every reader tested honours,
       so the ligature is written and the word still extracts as it was typed. */
    let (reuse, missing) = if delete {
        (Some(Vec::new()), None)
    } else if arabic {
        (None, new_text.chars().next())
    } else {
        first_font.plan(new_text)
    };
    let used_fallback = reuse.is_none();
    let mut fallback_resource = String::new();
    let (new_codes, width_new) = match reuse {
        Some(codes) => {
            let w = width_of(first_font, &codes, first_seg, new_text);
            (codes, w)
        }
        None => {
            let base = first_font.base.to_ascii_lowercase();
            let serif = base.contains("serif") || base.contains("times");
            // The page's own weight, so a bold label keeps its bold after the edit.
            let bold = base.contains("bold");
            let (codes, widths, name) = embed_fallback(doc, page_id, new_text, serif, arabic, bold)?;
            fallback_resource = name;
            let mut w = 0.0f32;
            for c in &codes {
                w += widths.get(c).copied().unwrap_or(0.0) / 1000.0 * first_seg.size;
            }
            w *= first_seg.horizontal_scale;
            (codes, w)
        }
    };
    /* A page font with no text map of its own can draw the new glyphs and cannot
       name them: the word would render and would not extract or search. */
    if !used_fallback && first_font.encoding_only {
        install_text_map(doc, page_id, &first_seg.font)?;
    }
    let width_new = match style.font_size {
        Some(size) if first_seg.size.abs() > f32::EPSILON => width_new * (size / first_seg.size),
        _ => width_new,
    };
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    let mut moves: Vec<Move> = Vec::new();
    let mut expected: Vec<ExpectedMove> = Vec::new();
    /* Longer text pushes the rest of its line instead of being refused.
       The alternative - "the new text needs 518pt but only 410pt is free" - tells
       him no for the most ordinary edit there is, and a page he cannot lengthen a
       word on is not an editable page. Everything that follows on the same line
       moves right by exactly the overflow, which is what a word processor does. */
    let mut pushed = 0usize;
    let mut overrun = 0.0f32;
    let mut shift_next = 0.0f32;
    /* The new width is measured in the run's own text space; the free space on the
       page is in page points. On a page whose text is drawn through a scaling
       matrix those are different numbers by a large factor, and comparing them
       directly is what refused a two-character number that plainly fitted: the
       width came out as a whole line. Both sides are brought to page points here. */
    let text_to_page = first_seg.device_x_scale().abs().max(0.0001);
    /* The fit check asks the same question the page will answer: how wide is this
       text, in page points. `measure_run` applies the per-code widths, Tc, Tw on
       code 32 only, the TJ adjustment, Tz and both matrices, which is exactly
       what the page does; `width_of` does not, and the two disagree on any run
       carrying a TJ array. Where it can answer, its answer is the one used. */
    let measured_page = measure_run(
        first_font,
        &[Item::Codes(new_codes.clone())],
        0,
        new_codes.len(),
        first_seg,
    );
    let width_new_page = match &measured_page {
        Ok(points) => match style.font_size {
            Some(size) if first_seg.size.abs() > f32::EPSILON => points * (size / first_seg.size),
            _ => *points,
        },
        Err(refusal) => {
            /* The one place the fit check can still measure the old way. If a wrap
               ever looks wrong on his machine, this line says whether the cause was
               the measurement refusing or the measurement being wrong. */
            eprintln!(
                "[wrap] fit check fell back to width_of: font {} refused measure_run: {}",
                first_font.base, refusal
            );
            width_new * text_to_page
        }
    };
    if !delete && width_new_page > geom.available + 0.01 {
        let overflow = width_new_page - geom.available;
        pushed = push_line_tail(
            &pm,
            &blocks,
            &content,
            &geom,
            overflow,
            &mut replacements,
            &mut moves,
        );
        if pushed > 0 {
            /* The page's own answer: the text after the run has to move by exactly
               the width that did not fit, on this line and no other. */
            let height = (geom.y1 - geom.y0).abs().max(1.0);
            expected.push(ExpectedMove {
                line: geom.baseline,
                delta: [overflow, 0.0],
                tol: (0.5 * height).max(0.5),
                origin: MoveOrigin::Page,
            });
        }
        if pushed == 0 && geom.bounded {
            /* Nothing on the line could be moved, and the space this run may use
               stops at text that is already there. Growing over it would draw one
               run on top of another, so the edit is refused instead. */
            return Err(EditError::Refused(Refusal::new(
                RefusalKind::NoRoom,
                format!(
                    "the new text needs {width_new_page:.1}pt but only {:.1}pt is free before the next text",
                    geom.available
                ),
            )));
        }
        if pushed == 0 {
            /* Nothing follows on the line, so there is nothing to push - but the page
               has an edge, and text drawn past it is not an edit that happened: it is
               a line hanging off the sheet that the reader cannot read and cannot undo
               without first knowing it is there. Refused, and the refusal says how
               much of it would have fallen off.
               This is the guard until the decision about wrapping and pushing is made;
               if that decision is to wrap, this is what gets replaced by it. */
            let right_edge = geom.x0 + width_new_page;
            if right_edge > pm.page_width + 0.5 {
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::NoRoom,
                    format!(
                        "the new text would run {:.1}pt past the edge of the page: it needs {:.1}pt and there is {:.1}pt left on the sheet",
                        right_edge - pm.page_width,
                        width_new_page,
                        (pm.page_width - geom.x0).max(0.0)
                    ),
                )));
            }
            /* It fits inside the page, so it runs on towards the margin and the report
               says how far past the free space it went, for the caller to mention. */
            overrun = overflow;
        } else {
            shift_next = overflow;
        }
    }
    /* A right-to-left run grows to the right, and `push_line_tail` moves the blocks
       that sit there, so a word that needs room is placed by moving the text beside
       it, the same way a word processor does. What it cannot move is text that shares
       the run's own block: that stays where it is and the wider word would run over
       it. So the case with nothing to move is the one refused. */
    if arabic && !delete && pushed == 0 && width_new_page > geom.available + 0.01 {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::UnsupportedLayout,
            "a longer Arabic word would move the rest of its line the wrong way",
        )));
    }

    // A move has to land on blank paper. Every character box is already in hand, so
    // the destination is tested against the page's own text before anything changes.
    if let Some([dx, dy]) = style.move_by {
        let dest = [geom.x0 + dx, geom.y0 + dy, geom.x0 + width_new + dx, geom.y1 + dy];
        for (index, c) in pm.chars.iter().enumerate() {
            if index >= target.start && index < target.end {
                continue;
            }
            if is_spaceish(pm.kinds[index]) {
                continue;
            }
            let other = [c.4, c.5, c.3, c.6];
            if boxes_overlap(dest, other) {
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::NoRoom,
                    "there is already text there",
                )));
            }
        }
    }

    // An edit whose new text is the old text is not an edit. No operator is
    // rewritten, so the page stream is never touched and the saved file comes out
    // byte-identical to the one that went in.
    let identity = !delete
        && style.is_plain()
        && !style.reemit
        && extra_lines.is_empty()
        && selected == new_text;
    let shown: &[Piece] = if identity { &pieces[..0] } else { &pieces[..] };
    for (index, piece) in shown.iter().enumerate() {
        let block = &blocks[piece.block];
        let seg = &block.segments[piece.segment];
        let font = fonts
            .get(&seg.font)
            .ok_or_else(|| EditError::Pdf("font missing".to_string()))?;
        let all = seg.codes();
        let removed: Vec<u16> = all[piece.code_start..piece.code_end].to_vec();
        let removed_text: String = removed
            .iter()
            .map(|c| font.to_unicode.get(c).copied().unwrap_or('\u{fffd}'))
            .collect();
        let advance_new = if index == 0 { width_new } else { 0.0 };
        let codes_for_this_run: &[u16] = if index == 0 { &new_codes } else { &[] };
        let (items, kern) = match rewritten_items(
            font,
            seg,
            piece.code_start,
            piece.code_end,
            codes_for_this_run,
            advance_new,
        ) {
            Ok(built) => built,
            Err(refusal) => {
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::UnsupportedLayout,
                    format!("the run's own advance cannot be measured: {refusal}"),
                )))
            }
        };

        let source = if !used_fallback || index > 0 {
            /* The run's own `TJ` adjustments are part of where its glyphs sit, and
               `rewritten_items` keeps every one of them that lies outside the edit. */
            if items.is_empty() {
                String::new()
            } else {
                format!("{} TJ", build_array(&items, font.two_byte))
            }
        } else {
            // A different face: draw the prefix, switch, draw the new text, switch
            // back, then the kern and the suffix. No Td is emitted anywhere, so the
            // line matrix never moves and later text cannot shift.
            let mut out = Vec::new();
            let pre_items = items_before(&seg.items, piece.code_start);
            if !pre_items.is_empty() {
                out.push(format!("{} TJ", build_array(&pre_items, font.two_byte)));
            }
            if !new_codes.is_empty() {
                /* The run goes inside a marked-content span carrying the text it
                   really says. Without it a lam-alef, one glyph for two letters, comes
                   back from any reader as the pair reversed; with it the word extracts
                   as it was typed. Only the new text is inside the span: the prefix
                   before it keeps its own text. */
                let mut inside = Vec::new();
                inside.push(format!("/{} {} Tf", fallback_resource, seg.size));
                inside.push(format!("{} Tj", format_codes(&new_codes, true)));
                inside.push(format!("/{} {} Tf", seg.font, seg.size));
                let body = inside.join(" ");
                if arabic {
                    out.push(format!(
                        "/Span << /ActualText {} >> BDC {} EMC",
                        actual_text_string(new_text),
                        body
                    ));
                } else {
                    out.push(body);
                }
            }
            let mut tail: Vec<Item> = Vec::new();
            if kern.abs() > 0.01 {
                tail.push(Item::Kern(kern));
            }
            tail.extend(items_after(&seg.items, piece.code_end));
            if !tail.is_empty() {
                out.push(format!("{} TJ", build_array(&tail, font.two_byte)));
            }
            out.join(" ")
        };

        if index == 0 && !new_text.is_empty() && !source.contains("Tj") && !source.contains("TJ") {
            // Never take text out without putting the replacement somewhere: a
            // refusal costs one action, a missing title costs the handout.
            return Err(EditError::Refused(Refusal::new(
                RefusalKind::AlignmentFailed,
                "the replacement could not be placed where the selected text was",
            )));
        }
        if source.is_empty() {
            // Nothing of this show survives: drop the show operator itself, not the
            // block around it. Deleting the block would take the new text that a
            // previous piece of the same run just placed.
            replacements.push((seg.start, seg.end, String::new()));
        } else if style.is_plain() {
            replacements.push((seg.start, seg.end, source));
        } else {
            // Restyling rewrites the whole block, so the block must hold this run
            // alone; otherwise the wrapper would restyle its neighbours too.
            if block.segments.len() != 1 {
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::UnsupportedLayout,
                    "this run shares its block with other text, so it cannot be restyled on its own",
                )));
            }
            let before = &content[block.start..seg.start];
            let after = &content[seg.end..block.end];
            let mut block_source = String::from_utf8_lossy(before).into_owned();
            block_source.push_str(&style_inline(&style, seg));
            block_source.push_str(&source);
            block_source.push_str(&String::from_utf8_lossy(after));
            let (open, close) = style_wrapper(&style);
            replacements.push((block.start, block.end, format!("{open}{block_source}{close}")));
        }
    }

    if !extra_lines.is_empty() {
        /* A box that needs more lines than the page drew gets them here. The run keeps
           its first line, and every further line is written as its own text object
           below it: same font resource, same size, same glyph codes, on the page's own
           line pitch. Nothing else on the page moves. */
        let last = shown.last().ok_or_else(|| {
            EditError::Refused(Refusal::new(
                RefusalKind::UnsupportedLayout,
                "the box's own line was not drawn, so there is nothing to put a line under",
            ))
        })?;
        let tail = &blocks[last.block];
        let tail_seg = &tail.segments[last.segment];
        let tail_font = fonts
            .get(&tail_seg.font)
            .ok_or_else(|| EditError::Pdf("font missing".to_string()))?;
        let pitch = line_pitch(&pm, geom.baseline, tail_seg.size.abs().max(1.0));
        let ascent = (geom.y1 - geom.baseline).max(0.0);
        let descent = (geom.baseline - geom.y0).max(0.0);
        let device = tail_seg.device_x_scale().abs().max(0.0001);
        /* The block ends with `ET`, so the first object needs a separator of its own:
           `ETq` would read as one operator and the `q` would never be seen. */
        let mut objects = String::from("\n");
        for (at, line) in extra_lines.iter().enumerate() {
            if line.trim().is_empty() {
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::EmptyText,
                    "one of the lines the box wraps into has no words in it",
                )));
            }
            /* The line's codes come from the run itself: its words are the run's own
               words, so the glyphs are the run's own glyphs. Nothing is looked up by
               character, which is the one lookup a subset cannot always answer. */
            /* The line's codes come from the runs that draw its words. When the caller
               says which page characters each word is, every one of them is traced back
               to the run and the code that draws it - the page's own glyphs, in the
               page's own fonts. Without that, the line is taken as the run's own tail,
               which is the case of a box whose words all come from one run. */
            let ranges: Vec<(usize, usize)> = sources.get(at).cloned().unwrap_or_default();
            let mut slices: Vec<(usize, usize, usize, usize)> = Vec::new();
            if ranges.is_empty() {
                let run_codes = tail_seg.codes();
                let mut end = run_codes.len();
                while end > 0
                    && tail_font
                        .to_unicode
                        .get(&run_codes[end - 1])
                        .map_or(false, |c| c.is_whitespace())
                {
                    end -= 1;
                }
                let want: Vec<char> = line.chars().collect();
                let mut cut = end;
                let mut left = want.len();
                while left > 0 && cut > 0 {
                    cut -= 1;
                    match tail_font.to_unicode.get(&run_codes[cut]).copied() {
                        Some(character) if character == want[left - 1] => left -= 1,
                        Some(_) => {
                            return Err(EditError::Refused(Refusal::new(
                                RefusalKind::UnsupportedLayout,
                                "the added line is not the run's own words, so its glyphs cannot be taken from the run",
                            )))
                        }
                        None => left -= 1,
                    }
                }
                if left != 0 {
                    return Err(EditError::Refused(Refusal::new(
                        RefusalKind::UnsupportedLayout,
                        "the added line is not the run's own words, so its glyphs cannot be taken from the run",
                    )));
                }
                slices.push((last.block, last.segment, cut, run_codes.len()));
            } else {
                for (at, (from, to)) in ranges.iter().enumerate() {
                    /* A gap in front of this range is drawn by the run the range
                       starts in, as the space code before its first word: that is the
                       only place the page keeps it. */
                    for piece in pieces_of_range(&pm, &positions, &stream, &blocks, &fonts, *from, *to, geom.baseline, at == 0)? {
                        slices.push((piece.block, piece.segment, piece.code_start, piece.code_end));
                    }
                }
            }
            /* Every slice must come from a run at the same size as the line it is set
               in: a line assembled from two sizes is not the line the box asked for. */
            for (block, segment, _, _) in &slices {
                let seg = &blocks[*block].segments[*segment];
                if (seg.size - tail_seg.size).abs() > 0.01 {
                    return Err(EditError::Refused(Refusal::new(
                        RefusalKind::UnsupportedLayout,
                        format!(
                            "the added line takes words set at {:.2}pt and at {:.2}pt, so it cannot be one line",
                            tail_seg.size, seg.size
                        ),
                    )));
                }
            }
            let width_page = measure_slices(&blocks, &fonts, &slices).map_err(|refusal| {
                EditError::Refused(Refusal::new(
                    RefusalKind::UnsupportedLayout,
                    format!("the added line's own width cannot be measured: {refusal}"),
                ))
            })?;
            let (resource, two_byte, used_fallback) = (tail_seg.font.clone(), tail_font.two_byte, false);
            let missing_char: Option<char> = None;
            let baseline = geom.baseline - pitch * (at + 1) as f32;
            let ink = [geom.x0, baseline - descent, geom.x0 + width_page, baseline + ascent];
            if ink[2] > pm.page_width + 0.5 {
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::NoRoom,
                    format!(
                        "the added line would run {:.1}pt past the edge of the page, so nothing was changed",
                        ink[2] - pm.page_width
                    ),
                )));
            }
            if ink[1] < -0.5 {
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::NoRoom,
                    "the added line would fall off the bottom of the page, so nothing was changed",
                )));
            }
            /* A line that lands on text already there is a line the reader cannot read,
               and drawing one over a neighbour is not a wrap. It is refused by name, with
               the two ways out. */
            for (index, c) in pm.chars.iter().enumerate() {
                if index >= target.start && index < target.end {
                    continue;
                }
                if is_spaceish(pm.kinds[index]) {
                    continue;
                }
                if boxes_overlap(ink, [c.4, c.5, c.3, c.6]) {
                    return Err(EditError::Refused(Refusal::new(
                        RefusalKind::NoRoom,
                        format!(
                            "the added line would land on text already on the page ({:?} at {:.1}, {:.1}): widen the box or free some space",
                            pm.kinds[index], c.0, c.1
                        ),
                    )));
                }
            }
            /* The object is written where the block's own graphics state is still in
               force, so its place is given in the block's text space: the inverse of the
               page transform turns the place on the page into the numbers `Tm` takes. */
            /* One object per run the line draws from, chained along the baseline: each
               keeps its own font resource and its own codes, so a line that takes a bold
               word from the run beside it stays the page's own type. */
            let mut cursor = geom.x0;
            let mut body = String::new();
            let mut used: Vec<String> = Vec::new();
            for (block, segment, from, to) in &slices {
                let seg = &blocks[*block].segments[*segment];
                let font = fonts
                    .get(&seg.font)
                    .ok_or_else(|| EditError::Pdf("font missing".to_string()))?;
                let all = seg.codes();
                let to = (*to).min(all.len());
                let from = (*from).min(to);
                if from == to {
                    continue;
                }
                let part = all[from..to].to_vec();
                let advance = measure_run(font, &seg.items, from, to, seg).map_err(|refusal| {
                    EditError::Refused(Refusal::new(
                        RefusalKind::UnsupportedLayout,
                        format!("a word of the added line cannot be measured: {refusal}"),
                    ))
                })?;
                let (tx, ty) = inverse_point(seg.ctm, cursor, baseline);
                body.push_str(&format!(
                    "/{} {} Tf 1 0 0 1 {:.4} {:.4} Tm {} Tj ",
                    seg.font,
                    seg.size,
                    tx,
                    ty,
                    format_codes(&part, font.two_byte)
                ));
                if used.last().map_or(true, |last| *last != seg.font) {
                    used.push(seg.font.clone());
                }
                cursor += advance;
            }
            objects.push_str(&format!("q BT {}ET Q\n", body));
            added.push(AddedLine {
                text: line.clone(),
                font: resource,
                fonts: used,
                font_size: tail_seg.size,
                baseline,
                rect: ink,
                used_fallback,
                missing_char,
            });
        }
        replacements.push((tail.end, tail.end, objects));
    }

    collect.extend(replacements);
    all_moves.extend(moves);
    all_expected.extend(expected);

    Ok(EditReport {
            page_index: target.page_index,
            font: first_seg.font.clone(),
            font_base: first_font.base.clone(),
            font_size: first_seg.size,
            old_text: selected.clone(),
            new_text: new_text.to_string(),
            used_fallback,
            missing_char: missing,
            fallback_face: if used_fallback {
                Some(if first_font.program.is_none() {
                    FallbackFace::NotInFile
                } else {
                    FallbackFace::SubsetMissing
                })
            } else {
                None
            },
            width_old,
            width_new,
            available: geom.available,
            rect: [
                geom.x0 + style.move_by.map_or(0.0, |m| m[0]),
                geom.y0 + style.move_by.map_or(0.0, |m| m[1]),
                geom.x1 + style.move_by.map_or(0.0, |m| m[0]),
                geom.y1 + style.move_by.map_or(0.0, |m| m[1]),
            ],
            rect_new: [
                geom.x0 + style.move_by.map_or(0.0, |m| m[0]),
                geom.y0 + style.move_by.map_or(0.0, |m| m[1]),
                geom.x0 + width_new + style.move_by.map_or(0.0, |m| m[0]),
                geom.y1 + style.move_by.map_or(0.0, |m| m[1]),
            ],
            resized: style.font_size.is_some(),
            moved: style.move_by.is_some(),
        rotation,
        alignment_divergences,
        shift_next,
        overrun,
    })
}

fn page_object_id(doc: &Document, page_index: usize) -> Result<lopdf::ObjectId, EditError> {
    doc.get_pages()
        .get(&(page_index as u32 + 1))
        .copied()
        .ok_or(EditError::PageOutOfRange(page_index))
}

/// One glyph run as the parser sees it: everything that decides where its glyphs
/// land and which glyphs they are.
fn run_key(seg: &Segment) -> String {
    format!(
        "{}|{:.5}|{:.5}|{:.5}|{:.5}|{:?}",
        seg.font,
        seg.size,
        seg.horizontal_scale,
        seg.char_spacing,
        seg.word_spacing,
        seg.codes()
    )
}

/// The part of a showing operator's items that draws the codes before `at`,
/// carrying their own `TJ` adjustments with them.
fn items_before(items: &[Item], at: usize) -> Vec<Item> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    for item in items {
        match item {
            Item::Kern(k) => {
                if pos <= at {
                    out.push(Item::Kern(*k));
                }
            }
            Item::Codes(codes) => {
                let mut chunk = Vec::new();
                for c in codes {
                    if pos < at {
                        chunk.push(*c);
                    }
                    pos += 1;
                }
                if !chunk.is_empty() {
                    out.push(Item::Codes(chunk));
                }
            }
        }
    }
    out
}

/// The part that draws the codes from `at` on, with their own adjustments.
fn items_after(items: &[Item], at: usize) -> Vec<Item> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    for item in items {
        match item {
            Item::Kern(k) => {
                if pos >= at {
                    out.push(Item::Kern(*k));
                }
            }
            Item::Codes(codes) => {
                let mut chunk = Vec::new();
                for c in codes {
                    if pos >= at {
                        chunk.push(*c);
                    }
                    pos += 1;
                }
                if !chunk.is_empty() {
                    out.push(Item::Codes(chunk));
                }
            }
        }
    }
    out
}

/// A run that has to come out of the rewrite unchanged, and the one move the
/// rewrite is allowed to have made to it.
struct KeptRun {
    /// Font, size, spacing and glyphs, exactly as they were.
    key: String,
    /// Device matrix as it was.
    device: [f32; 6],
    /// Page-space move the rewrite wrote into this run's block. `[0.0, 0.0]` when
    /// the run was not in a block the rewrite moved.
    allowed: [f32; 2],
}

/// A positioning operator the rewrite itself changed: the byte span it replaced,
/// the page-space move it was written to make, and the line it belongs to.
struct Move {
    start: usize,
    end: usize,
    delta: [f32; 2],
    /// Who asked for this move, so the check can tell the page's own reasons from his.
    origin: MoveOrigin,
    /// Baseline of the block the operator positions, in page space, as it was
    /// before the rewrite. This is how a move is matched to its expectation.
    line: f32,
}

/// What the page itself says a line has to move by, worked out from the page as it
/// was before anything was written: the width that did not fit, or the line step
/// being closed. It never comes from the code that writes the move, which is the
/// point - a recorded move that disagrees with this is refused even when the file
/// agrees with the record.
struct ExpectedMove {
    /// Page-space baseline of the line the move belongs to.
    line: f32,
    /// Distance that line has to travel, in page points.
    delta: [f32; 2],
    /// How far a block's baseline may sit from `line` and still be the same line.
    tol: f32,
    /// Who asked for the move. A move the engine worked out from the page (a gap
    /// closing, a line pushed by an overflow) can only be checked against the page's
    /// own answer; a move the user asked for carries his delta. Keeping the two apart
    /// is what stops a nudge from being accepted as if the page had asked for it, and
    /// an invented move from hiding behind a user's.
    origin: MoveOrigin,
}

/// Who asked for a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MoveOrigin {
    /// The page itself: a gap closing, or text pushed by a wider replacement.
    Page,
    /// The user, by hand: a nudge of the selection he made.
    User,
}

/// How far a recorded move may sit from the page's own expectation. Both are page
/// points worked out from the same numbers, so only rounding separates them.
const EXPECTED_TOLERANCE: f32 = 0.05;

/// How far a moved run's device matrix may sit from the position we meant to give
/// it. The numbers are written to four decimals in text space, so the page position
/// that comes back can differ by that rounding carried through the block's matrix.
const MOVED_TOLERANCE: f32 = 0.01;

/// How far an unmoved run's device matrix may sit from where it was. A run the
/// rewrite leaves alone keeps its numbers, so this is only float noise from
/// re-parsing.
const STILL_TOLERANCE: f32 = 0.0001;

/// Counts the structural operators and reports whether the nesting ever went
/// negative, so a broken `q`/`Q` or `BT`/`ET` pair cannot slip through.
fn nesting(data: &[u8]) -> (usize, usize, usize, usize, bool) {
    let mut q = 0usize;
    let mut qq = 0usize;
    let mut bt = 0usize;
    let mut et = 0usize;
    let mut depth = 0i32;
    let mut broken = false;
    for tok in tokenize(data) {
        if tok.kind != TokKind::Operator {
            continue;
        }
        match tok.bytes.as_slice() {
            b"q" => {
                q += 1;
                depth += 1;
            }
            b"Q" => {
                qq += 1;
                depth -= 1;
                if depth < 0 {
                    broken = true;
                }
            }
            b"BT" => bt += 1,
            b"ET" => et += 1,
            _ => {}
        }
    }
    (q, qq, bt, et, broken)
}

/// True when every entry of `kept` appears in `now`, in the same order, and
/// either exactly where it was or exactly where the rewrite said it would move it.
fn kept_in_order(kept: &[KeptRun], now: &[(String, [f32; 6])]) -> bool {
    let mut at = 0usize;
    for want in kept {
        let mut moved = want.device;
        moved[4] += want.allowed[0];
        moved[5] += want.allowed[1];
        let mut found = false;
        for (offset, (key, device)) in now[at..].iter().enumerate() {
            if *key != want.key {
                continue;
            }
            if near(*device, want.device, STILL_TOLERANCE)
                || near(*device, moved, MOVED_TOLERANCE)
            {
                at += offset + 1;
                found = true;
                break;
            }
            // The same text in the same font, somewhere it has no right to be.
            return false;
        }
        if !found {
            return false;
        }
    }
    true
}

/// A number as the content stream will write it, to four decimals.
fn round4(v: f32) -> f32 {
    (v * 10_000.0).round() / 10_000.0
}

/// True when two device matrices agree to `tol` in every entry.
fn near(a: [f32; 6], b: [f32; 6], tol: f32) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() <= tol)
}

/// Proves the rewrite changed only what the edit touched.
///
/// The new content stream is parsed again from scratch. Every glyph run that lay
/// outside the replaced spans must still be there, in order, with the same font,
/// size, spacing and device matrix, and the `q`/`Q` and `BT`/`ET` nesting must be
/// intact. When that cannot be proven the edit is refused and the page is never
/// written, so a saved file is always a file that passed this check.
fn verify_conservation(
    old: &[u8],
    new: &[u8],
    spans: &[(usize, usize)],
    insertions: &[(usize, usize)],
    moves: &[Move],
    expected: &[ExpectedMove],
    added: usize,
) -> Result<(), EditError> {
    let (q0, qq0, bt0, et0, _) = nesting(old);
    let (q1, qq1, bt1, et1, broken) = nesting(new);
    if broken || q1 != qq1 || bt1 != et1 {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::UnsupportedLayout,
            "the rewrite would leave the page's q/Q or BT/ET pairs unbalanced, so nothing was changed",
        )));
    }
    /* `added` is how many text blocks the rewrite was asked to add: a box that wraps
       into another line draws that line as its own object, which is one more BT/ET
       pair than the page had. A pair nobody declared is still refused - the point of
       the check is that every change to the page was asked for, not that the page can
       never grow. */
    /* What was inserted is read back from the inserted bytes themselves, so the page
       may only grow by exactly what the caller said it was adding. */
    let mut added_q = 0usize;
    let mut added_bt = 0usize;
    for (start, end) in insertions {
        let start = (*start).min(new.len());
        let end = (*end).min(new.len()).max(start);
        for tok in tokenize(&new[start..end]) {
            if tok.kind != TokKind::Operator {
                continue;
            }
            match tok.bytes.as_slice() {
                b"q" => added_q += 1,
                b"BT" => added_bt += 1,
                _ => {}
            }
        }
    }
    if (!insertions.is_empty() && added_bt != added)
        || q1 != q0 + added_q
        || qq1 != qq0 + added_q
        || bt1 != bt0 + added
        || et1 != et0 + added
    {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::UnsupportedLayout,
            "the rewrite would add or remove a text block or a saved state on the page, so nothing was changed",
        )));
    }
    let old_blocks = parse_blocks(old);
    let new_blocks = parse_blocks(new);
    let mut kept: Vec<KeptRun> = Vec::new();
    for block in &old_blocks {
        // What this line has to move by, according to the page as it was before the
        // rewrite. A block is identified by its own baseline, not by its text: two
        // lines that read the same are still two different lines.
        let baseline = block.segments.first().map(|s| s.device_at(0.0).1);
        let wanted = baseline.and_then(|line| {
            expected
                .iter()
                .find(|e| (e.line - line).abs() <= e.tol)
                .map(|e| e.delta)
        });
        let mut recorded = false;
        for mv in moves {
            if mv.start < block.start || mv.end > block.end {
                continue;
            }
            recorded = true;
            // The record has to be the page's own expectation. A move the writer
            // invented, however faithfully the file carries it out, is refused here.
            let agrees = wanted.map_or(false, |wanted| {
                (mv.delta[0] - wanted[0]).abs() <= EXPECTED_TOLERANCE
                    && (mv.delta[1] - wanted[1]).abs() <= EXPECTED_TOLERANCE
            });
            if !agrees {
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::UnsupportedLayout,
                    "the rewrite would move text by an amount the page did not ask for, so nothing was changed",
                )));
            }
        }
        let allowed = if recorded {
            wanted.unwrap_or([0.0, 0.0])
        } else {
            [0.0, 0.0]
        };
        for seg in &block.segments {
            let inside = spans
                .iter()
                .any(|(a, b)| seg.start >= *a && seg.end <= *b && seg.start < seg.end);
            if !inside {
                kept.push(KeptRun {
                    key: run_key(seg),
                    device: seg.device(),
                    allowed,
                });
            }
        }
    }
    /* The blocks that were added carry text that was not on the page before, so they
       are not part of the question the order check asks: did the text that stayed put
       stay where it was. They are found by where they were inserted, not by being last:
       a line added under a box sits in the middle of the page, with the rest of the
       page's text after it. */
    let kept_blocks: Vec<&Block> = if insertions.is_empty() {
        /* Nothing was inserted, so a declared addition can only be at the end. */
        new_blocks[..new_blocks.len().saturating_sub(added)].iter().collect()
    } else {
        let mut kept: Vec<&Block> = Vec::new();
        let mut found_added = 0usize;
        for block in &new_blocks {
            if insertions
                .iter()
                .any(|(start, end)| block.start >= *start && block.start < *end)
            {
                found_added += 1;
                continue;
            }
            kept.push(block);
        }
        if found_added != added {
            return Err(EditError::Refused(Refusal::new(
                RefusalKind::UnsupportedLayout,
                "the rewrite would add a text block it did not declare, so nothing was changed",
            )));
        }
        kept
    };
    let now: Vec<(String, [f32; 6])> = kept_blocks
        .iter()
        .flat_map(|b| b.segments.iter().map(|s| (run_key(s), s.device())))
        .collect();
    if !kept_in_order(&kept, &now) {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::UnsupportedLayout,
            "the rewrite would move or drop text that was not selected, so nothing was changed",
        )));
    }
    Ok(())
}

/// Applies the collected splices to the page in one pass and saves once.
fn commit(
    doc: &mut Document,
    page_id: lopdf::ObjectId,
    content: &[u8],
    mut replacements: Vec<(usize, usize, String)>,
    moves: &[Move],
    expected: &[ExpectedMove],
    added: usize,
) -> Result<Vec<u8>, EditError> {
    replacements.sort_by(|a, b| b.0.cmp(&a.0));
    let spans: Vec<(usize, usize)> = replacements.iter().map(|(a, b, _)| (*a, *b)).collect();
    /* Where the text that was added lands in the rewritten stream. The replacements are
       applied from the end of the page backwards, so walking them forwards and carrying
       the net growth of everything before gives each one its final place. */
    let mut ascending: Vec<(usize, usize, usize)> = replacements
        .iter()
        .map(|(start, end, source)| (*start, *end, source.len()))
        .collect();
    ascending.sort_unstable();
    let mut drift = 0i64;
    let mut insertions: Vec<(usize, usize)> = Vec::new();
    for (start, end, len) in &ascending {
        let at = (*start as i64 + drift).max(0) as usize;
        if *end == *start && *len > 0 {
            insertions.push((at, at + *len));
        }
        drift += *len as i64 - (*end as i64 - *start as i64);
    }
    let mut out_bytes = content.to_vec();
    for (start, end, source) in replacements {
        let end = end.min(out_bytes.len());
        let start = start.min(end);
        out_bytes.splice(start..end, source.into_bytes());
    }
    // Nothing leaves this module until the rewrite is proven to have touched only
    // the selected text. A failure here returns before the page is touched, so the
    // file on disk stays byte-identical.
    verify_conservation(content, &out_bytes, &spans, &insertions, moves, expected, added)?;
    let new_stream = doc.add_object(Stream::new(Dictionary::new(), out_bytes));
    // Keep the rewritten page compressed like the stream it replaces.
    if let Ok(Object::Stream(stream)) = doc.get_object_mut(new_stream) {
        let _ = stream.compress();
    }
    doc.get_object_mut(page_id)
        .map_err(|e| EditError::Pdf(e.to_string()))?
        .as_dict_mut()
        .map_err(|e| EditError::Pdf(e.to_string()))?
        .set("Contents", Object::Reference(new_stream));
    let mut bytes = Vec::new();
    /* The default save is the one that costs least over a session: it writes the
       objects plain, which unpacks the compressed object streams his deck arrived
       with and costs about 180KB once, and then about 2KB for each further edit.
       Packing them again was measured and is worse in use: it saves 60KB on the first
       edit and costs about 18KB on every edit after it, so a handful of edits on one
       handout comes out larger than leaving it alone. */
    doc.save_to(&mut bytes).map_err(|e| EditError::Pdf(e.to_string()))?;
    Ok(bytes)
}

/// Names the range that failed, so a batch refusal points at the right one.
fn with_range(index: usize, err: EditError) -> EditError {
    match err {
        EditError::Refused(r) => EditError::Refused(Refusal::new(
            r.kind,
            format!("range {}: {}", index + 1, r.message),
        )),
        other => other,
    }
}

fn check_overlaps(replacements: &[(usize, usize, String)]) -> Result<(), EditError> {
    let mut spans: Vec<(usize, usize)> = replacements.iter().map(|(a, b, _)| (*a, *b)).collect();
    spans.sort_unstable();
    for pair in spans.windows(2) {
        let (start_a, end_a) = pair[0];
        let (start_b, _) = pair[1];
        if start_b < end_a.max(start_a) {
            return Err(EditError::Refused(Refusal::new(
                RefusalKind::MultiRun,
                "the selected ranges overlap",
            )));
        }
    }
    Ok(())
}

/// Rewrites one run of text on one page, optionally recolouring, resizing or
/// moving it in the same pass.
///
/// # Errors
///
/// Same as [`edit_text`].
pub fn edit_text_with_style(
    document: &PdfDocument<'_>,
    pdf_path: &Path,
    target: RunTarget,
    new_text: &str,
    style: EditStyle,
) -> Result<EditOutcome, EditError> {
    let mut doc = Document::load(pdf_path).map_err(|e| EditError::Pdf(e.to_string()))?;
    let page_id = page_object_id(&doc, target.page_index)?;
    let content = doc.get_page_content(page_id);
    let mut replacements = Vec::new();
    let mut moves: Vec<Move> = Vec::new();
    let mut expected: Vec<ExpectedMove> = Vec::new();
    let report = edit_on_doc(
        document,
        &mut doc,
        target,
        new_text,
        style,
        false,
        &mut replacements,
        &mut moves,
        &mut expected,
        &[],
        &[],
        &mut Vec::new(),
    )?;
    if replacements.is_empty() {
        // Nothing was rewritten, so the file is handed back exactly as it came in.
        let bytes = std::fs::read(pdf_path).map_err(|e| EditError::Pdf(e.to_string()))?;
        return Ok(EditOutcome { bytes, report });
    }
    let bytes = commit(&mut doc, page_id, &content, replacements, &moves, &expected, 0)?;
    Ok(EditOutcome { bytes, report })
}

/// Rewrites several runs of one page in a single pass.
///
/// Every range is resolved against the page as it is now, so the character
/// indices all refer to the same text. If any range is refused, nothing is
/// written and the refusal names that range. On success the file is written once
/// and every range's report is returned in order.
///
/// # Errors
///
/// Returns [`EditError::PageOutOfRange`] for a bad page index,
/// [`EditError::Refused`] when any range is refused (nothing is written), and
/// [`EditError::Pdf`] or [`EditError::Pdfium`] when the document cannot be read.
pub fn edit_ranges_with_style(
    document: &PdfDocument<'_>,
    pdf_path: &Path,
    page_index: usize,
    edits: &[(RunTarget, String)],
    style: EditStyle,
) -> Result<(Vec<u8>, Vec<EditReport>), EditError> {
    if edits.is_empty() {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::EmptyText,
            "there is nothing to edit",
        )));
    }
    for (target, _) in edits {
        if target.page_index != page_index {
            return Err(EditError::Refused(Refusal::new(
                RefusalKind::UnsupportedLayout,
                "the ranges span more than one page",
            )));
        }
    }
    let mut doc = Document::load(pdf_path).map_err(|e| EditError::Pdf(e.to_string()))?;
    let page_id = page_object_id(&doc, page_index)?;
    let content = doc.get_page_content(page_id);
    let mut replacements = Vec::new();
    let mut moves: Vec<Move> = Vec::new();
    let mut expected: Vec<ExpectedMove> = Vec::new();
    let mut reports = Vec::new();
    for (index, (target, new_text)) in edits.iter().enumerate() {
        let report = edit_on_doc(
            document,
            &mut doc,
            *target,
            new_text,
            style,
            false,
            &mut replacements,
            &mut moves,
            &mut expected,
            &[],
            &[],
            &mut Vec::new(),
        )
        .map_err(|err| with_range(index, err))?;
        reports.push(report);
    }
    check_overlaps(&replacements)?;
    if replacements.is_empty() {
        // Every range was already the text it asked for, so nothing was rewritten.
        let bytes = std::fs::read(pdf_path).map_err(|e| EditError::Pdf(e.to_string()))?;
        return Ok((bytes, reports));
    }
    let bytes = commit(&mut doc, page_id, &content, replacements, &moves, &expected, 0)?;
    Ok((bytes, reports))
}

/// One line the engine wrote below a run, and where it landed.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AddedLine {
    /// The words written on the line.
    pub text: String,
    /// Font resource the line was drawn with: the run's own, or the bundled face.
    pub font: String,
    /// Every font resource the line draws from, in drawing order. A line that takes
    /// words from two runs has two, and each is drawn with its own resource and codes.
    pub fonts: Vec<String>,
    /// Size in points, as the run's own text space gives it.
    pub font_size: f32,
    /// Baseline in unrotated page space, y.
    pub baseline: f32,
    /// Ink box in unrotated page space `[x0, y0, x1, y1]`.
    pub rect: [f32; 4],
    /// True when the page font could not draw the line and the bundled face was used.
    pub used_fallback: bool,
    /// The first character the page font could not draw, when it could not draw the line.
    pub missing_char: Option<char>,
}

/// What a wrap that wrote extra lines did.
pub struct LineWrapOutcome {
    /// The complete rewritten PDF.
    pub bytes: Vec<u8>,
    /// What the rewrite of the run itself did.
    pub report: EditReport,
    /// The lines written below it, top first.
    pub added: Vec<AddedLine>,
}

/// Rewrites one run into the first of `lines`, and writes every following line as its
/// own text object below it.
///
/// This is the engine half of a box that wraps inside its own width. The run keeps the
/// first line's words; each further line is written at the box's left edge, one page line
/// pitch below the last, in the run's own font resource and glyph codes, as
/// `q BT /F# size Tf 1 0 0 1 x y Tm <codes> Tj ET Q` right after the run's own block.
///
/// Nothing else on the page moves. A line that would land on text already there, run past
/// the edge of the sheet or fall off the bottom is refused, and a refusal writes nothing
/// at all: the file comes back byte-identical.
///
/// # Errors
///
/// Returns [`EditError::PageOutOfRange`] for a bad page index, [`EditError::Refused`] when
/// the run cannot be rewritten or a line has nowhere to go, and [`EditError::Pdf`] or
/// [`EditError::Pdfium`] when the document cannot be read.
pub fn wrap_run_into_lines(
    document: &PdfDocument<'_>,
    pdf_path: &Path,
    target: RunTarget,
    lines: &[String],
) -> Result<LineWrapOutcome, EditError> {
    wrap_run_into_lines_from(document, pdf_path, target, lines, &[])
}

/// Rewrites one run into the first of `lines`, with every following line assembled from
/// the page characters `sources` names for it.
///
/// `sources[i]` lists the page character ranges that draw `lines[i + 1]`, in reading
/// order. A line whose words come from more than one run is drawn as one text object per
/// run, each with that run's own font resource and glyph codes. An empty entry means the
/// line is the run's own tail.
///
/// # Errors
///
/// Same as [`wrap_run_into_lines`], and [`RefusalKind::MultiRun`] when a range cannot be
/// traced to the run that draws it.
pub fn wrap_run_into_lines_from(
    document: &PdfDocument<'_>,
    pdf_path: &Path,
    target: RunTarget,
    lines: &[String],
    sources: &[Vec<(usize, usize)>],
) -> Result<LineWrapOutcome, EditError> {
    if lines.is_empty() || lines[0].trim().is_empty() {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::EmptyText,
            "a wrap needs at least one line with words in it",
        )));
    }
    let mut doc = Document::load(pdf_path).map_err(|e| EditError::Pdf(e.to_string()))?;
    let page_id = page_object_id(&doc, target.page_index)?;
    let content = doc.get_page_content(page_id);
    let mut replacements = Vec::new();
    let mut moves: Vec<Move> = Vec::new();
    let mut expected: Vec<ExpectedMove> = Vec::new();
    let mut added: Vec<AddedLine> = Vec::new();
    let report = edit_on_doc(
        document,
        &mut doc,
        target,
        &lines[0],
        EditStyle::default(),
        false,
        &mut replacements,
        &mut moves,
        &mut expected,
        &lines[1..],
        sources,
        &mut added,
    )?;
    if replacements.is_empty() {
        let bytes = std::fs::read(pdf_path).map_err(|e| EditError::Pdf(e.to_string()))?;
        return Ok(LineWrapOutcome { bytes, report, added });
    }
    let count = added.len();
    let bytes = commit(&mut doc, page_id, &content, replacements, &moves, &expected, count)?;
    Ok(LineWrapOutcome { bytes, report, added })
}

/// What a nudge moved.
#[derive(Debug, Clone, serde::Serialize)]
pub struct NudgeReport {
    /// Page that was changed.
    pub page_index: usize,
    /// Text blocks that moved.
    pub blocks: usize,
    /// Runs of text inside them, so the caller can say how much went with the move.
    pub runs: usize,
    /// How far they moved, in page points. Positive y is up the page.
    pub dx: f32,
    pub dy: f32,
    /// Where the selection was before it moved.
    pub rect: [f32; 4],
}

/// Moves the text the ranges name, and nothing else, by `(dx, dy)` page points.
///
/// The unit that moves is the text block: one drawn object, which may hold several
/// runs - a bold term inside a sentence is the same block as the words around it. The
/// report says how many blocks and runs went, so the caller can tell him what the
/// selection picked up before he commits to it.
///
/// The move is the user's own, so it is also the expectation the conservation check
/// is given: the page did not ask for this move, he did, and the check still proves
/// the file carries exactly that delta and nothing else.
///
/// # Errors
///
/// Returns [`EditError::PageOutOfRange`] for a bad page index, [`EditError::Refused`]
/// when the text cannot be located or a block has no positioning operator to rewrite,
/// and [`EditError::Pdf`] / [`EditError::Pdfium`] when the document cannot be read.
pub fn nudge_text(
    document: &PdfDocument<'_>,
    pdf_path: &Path,
    page_index: usize,
    targets: &[RunTarget],
    dx: f32,
    dy: f32,
) -> Result<(Vec<u8>, NudgeReport), EditError> {
    if !dx.is_finite() || !dy.is_finite() {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::AlignmentFailed,
            "that move is not a number",
        )));
    }
    if targets.is_empty() {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::EmptyText,
            "nothing is selected to move",
        )));
    }
    if dx.abs() < 0.005 && dy.abs() < 0.005 {
        let bytes = std::fs::read(pdf_path).map_err(|e| EditError::Pdf(e.to_string()))?;
        return Ok((
            bytes,
            NudgeReport { page_index, blocks: 0, runs: 0, dx, dy, rect: [0.0; 4] },
        ));
    }
    let pages = document.pages();
    if page_index >= usize::from(pages.len()) {
        return Err(EditError::PageOutOfRange(page_index));
    }
    let page = pages
        .get(page_index as u16)
        .map_err(|e| EditError::Pdfium(e.to_string()))?;
    let pm = collect_chars(&page)?;
    let mut doc = Document::load(pdf_path).map_err(|e| EditError::Pdf(e.to_string()))?;
    let page_id = page_object_id(&doc, page_index)?;
    let content = doc.get_page_content(page_id);
    let blocks = parse_blocks(&content);

    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    let mut moves: Vec<Move> = Vec::new();
    let mut expected: Vec<ExpectedMove> = Vec::new();
    let mut taken: Vec<usize> = Vec::new();
    let mut rect = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    let mut runs = 0usize;
    for target in targets {
        if target.page_index != page_index {
            return Err(EditError::Refused(Refusal::new(
                RefusalKind::UnsupportedLayout,
                "the ranges span more than one page",
            )));
        }
        if target.start >= pm.chars.len() || target.end > pm.chars.len() {
            return Err(EditError::Refused(Refusal::new(
                RefusalKind::AlignmentFailed,
                "the selection is not on the page any more, so nothing was moved",
            )));
        }
        let geom = run_geometry(&pm, target.start, target.end);
        rect = [
            rect[0].min(geom.x0),
            rect[1].min(geom.y0),
            rect[2].max(geom.x1),
            rect[3].max(geom.y1),
        ];
        /* Every block drawn on the selection's line and across its width moves: a
           line can be several blocks, one per run, and moving half of them would
           leave the line broken. */
        for (index, block) in blocks.iter().enumerate() {
            if taken.contains(&index) || block.segments.is_empty() {
                continue;
            }
            let mut top = f32::MIN;
            let mut left = f32::MAX;
            for segment in &block.segments {
                let (x, baseline) = segment.device_at(0.0);
                top = top.max(baseline);
                left = left.min(x);
            }
            let on_line = (top - geom.baseline).abs() <= 1.5;
            let overlaps = left <= geom.x1 + 0.5 && left >= geom.x0 - 400.0;
            if !on_line || !overlaps {
                continue;
            }
            /* The unit that moves is the block, and a block is not always a line: on
               the exports his handouts come from a whole bulleted paragraph is one
               block with the lines stepped inside it. Moving one of its lines would
               take the paragraph, so the selection has to cover every line the block
               draws - otherwise he is told how many would come along. */
            let mut lowest = f32::MAX;
            let mut baselines: Vec<f32> = Vec::new();
            for segment in &block.segments {
                let (_, baseline) = segment.device_at(0.0);
                lowest = lowest.min(baseline);
                if !baselines.iter().any(|b| (b - baseline).abs() < 1.5) {
                    baselines.push(baseline);
                }
            }
            if baselines.len() > 1 && lowest < geom.y0 - 1.5 {
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::UnsupportedLayout,
                    format!(
                        "this text is drawn as one block of {} lines, so moving it would take all of them: select the whole block",
                        baselines.len()
                    ),
                )));
            }
            let Some((start, end, text, delta)) = shift_block_ops_xy(&content, block, dx, dy) else {
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::UnsupportedLayout,
                    "this text has no place of its own to move from, so it cannot be nudged",
                )));
            };
            replacements.push((start, end, text));
            moves.push(Move { start, end, delta, line: top, origin: MoveOrigin::User });
            expected.push(ExpectedMove { line: top, delta: [dx, dy], tol: 0.5, origin: MoveOrigin::User });
            runs += block.segments.len();
            taken.push(index);
        }
    }
    if replacements.is_empty() {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::AlignmentFailed,
            "the selection could not be found on the page, so nothing was moved",
        )));
    }
    /* The whole box has to land on the page. A held arrow would otherwise walk a line
       off the bottom in two-point steps, and the page's own edge would hide it. */
    let landed = [rect[0] + dx, rect[1] + dy, rect[2] + dx, rect[3] + dy];
    if landed[0] < -0.5 || landed[1] < -0.5 || landed[2] > pm.page_width + 0.5 {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::NoRoom,
            format!(
                "that would take the selection off the page, which is {:.0} by the page's own height",
                pm.page_width
            ),
        )));
    }
    let bytes = commit(&mut doc, page_id, &content, replacements, &moves, &expected, 0)?;
    /* The page's own answer against what was asked for: the text layer has to read the
       same, and every character is either where it was or moved by exactly the delta.
       A file that disagrees is not written at all - the caller only sees bytes when
       this holds. */
    verify_nudge(&bytes, &pm, dx, dy)?;
    Ok((
        bytes,
        NudgeReport {
            page_index,
            blocks: taken.len(),
            runs,
            dx,
            dy,
            rect: [rect[0], rect[1], rect[2], rect[3]],
        },
    ))
}

/// Compares the page's text layer before and after a nudge.
///
/// Every character has to read the same, and its box has to be either where it was or
/// moved by exactly the delta the user asked for. Anything else means the write did
/// more than the move - a dropped glyph, a shifted neighbour, a character PDFium could
/// not carry - and the file is refused rather than kept.
fn round2(value: f32) -> i64 {
    (value * 100.0).round() as i64
}

fn verify_nudge(bytes: &[u8], before: &PdfiumChars, dx: f32, dy: f32) -> Result<(), EditError> {
    let pdfium = crate::pdf::shared_pdfium().map_err(|e| EditError::Pdfium(e.to_string()))?;
    let document = pdfium
        .load_pdf_from_byte_vec(bytes.to_vec(), None)
        .map_err(|e| EditError::Pdfium(e.to_string()))?;
    let page = document
        .pages()
        .get(0)
        .map_err(|e| EditError::Pdfium(e.to_string()))?;
    let after = collect_chars(&page)?;
    /* Whitespace is the one thing a move may change: the text layer's spaces and line
       breaks are the reader's own, and a line that comes closer to the next one can
       lose the break between them without a letter moving. Every glyph, though, has to
       come back the same, in the same order, and be either where it was or moved by
       exactly the delta. */
    let glyphs = |chars: &PdfiumChars| -> Vec<((f32, f32, f32, f32, f32, f32, f32), char)> {
        chars
            .chars
            .iter()
            .copied()
            .zip(chars.kinds.iter().copied())
            .filter(|(_, kind)| !is_spaceish(*kind))
            .collect()
    };
    let now_glyphs = glyphs(&after);
    let was_glyphs = glyphs(before);
    if now_glyphs.len() != was_glyphs.len() {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::AlignmentFailed,
            format!(
                "the page came back with {} characters where it had {}: nothing was moved",
                now_glyphs.len(),
                was_glyphs.len()
            ),
        )));
    }
    /* Every glyph has to be accounted for, but not in the same order: a move can put a
       line closer to its neighbour and change the order the reader reports them in.
       So each glyph either sits exactly where one sat before, or exactly the delta away
       from where one sat. Anything left over is a glyph that moved by an amount nobody
       asked for, and the file is refused. */
    let key = |glyph: &((f32, f32, f32, f32, f32, f32, f32), char)| (glyph.1, round2(glyph.0 .0), round2(glyph.0 .1));
    let mut wanted: std::collections::BTreeMap<(char, i64, i64), usize> = std::collections::BTreeMap::new();
    for glyph in &was_glyphs {
        *wanted.entry(key(glyph)).or_default() += 1;
        *wanted
            .entry((glyph.1, round2(glyph.0 .0 + dx), round2(glyph.0 .1 + dy)))
            .or_default() += 1;
    }
    for glyph in &now_glyphs {
        let at = key(glyph);
        match wanted.get_mut(&at) {
            Some(count) if *count > 0 => *count -= 1,
            _ => {
                return Err(EditError::Refused(Refusal::new(
                    RefusalKind::AlignmentFailed,
                    format!(
                        "the character {:?} came back at {:.2},{:.2}, which is neither where it sat nor the move that was asked for, so nothing was moved",
                        glyph.1, glyph.0 .0, glyph.0 .1
                    ),
                )));
            }
        }
    }
    Ok(())
}

/// How a delete treats the space the text leaves behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeleteMode {
    /// The text goes and the space stays empty. Nothing below it moves, so the page
    /// keeps its shape. This is the default.
    Empty,
    /// The text goes and everything below it on the page moves up by the height of
    /// the line it occupied, closing the gap.
    CloseGap,
}

/// What a delete did.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DeleteReport {
    /// Page that was changed.
    pub page_index: usize,
    /// Text that was removed from the page.
    pub old_text: String,
    /// Box the text occupied, unrotated page space.
    pub rect: [f32; 4],
    /// Page rotation as quarter turns clockwise.
    pub rotation: u8,
    /// Always false now. It was true when a run that could not be cut out of the
    /// content stream was painted over with a rectangle in the page's own colour;
    /// that is gone, because the rectangle covered whatever the page drew under the
    /// run and stayed in the file. The field is kept so the report's shape does not
    /// change under a caller that reads it.
    pub covered: bool,
    /// How far the text below moved up, in points. `0.0` when the space stayed empty.
    pub shift: f32,
    /// How many text blocks below were moved.
    pub lines_shifted: usize,
    /// Why the run had to be painted over instead of cut out, in plain words.
    pub reason: Option<String>,
}

/// Removes runs of text from one page and leaves the space empty.
///
/// # Errors
///
/// Same as [`delete_ranges_mode`].
/// The page as it looks with one range of text removed, cropped to `tile`.
///
/// The editor has to show the page behind the line it is editing without that line's
/// own glyphs. A patch of sampled colour cannot do that on paper that is not one flat
/// colour, so the page itself is drawn again from a scratch copy that has the range
/// deleted, and only the strip the editor needs comes back.
pub fn render_without_range(
    pdf: &Path,
    page_index: usize,
    start: usize,
    end: usize,
    target_width_px: u32,
    tile: crate::pdf::TileRect,
) -> Result<crate::pdf::RenderedPage, EditError> {
    let document = crate::pdf::Document::open(pdf).map_err(|e| EditError::Pdf(e.to_string()))?;
    let (bytes, _) = delete_ranges(
        document.pdfium_document(),
        pdf,
        page_index,
        &[RunTarget { page_index, start, end }],
    )?;
    drop(document);

    let scratch = std::env::temp_dir().join(format!(
        "rn-suppressed-{}-{start}-{end}.pdf",
        std::process::id()
    ));
    if let Err(e) = std::fs::write(&scratch, &bytes) {
        return Err(EditError::Pdf(e.to_string()));
    }
    let rendered = crate::pdf::Document::open(&scratch)
        .map_err(|e| EditError::Pdf(e.to_string()))
        .and_then(|copy| {
            copy.render_page(page_index, target_width_px)
                .map_err(|e| EditError::Pdf(e.to_string()))
        });
    let _ = std::fs::remove_file(&scratch);
    rendered?
        .tile(tile)
        .ok_or(EditError::PageOutOfRange(page_index))
}

pub fn delete_ranges(
    document: &PdfDocument<'_>,
    pdf_path: &Path,
    page_index: usize,
    targets: &[RunTarget],
) -> Result<(Vec<u8>, Vec<DeleteReport>), EditError> {
    delete_ranges_mode(document, pdf_path, page_index, targets, DeleteMode::Empty)
}

/// Removes runs of text from one page.
///
/// The text leaves the content stream, so the glyphs are gone and the string no
/// longer extracts. What happens to the space it leaves behind is [`DeleteMode`]:
/// empty by default, or closed up by moving the text below.
///
/// Every range is resolved against the page as it is now, so the character indices
/// all refer to the same text, and the file is written once at the end. A range that
/// cannot be cut out of the stream is refused, and the page is left exactly as it was.
///
/// # Errors
///
/// Returns [`EditError::PageOutOfRange`] for a bad page index,
/// [`EditError::Refused`] when the ranges span more than one page or overlap, and
/// [`EditError::Pdf`] / [`EditError::Pdfium`] when the document cannot be read.
pub fn delete_ranges_mode(
    document: &PdfDocument<'_>,
    pdf_path: &Path,
    page_index: usize,
    targets: &[RunTarget],
    mode: DeleteMode,
) -> Result<(Vec<u8>, Vec<DeleteReport>), EditError> {
    if targets.is_empty() {
        return Err(EditError::Refused(Refusal::new(
            RefusalKind::EmptyText,
            "there is nothing to delete",
        )));
    }
    for target in targets {
        if target.page_index != page_index {
            return Err(EditError::Refused(Refusal::new(
                RefusalKind::UnsupportedLayout,
                "the ranges span more than one page",
            )));
        }
    }
    let pages = document.pages();
    if page_index >= usize::from(pages.len()) {
        return Err(EditError::PageOutOfRange(page_index));
    }
    let page = pages
        .get(page_index as u16)
        .map_err(|e| EditError::Pdfium(e.to_string()))?;
    let page_text = page_text_all(&page)?;
    let rotation = page_rotation(&page)?;
    let pm = collect_chars(&page)?;
    let chars: Vec<char> = page_text.chars().collect();

    let mut doc = Document::load(pdf_path).map_err(|e| EditError::Pdf(e.to_string()))?;
    let page_id = page_object_id(&doc, page_index)?;
    let content = doc.get_page_content(page_id);
    let blocks = parse_blocks(&content);

    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    let mut moves: Vec<Move> = Vec::new();
    let mut expected: Vec<ExpectedMove> = Vec::new();
    let mut reports: Vec<DeleteReport> = Vec::new();
    // Vertical bands of what was removed: bottom, top, baseline, size.
    let mut bands: Vec<(f32, f32, f32, f32)> = Vec::new();

    for (index, target) in targets.iter().enumerate() {
        let end = target.end.min(pm.chars.len());
        let start = target.start.min(end);
        let geom = if start < end {
            run_geometry(&pm, start, end)
        } else {
            Geometry {
                x0: 0.0,
                x1: 0.0,
                y0: 0.0,
                y1: 0.0,
                baseline: 0.0,
                available: 0.0,
                bounded: false,
            }
        };
        let old_text: String = chars
            .get(target.start..target.end.min(chars.len()))
            .map(|s| s.iter().collect())
            .unwrap_or_default();
        let rect = [geom.x0, geom.y0, geom.x1, geom.y1];
        let size = if start < pm.chars.len() { pm.chars[start].2 } else { 12.0 };
        match edit_on_doc(
            document,
            &mut doc,
            *target,
            "",
            EditStyle::default(),
            true,
            &mut replacements,
            &mut moves,
            &mut expected,
            &[],
            &[],
            &mut Vec::new(),
        ) {
            Ok(report) => {
                bands.push((geom.y0, geom.y1, geom.baseline, size));
                reports.push(DeleteReport {
                    page_index,
                    old_text: if report.old_text.is_empty() { old_text } else { report.old_text },
                    rect,
                    rotation,
                    covered: false,
                    shift: 0.0,
                    lines_shifted: 0,
                    reason: None,
                });
            }
            Err(EditError::Refused(refusal)) => {
                /* A delete that cannot find its glyphs used to paint the run over
                   with a rectangle filled in the page's own colour. That cannot be
                   made safe: the rectangle covers whatever the page draws under the
                   run - a rule, a border, a gradient, a picture - and it is written
                   into the page for good, so the damage outlives the session that
                   made it. A delete that cannot locate its run is refused instead. */
                return Err(with_range(index, EditError::Refused(refusal)));
            }
            Err(other) => return Err(with_range(index, other)),
        }
    }

    if mode == DeleteMode::CloseGap && !bands.is_empty() {
        let band_bottom = bands.iter().map(|b| b.0).fold(f32::MAX, f32::min);
        let band_top = bands.iter().map(|b| b.1).fold(f32::MIN, f32::max);
        let mut trial_replacements: Vec<(usize, usize, String)> = Vec::new();
        let mut trial_moves: Vec<Move> = Vec::new();
        let mut trial_expected: Vec<ExpectedMove> = Vec::new();
        let (shift, moved, moving) = shift_below(
            &pm,
            &blocks,
            &content,
            &bands,
            &mut trial_replacements,
            &mut trial_moves,
            &mut trial_expected,
        );
        /* Where each moved line will land, from the characters themselves: PDFium's own
           ink box per glyph, moved up by the shift and given the air a reader needs. A
           line that lands on paint is a line drawn through a border, a bar or a
           picture, so the close is refused. A line that only passes over paint on its
           way up lands in clear space and is fine: closing a gap is moving text into
           the room a line left, and that room is empty by definition. */
        let mut landed_on_paint = false;
        let mut left_its_frame = false;
        for (baseline, size, dy) in &moving {
            let tol = (0.5 * size).max(0.5);
            let mut low = f32::MAX;
            let mut high = f32::MIN;
            for c in &pm.chars {
                if (c.1 - *baseline).abs() <= tol {
                    low = low.min(c.5);
                    high = high.max(c.6);
                }
            }
            if low > high {
                continue;
            }
            let margin = comfortable_margin(*size);
            let framed = painted_in(&content, low - margin, high + margin);
            let lands = painted_in(&content, low + dy - margin, high + dy + margin);
            if lands {
                landed_on_paint = true;
                break;
            }
            /* A line that sat inside something drawn - the footer's own bar, a panel
               behind a paragraph - and comes up into clear space has been dragged out of
               its frame: the drawing stays and the text does not. That reads as damage
               even though no ink overlaps, so it is refused the same way. */
            if framed {
                left_its_frame = true;
                break;
            }
        }
        let blocked = painted_in(&content, band_bottom, band_top) || landed_on_paint || left_its_frame;
        if blocked {
            // Moving the text would put it over a drawn bar, box or rule that stays put,
            // so the text is removed and the space is left empty instead.
            for report in &mut reports {
                report.reason = Some(
                    "the gap could not be closed because something drawn on the page sits below this line; the words were removed and the space left empty, so nothing moved onto the drawing"
                        .to_string(),
                );
            }
        } else {
            replacements.append(&mut trial_replacements);
            moves.append(&mut trial_moves);
            expected.append(&mut trial_expected);
            for report in &mut reports {
                report.shift = shift;
                report.lines_shifted = moved;
            }
        }
    }

    check_overlaps(&replacements)?;
    let bytes = commit(&mut doc, page_id, &content, replacements, &moves, &expected, 0)?;
    Ok((bytes, reports))
}

/// The air a moved line needs between its glyphs and anything drawn, before the close is
/// called safe: a quarter of the line's own type size, never less than one point.
///
/// A quarter of the size is roughly the gap a reader sees between a descender and the
/// rule under it on a printed page, so a line landing tighter than that reads as drawn
/// through the border even when no ink technically overlaps. It is also small enough
/// that a line landing in genuinely empty space - the room a bullet just left, say - is
/// not refused for being near nothing.
fn comfortable_margin(size: f32) -> f32 {
    (size * 0.25).max(1.0)
}

/// True when the page paints something that is not text inside a band of the sheet.
///
/// Closing a gap moves the text below up into the space the deleted line occupied, so the
/// only paint that matters is paint inside that space. A footer three hundred points
/// below the paragraph is not in the way, and neither is the background a slide is drawn
/// on: refusing on anything painted below the line meant a page with any footer at all
/// could never close a gap, which is the state every one of his slides was in.
///
/// Paint that arrives before the page's first text is the background the text is drawn on
/// top of. Paint after the text is something the text would be moved into, and that is
/// what refuses.
fn painted_in(content: &[u8], y_low: f32, y_high: f32) -> bool {
    let mut ctm = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut stack: Vec<[f32; 6]> = Vec::new();
    let mut ops: Vec<Token> = Vec::new();
    let mut path: Vec<(f32, f32)> = Vec::new();
    let mut inside = false;
    /* Only paint that comes after the page's first text counts: a background is drawn
       before the text and the text sits on top of it, so text moving over it changes
       nothing a reader can see. */
    let mut after_text = false;
    let at = |m: [f32; 6], x: f32, y: f32| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
    for tok in tokenize(content) {
        if tok.kind != TokKind::Operator {
            ops.push(tok);
            continue;
        }
        match tok.bytes.as_slice() {
            b"BT" => after_text = true,
            b"q" => stack.push(ctm),
            b"Q" => {
                if let Some(restored) = stack.pop() {
                    ctm = restored;
                }
            }
            b"cm" => {
                if ops.len() >= 6 {
                    let m = &ops[ops.len() - 6..];
                    let matrix = [
                        num(&m[0]).unwrap_or(1.0),
                        num(&m[1]).unwrap_or(0.0),
                        num(&m[2]).unwrap_or(0.0),
                        num(&m[3]).unwrap_or(1.0),
                        num(&m[4]).unwrap_or(0.0),
                        num(&m[5]).unwrap_or(0.0),
                    ];
                    ctm = mul(matrix, ctm);
                }
            }
            b"m" | b"l" => {
                if ops.len() >= 2 {
                    if let (Some(x), Some(y)) = (num(&ops[ops.len() - 2]), num(&ops[ops.len() - 1])) {
                        path.push(at(ctm, x, y));
                    }
                }
            }
            b"c" => {
                if ops.len() >= 6 {
                    for i in [0usize, 2, 4] {
                        if let (Some(x), Some(y)) = (num(&ops[ops.len() - 6 + i]), num(&ops[ops.len() - 5 + i])) {
                            path.push(at(ctm, x, y));
                        }
                    }
                }
            }
            b"v" | b"y" => {
                if ops.len() >= 4 {
                    for i in [0usize, 2] {
                        if let (Some(x), Some(y)) = (num(&ops[ops.len() - 4 + i]), num(&ops[ops.len() - 3 + i])) {
                            path.push(at(ctm, x, y));
                        }
                    }
                }
            }
            b"re" => {
                if ops.len() >= 4 {
                    let x = num(&ops[ops.len() - 4]).unwrap_or(0.0);
                    let y = num(&ops[ops.len() - 3]).unwrap_or(0.0);
                    let w = num(&ops[ops.len() - 2]).unwrap_or(0.0);
                    let h = num(&ops[ops.len() - 1]).unwrap_or(0.0);
                    for (dx, dy) in [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)] {
                        path.push(at(ctm, x + dx, y + dy));
                    }
                }
            }
            b"Do" => {
                for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                    path.push(at(ctm, x, y));
                }
                if after_text && reaches(&path, y_low, y_high) {
                    inside = true;
                }
                path.clear();
            }
            b"sh" => {
                if after_text {
                    inside = true;
                }
                path.clear();
            }
            b"f" | b"F" | b"f*" | b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*" => {
                if after_text && reaches(&path, y_low, y_high) {
                    inside = true;
                }
                path.clear();
            }
            b"n" => path.clear(),
            _ => {}
        }
        ops.clear();
    }
    inside
}

/// Whether a painted path has a point inside the band, with half a point of grace so a
/// rule drawn exactly on the boundary still counts.
fn reaches(path: &[(f32, f32)], y_low: f32, y_high: f32) -> bool {
    path.iter()
        .any(|p| p.1 > y_low - 0.5 && p.1 < y_high + 0.5)
}

/// The page's whole text, as the character sequence PDFium indexes.
///
/// `PdfPageText::all()` only keeps the characters inside a rect built from the
/// page's rotated size, while the character boxes are in the unrotated frame. On a
/// page with a non-zero `/Rotate` that silently drops everything outside the box,
/// so the text layer the editor sees is shorter than the page's own. Reading the
/// characters straight through keeps every one, in the order PDFium indexes them.
fn page_text_all(page: &pdfium_render::prelude::PdfPage<'_>) -> Result<String, EditError> {
    let text = page.text().map_err(|e| EditError::Pdfium(e.to_string()))?;
    let mut out = String::new();
    for c in text.chars().iter() {
        out.push(c.unicode_char().unwrap_or('\u{fffd}'));
    }
    Ok(out)
}

/// Page rotation as quarter turns clockwise.
fn page_rotation(page: &pdfium_render::prelude::PdfPage<'_>) -> Result<u8, EditError> {
    match page.rotation() {
        Ok(pdfium_render::prelude::PdfPageRenderRotation::Degrees90) => Ok(1),
        Ok(pdfium_render::prelude::PdfPageRenderRotation::Degrees180) => Ok(2),
        Ok(pdfium_render::prelude::PdfPageRenderRotation::Degrees270) => Ok(3),
        Ok(pdfium_render::prelude::PdfPageRenderRotation::None) => Ok(0),
        Err(e) => Err(EditError::Pdfium(e.to_string())),
    }
}

/// Distance from `baseline` down to the next baseline on the page, which is the
/// line pitch the page itself uses.
fn line_pitch(pm: &PdfiumChars, baseline: f32, size: f32) -> f32 {
    let tol = (0.5 * size).max(0.5);
    let mut next = f32::MIN;
    for c in &pm.chars {
        if c.1 < baseline - tol && c.1 > next {
            next = c.1;
        }
    }
    if next > f32::MIN {
        let pitch = baseline - next;
        if pitch > 0.0 && pitch <= 4.0 * size.max(1.0) {
            return pitch;
        }
    }
    (size * 1.2).max(1.0)
}

/// Moves every text block that sits entirely below the removed text up by `shift`.
///
/// The block's own positioning operator is rewritten, so the lines really move: the
/// glyphs stay the same and only their place on the page changes. Returns the shift
/// applied, how many blocks moved, and every line that will move as (baseline, size,
/// how far up it goes), which is what the caller checks for paint in the way.
fn shift_below(
    pm: &PdfiumChars,
    blocks: &[Block],
    content: &[u8],
    bands: &[(f32, f32, f32, f32)],
    replacements: &mut Vec<(usize, usize, String)>,
    moves: &mut Vec<Move>,
    expected: &mut Vec<ExpectedMove>,
) -> (f32, usize, Vec<(f32, f32, f32)>) {
    // One entry per deleted line, top of the page first: where that line sat, and
    // how far the next line down has to come up to close it.
    let mut lines: Vec<(f32, f32, f32)> = Vec::new();
    let mut baselines: Vec<(f32, f32, f32)> =
        bands.iter().map(|b| (b.2, b.3, b.0)).collect();
    baselines.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for (baseline, size, bottom) in baselines {
        let same = lines
            .last()
            .map(|prev: &(f32, f32, f32)| (prev.0 - baseline).abs() <= 0.5 * size.max(1.0))
            .unwrap_or(false);
        if same {
            if let Some(last) = lines.last_mut() {
                last.2 = last.2.min(bottom);
            }
        } else {
            lines.push((baseline, line_pitch(pm, baseline, size), bottom));
        }
    }
    if lines.is_empty() {
        return (0.0, 0, Vec::new());
    }
    let total: f32 = lines.iter().map(|l| l.1).sum();
    let mut moved = 0usize;
    let mut largest = 0.0f32;
    /* Every line that comes up, with the air it will need: the caller checks each of
       them against the page's own paint. */
    let mut moving: Vec<(f32, f32, f32)> = Vec::new();
    for block in blocks {
        if block.segments.is_empty() {
            continue;
        }
        let highest = block
            .segments
            .iter()
            .map(|s| s.device_at(0.0).1)
            .fold(f32::MIN, f32::max);
        // Everything below a deleted line comes up by that line's pitch, and by the
        // pitch of every other deleted line above it as well.
        let mut dy = 0.0f32;
        for (_, pitch, bottom) in &lines {
            if highest < *bottom - 0.1 {
                dy += pitch;
            }
        }
        if dy <= 0.0 {
            continue;
        }
        if let Some((start, end, text, delta)) = shift_block_ops(content, block, dy) {
            replacements.push((start, end, text));
            moves.push(Move { start, end, delta, line: highest, origin: MoveOrigin::Page });
            /* The page's own answer: this block sits below that many deleted lines,
               so it comes up by their step, measured before anything was written. */
            expected.push(ExpectedMove { line: highest, delta: [0.0, dy], tol: 0.5, origin: MoveOrigin::Page });
            moved += 1;
            largest = largest.max(dy);
            for segment in &block.segments {
                let (_, baseline) = segment.device_at(0.0);
                moving.push((baseline, segment.size, dy));
            }
        }
    }
    (largest, moved, moving)
}

/// Moves every text block that starts on the edited run's line, at or after the
/// point where its free space ran out, to the right by `overflow`.
///
/// This is what makes longer text possible at all: the words after it move over
/// to make room, exactly as they would in a word processor. Returns how many
/// blocks moved; zero means the run was the last thing on its line.
fn push_line_tail(
    pm: &PdfiumChars,
    blocks: &[Block],
    content: &[u8],
    geom: &Geometry,
    overflow: f32,
    replacements: &mut Vec<(usize, usize, String)>,
    moves: &mut Vec<Move>,
) -> usize {
    if overflow <= 0.0 {
        return 0;
    }
    let height = (geom.y1 - geom.y0).abs().max(1.0);
    let tol = (0.5 * height).max(0.5);
    let limit = geom.x0 + geom.available;
    let mut moved = 0usize;
    for block in blocks {
        let Some(first) = block.segments.first() else {
            continue;
        };
        let (bx, by) = first.device_at(0.0);
        if (by - geom.baseline).abs() > tol {
            continue;
        }
        if bx < limit - 0.5 {
            continue;
        }
        if let Some((start, end, text, delta)) = shift_block_ops_xy(content, block, overflow, 0.0) {
            replacements.push((start, end, text));
            moves.push(Move { start, end, delta, line: by, origin: MoveOrigin::Page });
            moved += 1;
        }
    }
    let _ = pm;
    moved
}

/// Rewrites a block's first positioning operator so the block sits `dy` points
/// higher. Returns the byte span to replace, the replacement text, and the move
/// written there in text space.
fn shift_block_ops(content: &[u8], block: &Block, dy: f32) -> Option<(usize, usize, String, [f32; 2])> {
    shift_block_ops_xy(content, block, 0.0, dy)
}

/// Rewrites a block's first positioning operator so the block moves by `dx` and
/// `dy` page points. A move measured on the page is divided by whatever the
/// surrounding transform does along that axis, because the operator works in the
/// block's own text space.
fn shift_block_ops_xy(
    content: &[u8],
    block: &Block,
    dx: f32,
    dy: f32,
) -> Option<(usize, usize, String, [f32; 2])> {
    let slice = content.get(block.start..block.end)?;
    let first = block.segments.first();
    /* `Tm` sets the text matrix outright, so the number written there reaches the
       page multiplied by the CTM alone. Dividing the move by the whole device scale
       also divides it by the text matrix's own scale, which the number written into
       `Tm` does not touch: on a title set through a small text-matrix scale that
       threw the neighbour a multiple of the distance asked for. `Td` is different -
       it offsets the line matrix in text space, so the line matrix's scale and the
       CTM both apply, which is the device scale. */
    let ctm = first.map(|s| s.ctm).unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let tm_x = if ctm[0].abs() < 0.01 { 1.0 } else { ctm[0] };
    let tm_y = if ctm[3].abs() < 0.01 { 1.0 } else { ctm[3] };
    let td_x = first.map(|s| s.device_x_scale()).unwrap_or(1.0);
    let td_y = first.map(|s| s.device_y_scale()).unwrap_or(1.0);
    let (tm_dx, tm_dy) = (dx / tm_x, dy / tm_y);
    let (td_dx, td_dy) = (dx / td_x, dy / td_y);
    let tokens = tokenize(slice);
    let mut args: Vec<&Token> = Vec::new();
    for tok in &tokens {
        if tok.kind != TokKind::Operator {
            args.push(tok);
            continue;
        }
        match tok.bytes.as_slice() {
            b"Tm" if args.len() >= 6 => {
                let m = &args[args.len() - 6..];
                let e = num(m[4])?;
                let f = num(m[5])?;
                // The numbers are written to four decimals, so the move the page
                // will see is the rounded difference, not the exact request.
                let ex = round4(e + tm_dx);
                let ey = round4(f + tm_dy);
                return Some((
                    m[4].start + block.start,
                    m[5].end + block.start,
                    format!("{:.4} {:.4}", ex, ey),
                    [dx, dy],
                ));
            }
            b"Td" | b"TD" if args.len() >= 2 => {
                let a = &args[args.len() - 2..];
                let tx = num(a[0])?;
                let ty = num(a[1])?;
                let tx = round4(tx + td_dx);
                let ty = round4(ty + td_dy);
                return Some((
                    a[0].start + block.start,
                    a[1].end + block.start,
                    format!("{:.4} {:.4}", tx, ty),
                    [dx, dy],
                ));
            }
            _ => args.clear(),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compares [`measure_run`] against what PDFium itself reports for the same
    /// run, on a real file named by `RN_CHECK_PDF`.
    ///
    /// Ignored by default because it needs a PDF and the PDFium library. The
    /// tolerance is 1.5 points: PDFium's per-character boxes exclude the advance
    /// of a trailing space and carry their own rounding, while `measure_run` sums
    /// the font's own widths, so the two cannot agree to the last hundredth. A
    /// disagreement larger than that is a real difference in what the page will
    /// draw, not rounding.
    #[test]
    #[ignore]
    fn measure_run_agrees_with_pdfium_on_a_real_file() {
        let Ok(path) = std::env::var("RN_CHECK_PDF") else {
            return;
        };
        let pdfium = crate::pdf::shared_pdfium().expect("pdfium");
        let bytes = std::fs::read(&path).expect("read");
        let document = pdfium
            .load_pdf_from_byte_vec(bytes.clone(), None)
            .expect("open");
        let page = document.pages().get(0).expect("page 1");
        let chars = collect_chars(&page).expect("chars");

        let doc = lopdf::Document::load(&path).expect("lopdf");
        let page_id = *doc.get_pages().get(&1).expect("page id");
        let content = doc.get_page_content(page_id);
        let mut fonts: BTreeMap<String, FontInfo> = BTreeMap::new();
        if let Ok(page_dict) = doc.get_object(page_id).and_then(|o| o.as_dict()) {
            if let Ok(Object::Dictionary(res)) = page_dict.get(b"Resources").map(|o| resolve(&doc, o))
            {
                if let Ok(Object::Dictionary(font_dict)) =
                    res.get(b"Font").map(|o| resolve(&doc, o))
                {
                    for (name, value) in font_dict.iter() {
                        if let Object::Dictionary(d) = resolve(&doc, value) {
                            let key = String::from_utf8_lossy(name).into_owned();
                            let info = load_font(&doc, &key, d);
                            fonts.insert(key, info);
                        }
                    }
                }
            }
        }
        let two_byte: BTreeSet<String> = fonts
            .iter()
            .filter(|(_, info)| info.two_byte)
            .map(|(name, _)| name.clone())
            .collect();
        let blocks = parse_blocks_with(&content, &two_byte);

        /* Every run on the page with at least two codes: one code says nothing
           about how a run accumulates, and the first run on a page is the one
           most likely to be the easy case. */
        let mut worst = 0.0f32;
        let mut worst_note = String::from("no run compared");
        let mut compared = 0usize;
        for block in &blocks {
            for seg in &block.segments {
                let Some(font) = fonts.get(&seg.font) else { continue };
                let codes = seg.codes();
                if codes.len() < 2 {
                    continue;
                }
                let Ok(ours) = measure_run(font, &seg.items, 0, codes.len(), seg) else {
                    continue;
                };
                let start = seg.device_at(0.0);
                let mut first = None;
                let mut last = None;
                /* Exactly as many characters as the run has codes: a window
                   sized by our own width would decide the answer before the
                   comparison started. */
                let mut seen = 0usize;
                for (index, c) in chars.chars.iter().enumerate() {
                    if is_spaceish(chars.kinds[index]) {
                        continue;
                    }
                    if (c.1 - start.1).abs() > 2.0 || c.0 < start.0 - 1.0 {
                        continue;
                    }
                    if first.is_none() {
                        first = Some(c.0);
                    }
                    last = Some(c.3);
                    seen += 1;
                    if seen == codes.len() {
                        break;
                    }
                }
                let (Some(first), Some(last)) = (first, last) else {
                    continue;
                };
                let theirs = last - first;
                let difference = (ours - theirs).abs();
                compared += 1;
                if difference > worst {
                    worst = difference;
                    worst_note = format!(
                        "{:.2} pt vs {:.2} pt over {} codes of {} at x {:.1}",
                        ours, theirs, codes.len(), font.base, start.0
                    );
                }
            }
        }
        println!("compared {compared} runs, worst difference {worst:.2} pt: {worst_note}");
        assert!(compared > 0, "no runs could be compared on page 1");
        assert!(worst <= 1.5, "worst difference {worst:.2} pt: {worst_note}");
    }

    #[test]
    fn to_unicode_reads_a_bfrange_array() {
        // The form most generators emit: a run of codes mapped to a list of
        // characters, in order. Reading it as a simple run maps every code in the
        // range to the first character, and the text layer then disagrees with the
        // page, which is what blocked a whole deck.
        let data = b"begincmap 2 beginbfrange <01> <03> [<0041> <0042> <0043>] <10> <12> <0058> endbfrange endcmap";
        let (map, _multi) = parse_to_unicode(data);
        assert_eq!(map.get(&0x01), Some(&'A'));
        assert_eq!(map.get(&0x02), Some(&'B'));
        assert_eq!(map.get(&0x03), Some(&'C'));
        assert_eq!(map.get(&0x10), Some(&'X'));
        assert_eq!(map.get(&0x11), Some(&'Y'));
        assert_eq!(map.get(&0x12), Some(&'Z'));
    }

    #[test]
    fn to_unicode_keeps_the_first_character_of_a_ligature_and_marks_the_code() {
        let data = b"beginbfchar <01> <00660069> endbfchar";
        let (map, multi) = parse_to_unicode(data);
        assert_eq!(map.get(&0x01), Some(&'f'), "the text layer still reads the first character");
        assert!(multi.contains(&0x01), "the code is marked so no edit draws it for that character");
    }

    /// A three-character ligature is six bytes of UTF-16. Read as one number it
    /// overflows a u32, the entry is dropped, and the code never reaches the set that
    /// stops an edit from drawing it for the ligature's first letter. Two-character
    /// ligatures fitted in a u32, which is why only the three-character ones broke.
    #[test]
    fn to_unicode_keeps_a_three_character_ligature_and_marks_its_code() {
        let data = b"beginbfchar <03> <006600660069> <04> <00660069> endbfchar";
        let (map, multi) = parse_to_unicode(data);
        assert_eq!(
            map.get(&0x03),
            Some(&'f'),
            "the ffi entry was dropped, so its code can be drawn for a plain f"
        );
        assert!(multi.contains(&0x03), "a three-character ligature must be marked multi");
        assert_eq!(map.get(&0x04), Some(&'f'));
        assert!(multi.contains(&0x04), "a two-character ligature must be marked multi");
        /* A surrogate pair is two units and one character, so it is not a ligature. */
        let (emoji, several) = parse_to_unicode(b"beginbfchar <05> <D83DDE00> endbfchar");
        assert_eq!(emoji.get(&0x05), Some(&'\u{1f600}'));
        assert!(!several.contains(&0x05), "an emoji was marked as a multi-character entry");
    }

    #[test]
    fn tokenizer_reads_hex_and_numbers() {
        let toks = tokenize(b"BT 1 0 0 1 10 20 Tm <0041> Tj ET");
        assert_eq!(toks.iter().filter(|t| t.kind == TokKind::HexString).count(), 1);
        // One code per byte: a two-byte font pairs these up when it builds the array.
        assert_eq!(hex_codes(b"41"), vec![0x41]);
        assert_eq!(hex_codes(b"0041"), vec![0x00, 0x41]);
    }

    #[test]
    fn blocks_carry_font_and_matrix() {
        let data = b"q BT /F3 12 Tf 54.5 768.589 Td [<02>6<03>]TJ ET Q";
        let blocks = parse_blocks(data);
        assert_eq!(blocks.len(), 1);
        let seg = &blocks[0].segments[0];
        assert_eq!(seg.font, "F3");
        assert_eq!(seg.size, 12.0);
        assert_eq!(seg.tm, [1.0, 0.0, 0.0, 1.0, 54.5, 768.589]);
        assert_eq!(seg.codes(), vec![2, 3]);
    }

    #[test]
    fn splice_replaces_only_the_selected_codes() {
        let items = vec![
            Item::Codes(vec![1, 2]),
            Item::Kern(-3.0),
            Item::Codes(vec![3, 4]),
        ];
        let out = splice(&items, 1, 3, &[9, 9]);
        let mut codes = Vec::new();
        for item in out {
            if let Item::Codes(c) = item {
                codes.extend(c);
            }
        }
        assert_eq!(codes, vec![1, 9, 9, 4]);
    }

    #[test]
    fn to_unicode_parses_bfchar() {
        let cmap = b"begincmap\n1 beginbfchar\n<0006> <0020>\nendbfchar\nendcmap\n";
        let (map, multi) = parse_to_unicode(cmap);
        assert_eq!(map.get(&6), Some(&' '));
        assert!(multi.is_empty(), "a one-character entry is not marked");
    }
}

#[cfg(test)]
mod conservation_tests {
    use super::*;

    fn span_of(content: &[u8], show: &str) -> (usize, usize) {
        let at = content
            .windows(show.len())
            .position(|w| w == show.as_bytes())
            .expect("show operator in the fixture");
        (at, at + show.len())
    }

    #[test]
    fn dropping_an_unselected_run_is_refused() {
        let old = b"BT /F1 12 Tf 1 0 0 1 10 20 Tm <0001> Tj ET";
        let new = b"BT /F1 12 Tf 1 0 0 1 10 20 Tm ET";
        assert!(verify_conservation(old, new, &[], &[], &[], &[], 0).is_err());


    }

    #[test]
    fn moving_an_unselected_run_is_refused() {
        let old = b"BT /F1 12 Tf 1 0 0 1 10 20 Tm <0001> Tj ET\nq BT /F1 12 Tf 1 0 0 1 10 30 Tm <0002> Tj ET Q";
        let new = b"BT /F1 12 Tf 1 0 0 1 10 20 Tm <0001> Tj ET\nq BT /F1 12 Tf 1 0 0 1 10 33 Tm <0002> Tj ET Q";
        let span = span_of(old, "<0001> Tj");
        assert!(verify_conservation(old, new, &[span], &[], &[], &[], 0).is_err());
    }

    #[test]
    fn replacing_the_selected_run_alone_is_allowed() {
        let old = b"BT /F1 12 Tf 1 0 0 1 10 20 Tm <0001> Tj ET\nq BT /F1 12 Tf 1 0 0 1 10 30 Tm <0002> Tj ET Q";
        let new = b"BT /F1 12 Tf 1 0 0 1 10 20 Tm [<0003> -120] TJ ET\nq BT /F1 12 Tf 1 0 0 1 10 30 Tm <0002> Tj ET Q";
        let span = span_of(old, "<0001> Tj");
        assert!(verify_conservation(old, new, &[span], &[], &[], &[], 0).is_ok());
    }

    #[test]
    fn an_unbalanced_save_state_is_refused() {
        let old = b"q BT /F1 12 Tf 1 0 0 1 10 20 Tm <0001> Tj ET Q";
        let new = b"q BT /F1 12 Tf 1 0 0 1 10 20 Tm <0001> Tj ET";
        assert!(verify_conservation(old, new, &[], &[], &[], &[], 0).is_err());
    }

    // A box that wraps into a new line draws that line as its own text object, which
    // is one more BT/ET pair than the page had. Declared, it passes; undeclared, it is
    // still the change nobody asked for and is refused.
    #[test]
    fn a_declared_new_text_block_passes_and_an_undeclared_one_is_refused() {
        let old = b"BT /F1 12 Tf 1 0 0 1 10 20 Tm <0001> Tj ET";
        let new = b"BT /F1 12 Tf 1 0 0 1 10 20 Tm <0001> Tj ET\nBT /F1 12 Tf 1 0 0 1 10 50 Tm <0001> Tj ET";
        assert!(
            verify_conservation(old, new, &[], &[], &[], &[], 0).is_err(),
            "a block nobody declared was let through"
        );
        assert!(
            verify_conservation(old, new, &[], &[], &[], &[], 1).is_ok(),
            "a declared block was refused"
        );
        // Declaring more than was added is not a way to smuggle a block in.
        assert!(
            verify_conservation(old, new, &[], &[], &[], &[], 2).is_err(),
            "declaring two blocks for one addition was let through"
        );
    }

    #[test]
    fn a_dropped_text_block_is_refused() {
        let old = b"BT /F1 12 Tf 1 0 0 1 10 20 Tm <0001> Tj ET\nBT /F1 12 Tf 1 0 0 1 10 40 Tm <0002> Tj ET";
        let new = b"BT /F1 12 Tf 1 0 0 1 10 20 Tm <0001> Tj ET";
        let span = span_of(old, "<0001> Tj");
        assert!(verify_conservation(old, new, &[span], &[], &[], &[], 0).is_err());
    }
}

#[cfg(test)]
mod width_tests {
    use super::*;

    /// A simple font with the given code widths, one byte per code.
    fn font_simple(widths: &[(u16, f32)]) -> FontInfo {
        FontInfo {
            base: "TestSans".to_string(),
            two_byte: false,
            to_unicode: widths
                .iter()
                .map(|(code, _)| (*code, char::from_u32(*code as u32).unwrap_or('\u{fffd}')))
                .collect(),
            widths: widths.iter().copied().collect(),
            missing_width: 0.0,
            program: None,
            identity_codes: false,
            codespace: Codespace::OneByte,
            encoding_only: false,
            multi_char_codes: BTreeSet::new(),
            has_differences: false,
            encoding_present: false,
            symbolic: true,
            first_char: 0,
            last_char: u16::MAX,
        }
    }

    /// A CID font: two-byte codes, /W for the listed codes and /DW behind them.
    fn font_cid(widths: &[(u16, f32)], dw: f32) -> FontInfo {
        FontInfo {
            base: "TestCID".to_string(),
            two_byte: true,
            to_unicode: BTreeMap::new(),
            widths: widths.iter().copied().collect(),
            missing_width: dw,
            program: None,
            identity_codes: false,
            codespace: Codespace::TwoByte,
            encoding_only: false,
            multi_char_codes: BTreeSet::new(),
            has_differences: false,
            encoding_present: false,
            symbolic: true,
            first_char: 0,
            last_char: u16::MAX,
        }
    }

    /// The text state of a run, with the identity matrix unless a test says
    /// otherwise. `tz` is Tz/100, the way the parser stores it.
    fn text_state(size: f32, tc: f32, tw: f32, tz: f32) -> Segment {
        Segment {
            font: "F1".to_string(),
            size,
            items: Vec::new(),
            start: 0,
            end: 0,
            tm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            positioned: true,
            ctm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            char_spacing: tc,
            word_spacing: tw,
            horizontal_scale: tz,
        }
    }

    fn items(codes: &[u16]) -> Vec<Item> {
        vec![Item::Codes(codes.to_vec())]
    }

    /// The compensation the write path adds when it replaces codes inside a TJ.
    ///
    /// A TJ carries kerning numbers between its codes, and the rewrite keeps the
    /// numbers outside the replaced range. A wider replacement would push everything
    /// after it to the right, so the write path adds one positive kern that holds the
    /// rest of the line where it was. A narrower one takes no kern at all: the text
    /// after it follows the shorter word, which is what keeps the word gap a gap. The
    /// negative number it used to write moved that text to the right instead, opening
    /// a hole the width of the letters that left the word; where the gap is a real
    /// space glyph, PDFium then stopped reading that glyph as a space and the page
    /// came back as "Rejothe" - a character gone with no refusal and no warning.
    #[test]
    fn a_wider_replacement_holds_the_tail_and_a_narrower_one_follows_it() {
        /* The run is A kern(-80) B kern(40) C, and B is what gets replaced. The
           replacement is built by the production path - `rewritten_items` is the
           function the write path calls - and then measured as a whole, so this holds
           the code to its promise rather than to an arithmetic of its own. */
        let before = vec![
            Item::Codes(vec![0x41]),
            Item::Kern(-80.0),
            Item::Codes(vec![0x42]),
            Item::Kern(40.0),
            Item::Codes(vec![0x43]),
        ];
        let mut seg = text_state(10.0, 0.0, 0.0, 1.0);
        seg.items = before.clone();
        let device = {
            let m = seg.device();
            (m[0] * m[0] + m[1] * m[1]).sqrt()
        };
        /* A replacement is a different code in the same font, so the codes that
           follow the edited one are what give it a different width: 0x45 is the same
           500 as the code it replaces, 0x44 is wider, 0x46 narrower. */
        let font = font_simple(&[
            (0x41, 600.0),
            (0x42, 500.0),
            (0x43, 700.0),
            (0x44, 700.0),
            (0x45, 500.0),
            (0x46, 400.0),
        ]);
        let whole = measure_run(&font, &before, 0, 3, &seg).expect("the run measures");
        for (code, sign) in [(0x45u16, 0i32), (0x44, 1), (0x46, -1)] {
            let new_codes = vec![code];
            let width_new = measure_run(&font, &[Item::Codes(new_codes.clone())], 0, 1, &seg)
                .expect("the replacement measures")
                / device;
            let (items, kern) = rewritten_items(&font, &seg, 1, 2, &new_codes, width_new)
                .expect("the run rewrites");
            let measured = measure_run(&font, &items, 0, 3, &seg).expect("the rewritten run measures");
            let moved = measured - whole;
            match sign {
                0 => {
                    assert!(kern.abs() < 0.01, "an unchanged width took a kern of {kern}");
                    assert!(moved.abs() < 1e-3, "an unchanged width moved the line by {moved} pt");
                }
                1 => {
                    assert!(kern > 0.0, "a wider replacement took a kern of {kern}");
                    assert!(moved.abs() < 1e-3, "a wider replacement moved the line by {moved} pt");
                }
                _ => {
                    /* No kern, and the line comes out shorter by exactly the width
                       that left the word and by nothing else. */
                    assert!(kern.abs() < 0.01, "a narrower replacement took a kern of {kern}");
                    let gone = (500.0 - 400.0) / 1000.0 * 10.0;
                    assert!(
                        (moved + gone).abs() < 1e-3,
                        "a narrower replacement moved the line by {moved} pt, not by -{gone} pt"
                    );
                }
            }
        }
    }

    // 1. The width of a known string, against a number worked out by hand.
    #[test]
    fn a_known_string_measures_the_widths_the_font_gives() {
        // A = 667/1000, V = 722/1000, at 12 pt:
        //   667 * 12 / 1000 = 8.004
        //   722 * 12 / 1000 = 8.664
        //   total            16.668 pt
        let font = font_simple(&[(0x41, 667.0), (0x56, 722.0)]);
        let run = items(&[0x41, 0x56]);
        let width = measure_run(&font, &run, 0, 2, &text_state(12.0, 0.0, 0.0, 1.0))
            .expect("both codes have widths");
        assert!((width - 16.668).abs() < 1e-3, "width was {width}");
        // An averaged width or a base-14 guess would not land on 16.668.
        assert!((width - 12.0).abs() > 1.0, "width was a guess: {width}");
    }

    // 2. Tz, the class of bug that put our units in the wrong space.
    #[test]
    fn horizontal_scaling_scales_the_whole_advance() {
        let font = font_simple(&[(0x41, 667.0), (0x56, 722.0)]);
        let run = items(&[0x41, 0x56]);
        let plain = measure_run(&font, &run, 0, 2, &text_state(12.0, 0.0, 0.0, 1.0)).unwrap();
        let half = measure_run(&font, &run, 0, 2, &text_state(12.0, 0.0, 0.0, 0.5)).unwrap();
        let double = measure_run(&font, &run, 0, 2, &text_state(12.0, 0.0, 0.0, 2.0)).unwrap();
        assert!((half - plain * 0.5).abs() < 1e-3, "half was {half}, plain {plain}");
        assert!((double - plain * 2.0).abs() < 1e-3, "double was {double}");
        assert!((half - plain).abs() > 1.0, "a 50% font measured the unscaled width");
        assert!((double - plain).abs() > 1.0, "a 200% font measured the unscaled width");
    }

    // 3. Tc on every code, Tw on the space code only.
    #[test]
    fn word_spacing_moves_only_the_space_and_char_spacing_moves_every_code() {
        // A = 600, space = 250, B = 600 at 10 pt:
        //   6.0 + 2.5 + 6.0 = 14.5 pt
        let font = font_simple(&[(0x41, 600.0), (0x20, 250.0), (0x42, 600.0)]);
        let run = items(&[0x41, 0x20, 0x42]);
        let plain = measure_run(&font, &run, 0, 3, &text_state(10.0, 0.0, 0.0, 1.0)).unwrap();
        let spaced = measure_run(&font, &run, 0, 3, &text_state(10.0, 0.0, 5.0, 1.0)).unwrap();
        let tracked = measure_run(&font, &run, 0, 3, &text_state(10.0, 2.0, 0.0, 1.0)).unwrap();
        assert!((plain - 14.5).abs() < 1e-3, "plain was {plain}");
        // Tw adds 5 pt once, on the space: not 15 for three codes, not 0.
        assert!((spaced - plain - 5.0).abs() < 1e-3, "Tw moved the width by {}", spaced - plain);
        // Tc adds 2 pt on each of the three codes.
        assert!((tracked - plain - 6.0).abs() < 1e-3, "Tc moved the width by {}", tracked - plain);
    }

    // 4. The TJ number, signed thousandths, subtracted from the advance.
    #[test]
    fn a_tj_adjustment_moves_the_width_by_its_thousandths() {
        // A and B are 600/1000 at 10 pt: 12.0 pt before any adjustment.
        let font = font_simple(&[(0x41, 600.0), (0x42, 600.0)]);
        let seg = text_state(10.0, 0.0, 0.0, 1.0);
        let plain = measure_run(&font, &items(&[0x41, 0x42]), 0, 2, &seg).unwrap();
        let loose = vec![Item::Codes(vec![0x41]), Item::Kern(-120.0), Item::Codes(vec![0x42])];
        let wide = measure_run(&font, &loose, 0, 2, &seg).unwrap();
        let tight = vec![Item::Codes(vec![0x41]), Item::Kern(120.0), Item::Codes(vec![0x42])];
        let narrow = measure_run(&font, &tight, 0, 2, &seg).unwrap();
        assert!((plain - 12.0).abs() < 1e-3, "plain was {plain}");
        // 120 thousandths of 10 pt is 1.2 pt, and the number is subtracted: a
        // negative one opens the gap, a positive one closes it.
        assert!((wide - plain - 1.2).abs() < 1e-3, "a -120 TJ moved the width by {}", wide - plain);
        assert!((plain - narrow - 1.2).abs() < 1e-3, "a +120 TJ moved the width by {}", narrow - plain);
        // Tz scales the adjustment with the advance it belongs to.
        let half = measure_run(&font, &loose, 0, 2, &text_state(10.0, 0.0, 0.0, 0.5)).unwrap();
        assert!((half - (plain + 1.2) * 0.5).abs() < 1e-3, "half was {half}");
    }

    // 5. A CID font takes its widths from /W and /DW, never from a substitute.
    #[test]
    fn a_cid_font_measures_from_w_and_dw_not_from_its_program() {
        let mut font = font_cid(&[(0x0010, 800.0)], 1000.0);
        font.program = Some(FALLBACK_SANS.to_vec());
        let seg = text_state(10.0, 0.0, 0.0, 1.0);
        let listed = measure_run(&font, &items(&[0x0010]), 0, 1, &seg).unwrap();
        assert!((listed - 8.0).abs() < 1e-3, "the /W width was {listed}");
        // A code the /W array leaves out falls to /DW: 1000/1000 at 10 pt.
        let defaulted = measure_run(&font, &items(&[0x0011]), 0, 1, &seg).unwrap();
        assert!((defaulted - 10.0).abs() < 1e-3, "the /DW width was {defaulted}");
        // The embedded program is a substitute face; the advance must be the same
        // with it removed, which it is not if any width came from the glyph.
        let bare = font_cid(&[(0x0010, 800.0)], 1000.0);
        let without = measure_run(&bare, &items(&[0x0010]), 0, 1, &seg).unwrap();
        assert!((without - listed).abs() < 1e-6, "the program changed the width: {listed} then {without}");
        // The two-byte default of 1000 did not stand in for the listed 800.
        assert!((listed - 10.0).abs() > 1.0, "the listed code measured the default: {listed}");
    }

    // Tw has no single-byte code 32 to land on in a two-byte font.
    #[test]
    fn a_two_byte_font_gets_no_word_spacing_on_code_32() {
        let font = font_cid(&[(0x0020, 500.0)], 1000.0);
        let run = items(&[0x0020]);
        let plain = measure_run(&font, &run, 0, 1, &text_state(10.0, 0.0, 0.0, 1.0)).unwrap();
        let spaced = measure_run(&font, &run, 0, 1, &text_state(10.0, 0.0, 5.0, 1.0)).unwrap();
        assert!((plain - 5.0).abs() < 1e-3, "plain was {plain}");
        assert!((spaced - plain).abs() < 1e-3, "Tw moved a two-byte code by {}", spaced - plain);
    }

    // A CMap with one-byte codes is refused rather than read as two-byte.
    #[test]
    fn a_cmap_says_whether_it_has_one_byte_codes() {
        let mixed = b"1 begincodespacerange <00> <80> <0000> <FFFF> endcodespacerange";
        assert_eq!(codespace_of(mixed), Codespace::Mixed);
        let two = b"1 begincodespacerange <0000> <FFFF> endcodespacerange";
        assert_eq!(codespace_of(two), Codespace::TwoByte);
        assert_eq!(codespace_of(b"begincmap endcmap"), Codespace::Unconfirmed);

        let mut font = font_cid(&[(0x0020, 500.0)], 1000.0);
        font.codespace = Codespace::Mixed;
        let err = measure_run(&font, &items(&[0x0020]), 0, 1, &text_state(10.0, 0.0, 0.0, 1.0))
            .expect_err("a mixed CMap cannot be measured");
        assert_eq!(err.kind, WidthRefusalKind::CodeBoundaries);
    }

    // 6. No width: refused, with the code named.
    #[test]
    fn a_code_with_no_width_is_refused_rather_than_guessed() {
        let font = font_simple(&[(0x41, 600.0)]);
        let err = measure_run(&font, &items(&[0x41, 0x42]), 0, 2, &text_state(10.0, 0.0, 0.0, 1.0))
            .expect_err("code 0x42 has no width");
        assert_eq!(err.kind, WidthRefusalKind::NoWidth);
        assert!(err.message.contains("66"), "message was {}", err.message);
    }

    // 6. No glyph: refused even though the width is known.
    #[test]
    fn a_code_with_no_glyph_is_refused_rather_than_guessed() {
        let mut font = font_simple(&[(0xFFFF, 500.0)]);
        font.program = Some(FALLBACK_SANS.to_vec());
        font.identity_codes = true;
        let err = measure_run(&font, &items(&[0xFFFF]), 0, 1, &text_state(10.0, 0.0, 0.0, 1.0))
            .expect_err("the program has no glyph there");
        assert_eq!(err.kind, WidthRefusalKind::NoGlyph);
        assert!(err.message.contains("65535"), "message was {}", err.message);
    }

    // The matrices carry text space to page points.
    #[test]
    fn the_matrices_carry_text_space_to_page_points() {
        let font = font_simple(&[(0x41, 600.0)]);
        let run = items(&[0x41]);
        let plain = measure_run(&font, &run, 0, 1, &text_state(10.0, 0.0, 0.0, 1.0)).unwrap();
        assert!((plain - 6.0).abs() < 1e-3, "plain was {plain}");

        let mut scaled = text_state(10.0, 0.0, 0.0, 1.0);
        scaled.ctm = [2.0, 0.0, 0.0, 2.0, 0.0, 0.0];
        let doubled = measure_run(&font, &run, 0, 1, &scaled).unwrap();
        assert!((doubled - plain * 2.0).abs() < 1e-3, "a doubled CTM measured {doubled}");

        let mut turned = text_state(10.0, 0.0, 0.0, 1.0);
        turned.tm = [0.0, 1.0, -1.0, 0.0, 100.0, 100.0];
        let rotated = measure_run(&font, &run, 0, 1, &turned).unwrap();
        assert!((rotated - plain).abs() < 1e-3, "a quarter turn measured {rotated}");

        let mut shifted = text_state(10.0, 0.0, 0.0, 1.0);
        shifted.tm = [1.0, 0.0, 0.0, 1.0, 54.5, 768.5];
        let moved = measure_run(&font, &run, 0, 1, &shifted).unwrap();
        assert!((moved - plain).abs() < 1e-3, "a translation measured {moved}");
    }

    // Every term at once, against a hand computation.
    #[test]
    fn every_term_at_once_lands_on_the_hand_computed_width() {
        // "A B" at 10 pt, A = 600, space = 250, B = 600, Tc = 2, Tw = 5,
        // Tz = 50, and a -120 TJ number before the space:
        //   A:      (0.600) * 10 + 2           = 8.00
        //   space:  (0.250 + 0.120) * 10 + 2 + 5 = 10.70
        //   B:      (0.600) * 10 + 2           = 8.00
        //   sum 26.70, times Tz 0.5            = 13.35 pt
        let font = font_simple(&[(0x41, 600.0), (0x20, 250.0), (0x42, 600.0)]);
        let run = vec![Item::Codes(vec![0x41]), Item::Kern(-120.0), Item::Codes(vec![0x20, 0x42])];
        let width = measure_run(&font, &run, 0, 3, &text_state(10.0, 2.0, 5.0, 0.5)).unwrap();
        assert!((width - 13.35).abs() < 1e-3, "width was {width}");
        // Scaling the advance alone would give 18.85: the spacing and the TJ
        // number have to be scaled with it.
        assert!((width - 18.85).abs() > 1.0, "the scaling covered only the advance");
    }

    // A substring of the run, measured from its own first code.
    #[test]
    fn a_substring_measures_from_its_own_first_code() {
        let font = font_simple(&[(0x41, 600.0), (0x56, 400.0)]);
        let run = items(&[0x41, 0x56]);
        let seg = text_state(10.0, 0.0, 0.0, 1.0);
        let whole = measure_substring(&font, &run, &seg, "AV", 0, 2).unwrap();
        let second = measure_substring(&font, &run, &seg, "AV", 1, 2).unwrap();
        assert!((whole - 10.0).abs() < 1e-3, "whole was {whole}");
        assert!((second - 4.0).abs() < 1e-3, "the second code was {second}");
    }

    // A range that cuts a character, or text that is not the run's, is refused.
    // --- Arabic: the pairing, not the string ------------------------------------

    fn pm_chars(cells: &[(f32, char, f32)]) -> PdfiumChars {
        PdfiumChars {
            chars: cells
                .iter()
                .map(|(x, _, size)| (*x, 500.0, *size, *x + 6.0, *x, 500.0 - *size, 500.0 + *size))
                .collect(),
            kinds: cells.iter().map(|(_, c, _)| *c).collect(),
            page_width: 600.0,
        }
    }

    fn stream_cells(cells: &[(char, u16)]) -> Vec<StreamChar> {
        cells
            .iter()
            .enumerate()
            .map(|(index, (ch, code))| StreamChar {
                ch: *ch,
                block: 0,
                segment: 0,
                code_index: index,
                code: *code,
            })
            .collect()
    }

    fn cells_positions(count: usize) -> Vec<(f32, f32)> {
        (0..count).map(|i| (100.0 + 6.0 * i as f32, 500.0)).collect()
    }

    /// The corpus case, from a real lecture handout, page 1.
    /// The content stream draws the word as shaped glyphs in visual order,
    /// `[<01>-4<0203>1<04>1<05>2<06>]TJ`, with ToUnicode 01=alef 02=ha 03=ta 04=waw
    /// 05=ra 06=shin, and the text layer reports the word in logical order.
    #[test]
    fn a_right_to_left_run_is_matched_by_place_not_by_string() {
        let stream = stream_cells(&[('ا', 1), ('ه', 2), ('ط', 3), ('و', 4), ('ر', 5), ('ش', 6)]);
        let positions = cells_positions(6);
        let pm = pm_chars(&[
            (130.0, 'ش', 10.0),
            (124.0, 'ر', 10.0),
            (118.0, 'و', 10.0),
            (112.0, 'ط', 10.0),
            (106.0, 'ه', 10.0),
            (100.0, 'ا', 10.0),
        ]);
        let pairing = locate_by_position(&stream, &positions, &pm, 0, 6, true)
            .expect("every selected character has a glyph at its own place");
        assert_eq!(
            pairing.glyph,
            vec![Some(5), Some(4), Some(3), Some(2), Some(1), Some(0)]
        );
        let pieces = [Piece { block: 0, segment: 0, code_start: 0, code_end: 6 }];
        assert!(pairing_covers(&pairing, &stream, &pieces, "شروطها"));
        // What the gate did before this change: two orders of one word, compared
        // character by character, which can only refuse.
        assert!(!agrees_with_placeholders("اهطورش", "شروطها"));
    }

    #[test]
    fn a_glyph_inside_the_span_that_nobody_selected_is_refused() {
        let mut stream = stream_cells(&[('ا', 1), ('ه', 2), ('ط', 3), ('و', 4), ('ر', 5), ('ش', 6)]);
        stream.push(StreamChar { ch: 'ز', block: 0, segment: 0, code_index: 6, code: 7 });
        let mut positions = cells_positions(6);
        positions.push((136.0, 500.0));
        let pm = pm_chars(&[
            (130.0, 'ش', 10.0),
            (124.0, 'ر', 10.0),
            (118.0, 'و', 10.0),
            (112.0, 'ط', 10.0),
            (106.0, 'ه', 10.0),
            (100.0, 'ا', 10.0),
        ]);
        let pairing = locate_by_position(&stream, &positions, &pm, 0, 6, true).expect("located");
        let pieces = [Piece { block: 0, segment: 0, code_start: 0, code_end: 7 }];
        assert!(!pairing_covers(&pairing, &stream, &pieces, "شروطها"));
    }

    #[test]
    fn a_space_glyph_inside_the_span_is_not_a_reason_to_refuse() {
        let stream = stream_cells(&[('a', 1), ('b', 2), (' ', 3), ('c', 4), ('d', 5)]);
        let positions = cells_positions(5);
        let pm = pm_chars(&[
            (100.0, 'a', 10.0),
            (106.0, 'b', 10.0),
            (112.0, ' ', 10.0),
            (118.0, 'c', 10.0),
            (124.0, 'd', 10.0),
        ]);
        let pairing = locate_by_position(&stream, &positions, &pm, 0, 5, true).expect("located");
        let pieces = [Piece { block: 0, segment: 0, code_start: 0, code_end: 5 }];
        assert!(pairing_covers(&pairing, &stream, &pieces, "ab cd"));
    }

    /// A tatweel the text layer reports and the content stream never draws has no
    /// glyph to pair with. It has no stroke of its own, so the run is still the run
    /// the user selected, and the pairing says that nothing is drawn at its place.
    ///
    /// The stream here has two glyphs, not three: the run draws the alef and the ta,
    /// and nothing where the tatweel sits. A drawn glyph the layer does not name is a
    /// different matter, and the span check is what catches it.
    #[test]
    fn a_tatweel_with_no_glyph_still_locates_its_run() {
        let stream = stream_cells(&[('ا', 1), ('ط', 3)]);
        let positions = vec![(100.0, 500.0), (112.0, 500.0)];
        let pm = pm_chars(&[(112.0, 'ط', 10.0), (106.0, 'ـ', 10.0), (100.0, 'ا', 10.0)]);
        let pairing = locate_by_position(&stream, &positions, &pm, 0, 3, true)
            .expect("the two drawn characters carry the run");
        assert_eq!(pairing.glyph, vec![Some(1), None, Some(0)]);
        let pieces = [Piece { block: 0, segment: 0, code_start: 0, code_end: 2 }];
        assert!(pairing_covers(&pairing, &stream, &pieces, "طـا"));
    }

    /// The allowance is the tatweel's alone: any other character the layer names and
    /// the stream does not draw still loses the run.
    #[test]
    fn a_character_that_is_not_a_tatweel_still_needs_its_glyph() {
        let stream = stream_cells(&[('ا', 1), ('ه', 2), ('ط', 3)]);
        let positions = cells_positions(3);
        let pm = pm_chars(&[(112.0, 'ط', 10.0), (106.0, 'ز', 10.0), (100.0, 'ا', 10.0)]);
        assert!(locate_by_position(&stream, &positions, &pm, 0, 3, true).is_none());
    }

    /// A right-to-left run grows towards the text on its right, and that text sits
    /// earlier in the stream. The free space has to count it.
    #[test]
    fn free_space_counts_the_text_to_the_right_whatever_order_it_is_drawn() {
        let pm = pm_chars(&[(120.0, 'a', 10.0), (100.0, 'ش', 10.0), (106.0, 'ر', 10.0)]);
        let geom = run_geometry(&pm, 1, 3);
        assert!((geom.available - 20.0).abs() < 0.01, "available was {}", geom.available);
    }

    /// The marked-content string is the word back to front, so the reader's own
    /// reordering hands it back the way it was typed. Checked against PDFium, pdftotext
    /// and pymupdf: all three return the word for these strings.
    #[test]
    fn the_actual_text_is_written_in_the_order_the_page_draws_it() {
        assert_eq!(actual_text_string("لا"), "<FEFF06270644>");
        assert_eq!(actual_text_string("بلا"), "<FEFF062706440628>");
        assert_eq!(actual_text_string("التئام"), "<FEFF064506270626062A06440627>");
    }

    /// A run whose `TJ` array spaces three groups of codes: two before the edit,
    /// two replaced, two after.
    fn tj_items() -> Vec<Item> {
        vec![
            Item::Codes(vec![1, 2]),
            Item::Kern(-50.0),
            Item::Codes(vec![3, 4]),
            Item::Kern(120.0),
            Item::Codes(vec![5, 6]),
        ]
    }

    #[test]
    fn the_adjustments_before_the_edit_are_kept_number_for_number() {
        let before = items_before(&tj_items(), 2);
        let kerns: Vec<f32> = before
            .iter()
            .filter_map(|i| if let Item::Kern(k) = i { Some(*k) } else { None })
            .collect();
        assert_eq!(kerns, vec![-50.0], "the adjustment before the selection must survive");
        let codes: Vec<u16> = before
            .iter()
            .filter_map(|i| if let Item::Codes(c) = i { Some(c.clone()) } else { None })
            .flatten()
            .collect();
        assert_eq!(codes, vec![1, 2], "the codes before the selection must survive");
    }

    #[test]
    fn the_adjustments_after_the_edit_are_kept_number_for_number() {
        let after = items_after(&tj_items(), 4);
        let kerns: Vec<f32> = after
            .iter()
            .filter_map(|i| if let Item::Kern(k) = i { Some(*k) } else { None })
            .collect();
        assert_eq!(kerns, vec![120.0], "the adjustment after the selection must survive");
        let codes: Vec<u16> = after
            .iter()
            .filter_map(|i| if let Item::Codes(c) = i { Some(c.clone()) } else { None })
            .flatten()
            .collect();
        assert_eq!(codes, vec![5, 6], "the codes after the selection must survive");
    }

    #[test]
    fn an_adjustment_inside_the_edit_goes_with_the_text_it_spaced() {
        // Codes 2..3 sit between the two adjustments, so neither is inside the
        // selection and both stay.
        assert_eq!(items_before(&tj_items(), 2).len(), 2);
        assert_eq!(items_after(&tj_items(), 4).len(), 2);
    }

    #[test]
    fn the_written_array_carries_the_adjustments_through() {
        let mut rebuilt = items_before(&tj_items(), 2);
        rebuilt.push(Item::Codes(vec![9, 9]));
        rebuilt.extend(items_after(&tj_items(), 4));
        let written = build_array(&rebuilt, false);
        assert!(written.contains("-50"), "the leading adjustment is gone: {written}");
        assert!(written.contains("120"), "the trailing adjustment is gone: {written}");
    }

    /// The boxes below are the ones PDFium reports on Colorectal W1 L1-L3 page 2 for
    /// الالتئام: the layer spells it with the ligature's two letters in one box, and the
    /// stream draws one glyph there. The run could not be located at all before this.
    #[test]
    fn a_ligature_the_layer_reports_as_two_letters_is_one_glyph() {
        // Drawn left to right: alef, the lam-alef glyph (decodes as lam), ta.
        let stream = stream_cells(&[('ا', 1), ('ل', 2), ('ت', 3)]);
        let positions = vec![(526.2, 500.0), (519.4, 500.0), (512.2, 500.0)];
        let pm = pm_chars(&[
            (526.2, 'ا', 11.0),
            (519.4, 'ا', 11.0),
            (519.4, 'ل', 11.0),
            (512.2, 'ت', 11.0),
        ]);
        let pairing = locate_by_position(&stream, &positions, &pm, 0, 4, true)
            .expect("the two letters in one box share the glyph drawn there");
        assert_eq!(pairing.glyph, vec![Some(0), Some(1), Some(1), Some(2)]);
        assert_eq!(pairing.shared, vec![false, false, true, false]);
        let pieces = [Piece { block: 0, segment: 0, code_start: 0, code_end: 3 }];
        assert!(pairing_covers(&pairing, &stream, &pieces, "االت"));
    }

    /// A selection that starts part way into the page must not index the pairing
    /// with the absolute character position. On a real handout the selection began
    /// at character 210 of a 254-character layer, so the shared-glyph branch asked
    /// a 44-entry vector for entry 253 and took the whole edit down with a panic.
    #[test]
    fn a_shared_glyph_is_found_from_a_selection_that_starts_late() {
        let mut cells: Vec<(char, u16)> = vec![('x', 0); 43];
        cells.push(('\u{0644}', 2));
        let stream = stream_cells(&cells);
        let mut positions = vec![(0.0, 0.0); 43];
        positions.push((100.0, 500.0));
        let mut layer: Vec<(f32, char, f32)> = vec![(0.0, ' ', 10.0); 252];
        layer.push((100.0, '\u{0644}', 11.0));
        layer.push((100.0, '\u{062A}', 11.0));
        let pm = pm_chars(&layer);
        let pairing = locate_by_position(&stream, &positions, &pm, 210, 254, true)
            .expect("the two letters in one box share the glyph drawn there");
        assert_eq!(pairing.glyph.len(), 44);
        assert_eq!(pairing.glyph[43], Some(43));
        assert_eq!(pairing.shared[43], true);
    }

    /// Two letters in one box is the only thing that may share a glyph.
    #[test]
    fn two_letters_in_separate_boxes_never_share_a_glyph() {
        let stream = stream_cells(&[('ا', 1), ('ل', 2)]);
        let positions = vec![(526.2, 500.0), (519.4, 500.0)];
        let pm = pm_chars(&[(526.2, 'ا', 11.0), (519.4, 'ل', 11.0)]);
        let pairing = locate_by_position(&stream, &positions, &pm, 0, 2, true).expect("located");
        assert_eq!(pairing.glyph, vec![Some(0), Some(1)]);
        assert_eq!(pairing.shared, vec![false, false]);
    }

    #[test]
    fn a_substring_off_the_code_boundaries_is_refused() {
        let font = font_simple(&[(0x41, 600.0), (0xE9, 500.0)]);
        let run = items(&[0x41, 0xE9]);
        let seg = text_state(10.0, 0.0, 0.0, 1.0);
        let cut = measure_substring(&font, &run, &seg, "Aé", 1, 2).expect_err("inside the é");
        assert_eq!(cut.kind, WidthRefusalKind::NotOnBoundary);
        let other = measure_substring(&font, &run, &seg, "Z", 0, 1).expect_err("not this run's text");
        assert_eq!(other.kind, WidthRefusalKind::NotOnBoundary);
    }
}
#[cfg(test)]
mod simple_font_face {
    use super::*;

    /// A simple font whose program carries only Unicode cmap subtables.
    ///
    /// That is the shape PowerPoint and Word write, and it is every face in the decks
    /// this app opens: ArialMT, TimesNewRomanPSMT, CourierNewPSMT, Century. Runs set in
    /// faces like these make up most of the text in such a deck, and every one of them
    /// was drawn with a bundled substitute face because the code was looked up in the
    /// program as if it were a glyph number.
    ///
    /// The code a character is written with comes from the file's own /ToUnicode. The
    /// glyph comes from the program, looked up by the character the code stands for.
    fn arial_like() -> FontInfo {
        let mut to_unicode = BTreeMap::new();
        to_unicode.insert(0x41u16, 'A');
        to_unicode.insert(0x42u16, 'B');
        to_unicode.insert(0x20u16, ' ');
        FontInfo {
            base: "ArialMT".to_string(),
            two_byte: false,
            to_unicode,
            widths: BTreeMap::new(),
            missing_width: 0.0,
            program: Some(FALLBACK_SANS.to_vec()),
            identity_codes: false,
            codespace: Codespace::OneByte,
            encoding_only: false,
            multi_char_codes: BTreeSet::new(),
            has_differences: false,
            encoding_present: false,
            symbolic: true,
            first_char: 0,
            last_char: u16::MAX,
        }
    }

    #[test]
    fn a_simple_font_draws_its_own_characters() {
        let info = arial_like();
        let (codes, missing) = info.plan("AB");
        assert!(missing.is_none(), "the font cannot draw {missing:?}");
        assert_eq!(codes, Some(vec![0x41u16, 0x42u16]));
    }

    #[test]
    fn a_character_the_program_has_no_glyph_for_still_falls_back() {
        let info = arial_like();
        let (codes, missing) = info.plan("A\u{4e2d}");
        assert_eq!(codes, None, "the program has no glyph for U+4E2D");
        assert_eq!(missing, Some('\u{4e2d}'));
    }
}

/// A page whose font is a subset with a Macintosh cmap and nothing else, which is
/// what LibreOffice and Word write and what every handout of ours carries.
#[cfg(test)]
mod mac_only_cmap {
    use super::*;

    /// The fixture: LiberationSerif cut down to one line, with its Unicode cmap
    /// replaced by a Macintosh one whose codes are the glyph numbers.
    const MAC_ONLY: &[u8] = include_bytes!("../../assets/LiberationSerif-MacOnly.ttf");

    /// What /ToUnicode says in such a file: code -> the character it draws.
    fn codes() -> Vec<(u16, char)> {
        vec![
            (1, ' '),
            (2, '.'),
            (3, 'R'),
            (4, 'a'),
            (5, 'b'),
            (6, 'c'),
            (7, 'd'),
            (8, 'e'),
            (9, 'f'),
            (10, 'h'),
            (11, 'i'),
            (12, 'j'),
            (13, 'l'),
            (14, 'm'),
            (15, 'n'),
            (16, 'o'),
            (17, 'r'),
            (18, 's'),
            (19, 't'),
            (20, 'u'),
            (21, 'w'),
        ]
    }

    fn font() -> FontInfo {
        FontInfo {
            base: "DAAAAA+LiberationSerif".to_string(),
            two_byte: false,
            to_unicode: codes().into_iter().collect(),
            widths: codes().into_iter().map(|(code, _)| (code, 500.0)).collect(),
            missing_width: 0.0,
            program: Some(MAC_ONLY.to_vec()),
            identity_codes: false,
            codespace: Codespace::OneByte,
            encoding_only: false,
            multi_char_codes: BTreeSet::new(),
            has_differences: false,
            encoding_present: false,
            symbolic: true,
            first_char: 0,
            last_char: u16::MAX,
        }
    }

    #[test]
    fn a_subset_with_only_a_macintosh_cmap_keeps_the_code_it_already_has() {
        let font = font();
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        /* The fixture must have no Unicode cmap, or this test proves nothing: it is
           that absence that made every character of every handout unencodable. */
        assert!(
            face.glyph_index('e').is_none(),
            "the fixture carries a Unicode cmap, so it is not the shape this test is about"
        );
        assert_eq!(font.code_for('e', &face), Some(8), "e is code 8 in this subset");
        assert_eq!(font.code_for('R', &face), Some(3), "R is code 3 in this subset");
        assert_eq!(font.code_for(' ', &face), Some(1), "the space is a real code here");
        assert_eq!(
            font.code_for('z', &face),
            None,
            "a character the subset does not carry has no code, and must not be guessed"
        );
    }

    /// A composite subset: Type0/Identity-H, the codes are CIDs, and the embedded
    /// program carries no Unicode cmap. `/CIDToGIDMap` is the evidence, not the cmap,
    /// so the font has to be read the way 0.1.54 read it. Asking the cmap first
    /// refused every such font and sent the run to the substitute face.
    #[test]
    fn a_composite_subset_with_no_unicode_cmap_keeps_its_codes() {
        let mut font = font();
        font.two_byte = true;
        font.codespace = Codespace::TwoByte;
        font.identity_codes = true;
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        assert!(
            face.glyph_index('e').is_none(),
            "the fixture carries a Unicode cmap, so it is not the shape this test is about"
        );
        assert_eq!(
            font.code_for('e', &face),
            Some(8),
            "a two-byte font with no Unicode cmap lost a code it can draw"
        );
        assert_eq!(font.code_for('R', &face), Some(3), "R is code 3 in this subset");
    }

    /// Code 32 is an ordinary CID in a composite font: word spacing is applied to a
    /// one-byte code 32 and to nothing else, so the reservation must not reach here.
    /// It did, and a letter that lives at CID 32 stopped resolving.
    #[test]
    fn code_32_is_reserved_only_in_a_one_byte_font() {
        let mut font = font();
        assert!(
            font.code_32_is_reserved_for_the_space(),
            "a one-byte font must keep code 32 for the space"
        );
        font.two_byte = true;
        font.codespace = Codespace::TwoByte;
        assert!(
            !font.code_32_is_reserved_for_the_space(),
            "a composite font's code 32 is an ordinary CID"
        );
    }

    #[test]
    fn the_whole_line_of_the_handout_resolves_to_its_own_codes() {
        let font = font();
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        let line = "Rejoin the rest of the bowel so food continues as normal.";
        for ch in line.chars() {
            assert!(
                font.code_for(ch, &face).is_some(),
                "{ch:?} resolved to no code, so the line would fall back to a substitute face"
            );
        }
    }

    /// A font built to order, so each rule can be tested on its own.
    fn shaped(pairs: &[(u16, char)], multi: &[u16], differences: bool) -> FontInfo {
        FontInfo {
            base: "DAAAAA+LiberationSerif".to_string(),
            two_byte: false,
            to_unicode: pairs.iter().copied().collect(),
            widths: pairs.iter().map(|(code, _)| (*code, 500.0)).collect(),
            missing_width: 0.0,
            program: Some(MAC_ONLY.to_vec()),
            identity_codes: false,
            codespace: Codespace::OneByte,
            encoding_only: false,
            multi_char_codes: multi.iter().copied().collect(),
            has_differences: differences,
            encoding_present: false,
            symbolic: true,
            first_char: 0,
            last_char: u16::MAX,
        }
    }

    #[test]
    fn a_ligature_entry_never_stands_for_its_first_character() {
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        /* Code 3 draws an "fi" ligature and its /ToUnicode keeps 'f' so the text
           layer reads. Choosing it to draw an f would draw the whole ligature. */
        let with_entry = shaped(&[(3, 'f'), (8, 'e')], &[], false);
        assert_eq!(with_entry.code_for('f', &face), Some(3), "the code is otherwise usable");
        let ligature = shaped(&[(3, 'f'), (8, 'e')], &[3], false);
        assert_eq!(
            ligature.code_for('f', &face),
            None,
            "a code whose entry names several characters must never draw one of them"
        );
    }

    #[test]
    fn a_code_the_file_gives_no_width_for_is_not_used() {
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        let mut font = shaped(&[(8, 'e')], &[], false);
        font.widths.clear();
        assert_eq!(font.code_for('e', &face), None, "a code with no /Widths entry moves the line");
    }

    #[test]
    fn code_32_is_only_ever_used_for_a_space() {
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        /* In a /FirstChar 0 subset code 32 can be an ordinary letter, and word
           spacing is applied to code 32 and to nothing else. */
        let letter_at_32 = shaped(&[(32, 'e')], &[], false);
        assert_eq!(letter_at_32.code_for('e', &face), None);
        /* A space still resolves through a code the font really draws: code 1 in this
           fixture. (The fixture has no glyph at 32, so the case above is refused by
           the rule and by the missing glyph together - it guards the rule rather than
           proving it alone.) */
        let space = shaped(&[(1, ' ')], &[], false);
        assert_eq!(space.code_for(' ', &face), Some(1));
    }

    /// The gate itself: the codes may only be read as glyph numbers when the file
    /// says they are the program's own.
    fn gated(symbolic: bool, encoding_present: bool, differences: bool) -> FontInfo {
        let mut font = shaped(&[(8, 'e'), (4, 'a')], &[], false);
        font.symbolic = symbolic;
        font.encoding_present = encoding_present;
        font.has_differences = differences;
        font
    }

    #[test]
    fn an_encoding_the_file_names_closes_the_gate() {
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        assert_eq!(
            gated(false, true, false).code_for('e', &face),
            None,
            "a font that names an encoding has codes that are characters, not glyph numbers"
        );
        assert_eq!(
            gated(false, false, false).code_for('e', &face),
            Some(8),
            "a font that names no encoding at all is read through its own cmap"
        );
        assert_eq!(
            gated(true, true, false).code_for('e', &face),
            Some(8),
            "a symbolic font's codes are its own set even when an encoding is present"
        );
        assert_eq!(
            gated(true, true, true).code_for('e', &face),
            None,
            "/Differences names glyphs, so the codes are not glyph numbers whatever else is set"
        );
    }

    #[test]
    fn a_code_outside_the_declared_range_is_not_part_of_the_font() {
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        let mut font = shaped(&[(8, 'e')], &[], false);
        font.last_char = 7;
        assert_eq!(font.code_for('e', &face), None, "code 8 is past /LastChar 7");
        font.last_char = 8;
        assert_eq!(font.code_for('e', &face), Some(8), "code 8 is inside the range");
        font.first_char = 9;
        font.last_char = u16::MAX;
        assert_eq!(font.code_for('e', &face), None, "code 8 is before /FirstChar 9");
    }

    #[test]
    fn a_default_width_cannot_stand_in_for_a_missing_widths_entry() {
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        let mut font = shaped(&[(8, 'e')], &[], false);
        font.widths.clear();
        font.missing_width = 600.0;
        assert_eq!(
            font.code_for('e', &face),
            None,
            "/MissingWidth is not evidence that the code belongs to this font"
        );
    }

    #[test]
    fn a_composite_font_reads_its_codes_through_the_code_map() {
        /* Type0/Identity-H: the code is a CID and `/CIDToGIDMap` decides the glyph.
           0.1.54 asked for that and nothing else; the gate that required a Unicode
           cmap first refused every composite subset - most of them carry none - and
           sent a font that worked to the substitute face. */
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        let mut font = shaped(&[(8, 'e')], &[], false);
        font.two_byte = true;
        font.identity_codes = true;
        assert_eq!(
            font.code_for('e', &face),
            Some(8),
            "a composite font lost a code it can draw"
        );
    }

    #[test]
    fn a_font_with_no_text_map_of_its_own_is_not_read_as_glyph_numbers() {
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        let mut font = shaped(&[(8, 'e')], &[], false);
        font.encoding_only = true;
        assert_eq!(font.code_for('e', &face), None);
    }

    #[test]
    fn two_codes_for_one_character_are_only_interchangeable_at_one_width() {
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        let mut font = shaped(&[(4, 'e'), (8, 'e')], &[], false);
        font.widths.insert(4, 300.0);
        font.widths.insert(8, 700.0);
        assert_eq!(
            font.code_for('e', &face),
            None,
            "two codes that claim different widths would move the line by a width nobody chose"
        );
        font.widths.insert(8, 300.0);
        assert_eq!(
            font.code_for('e', &face),
            None,
            "at one width they still draw different glyphs, so they are not interchangeable either"
        );
    }

    #[test]
    fn two_tables_that_disagree_about_a_code_are_no_answer() {
        use ttf_parser::GlyphId;
        assert_eq!(agreed_glyph(&[GlyphId(5), GlyphId(5)]), Some(GlyphId(5)));
        assert_eq!(agreed_glyph(&[GlyphId(5)]), Some(GlyphId(5)));
        assert_eq!(
            agreed_glyph(&[GlyphId(5), GlyphId(6)]),
            None,
            "two claims about one code, and nothing to choose between them"
        );
        assert_eq!(agreed_glyph(&[GlyphId(0), GlyphId(0)]), None, "glyph 0 is .notdef");
        assert_eq!(agreed_glyph(&[]), None, "no table answered");
    }

    #[test]
    fn a_font_with_differences_is_not_read_as_glyph_numbers() {
        let face = ttf_parser::Face::parse(MAC_ONLY, 0).expect("the fixture parses");
        let font = shaped(&[(8, 'e')], &[], true);
        assert_eq!(
            font.code_for('e', &face),
            None,
            "/Differences names glyphs, so the codes are not glyph numbers"
        );
    }

    /* The marks his handouts use as bullets and emphasis were in none of the
       bundled faces, so an edit to a line carrying one was refused before
       anything was written. They live in the two DejaVu faces only: DejaVu's
       licence allows added glyphs and a renamed face, the Noto faces are left
       exactly as they shipped. */
    fn bare_page() -> (Document, lopdf::ObjectId) {
        let mut doc = Document::with_version("1.7");
        let page_id = doc.add_object(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"Page".to_vec())),
            (
                "MediaBox",
                Object::Array(vec![0.into(), 0.into(), 595.into(), 842.into()]),
            ),
        ]));
        (doc, page_id)
    }

    fn embedded_basefont(doc: &Document, page_id: lopdf::ObjectId, resource: &str) -> String {
        let page = doc.get_object(page_id).and_then(Object::as_dict).expect("page dict");
        let resources = resolve(doc, page.get(b"Resources").expect("resources"));
        let fonts = resolve(doc, resources.as_dict().expect("resources dict").get(b"Font").expect("fonts"));
        let font = resolve(doc, fonts.as_dict().expect("fonts dict").get(resource.as_bytes()).expect("font"));
        font.as_dict()
            .expect("font dict")
            .get(b"BaseFont")
            .and_then(Object::as_name)
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .expect("base font")
    }

    #[test]
    fn the_bundled_dejavu_faces_draw_the_handout_marks() {
        for (name, program) in [
            ("DejaVuSans-Arabic", ARABIC_SANS),
            ("DejaVuSans-Bold-Arabic", ARABIC_SANS_BOLD),
        ] {
            let face = ttf_parser::Face::parse(program, 0).expect("the bundled face parses");
            for mark in ['\u{2605}', '\u{270E}'] {
                let gid = face
                    .glyph_index(mark)
                    .unwrap_or_else(|| panic!("{name} carries no glyph for {mark:?}"));
                assert!(gid.0 != 0, "{name}: {mark:?} maps to .notdef");
                let draws = face.glyph_bounding_box(gid).is_some()
                    || face.glyph_hor_advance(gid).unwrap_or(0) > 0;
                assert!(draws, "{name}: {mark:?} has no outline");
            }
        }
    }

    #[test]
    fn the_star_is_drawn_at_the_size_the_handouts_use() {
        let face = ttf_parser::Face::parse(ARABIC_SANS, 0).expect("face");
        let gid = face.glyph_index('\u{2605}').expect("star");
        let units = face.units_per_em() as f32;
        let advance = face.glyph_hor_advance(gid).expect("advance") as f32 / units;
        let bbox = face.glyph_bounding_box(gid).expect("outline");
        let ink = (bbox.y_max - bbox.y_min) as f32 / units;
        /* Linux Libertine's star is what his pages draw: 0.506 em of ink in a
           0.61 em advance. DejaVu's own star fills 0.728 em in a 0.897 em box,
           half again as large at the same point size, which is corruption on a
           bullet, so the copied outline is scaled to match. */
        assert!((advance - 0.61).abs() < 0.005, "the star's advance is {advance} em");
        assert!((ink - 0.506).abs() < 0.01, "the star's ink is {ink} em tall");
    }

    #[test]
    fn a_symbol_run_is_embedded_in_the_dejavu_face() {
        let (mut doc, page_id) = bare_page();
        let (codes, widths, resource) =
            embed_fallback(&mut doc, page_id, "\u{2605}", false, false, false).expect("the star is drawn");
        assert_eq!(codes.len(), 1);
        assert!(widths.contains_key(&codes[0]), "the star has no width");
        let base = embedded_basefont(&doc, page_id, &resource);
        assert_eq!(base, ARABIC_SANS_BASEFONT, "a star was embedded as {base}");
    }

    #[test]
    fn ordinary_text_still_uses_the_metric_face() {
        let (mut doc, page_id) = bare_page();
        let (_, _, resource) = embed_fallback(&mut doc, page_id, "Acute abdomen", false, false, false)
            .expect("plain text is set");
        let base = embedded_basefont(&doc, page_id, &resource);
        assert_eq!(base, FALLBACK_BASEFONT, "plain text was embedded as {base}");
    }

}
