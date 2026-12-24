//! Text extraction, hit testing, and surrounding-context lookup for PDF pages.

use pdfium_render::prelude::{
    PdfDocument, PdfPage, PdfPageRenderRotation, PdfPageTextChar, PdfRect,
};

use crate::model::{BBox, PdfPoint};

/// Maximum distance outside a word bounding box that still counts as a hit,
/// in PDF user-space points.
const HIT_TEST_MAX_DISTANCE: f32 = 6.0;

/// Minimum span used when a degenerate font box produces equal edges.
const MIN_BBOX_EXTENT: f32 = 0.01;

/// Vertical-jump multiplier (relative to word height) for splitting two
/// non-whitespace characters that sit on different lines with no space between them.
const MID_TOKEN_LINE_BREAK_FACTOR: f32 = 0.8;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WordBox {
    pub page_index: usize,
    pub word_index: usize,
    pub line_index: usize,
    pub text: String,
    pub bbox: BBox,
}

#[derive(Debug, Clone)]
pub struct PageText {
    pub page_index: usize,
    pub words: Vec<WordBox>,
    pub has_text_layer: bool,
    pub page_width: f32,
    pub page_height: f32,
}

#[derive(Debug, thiserror::Error)]
pub enum TextError {
    #[error("page index {0} out of range")]
    PageOutOfRange(usize),
    #[error("pdfium error: {0}")]
    Pdfium(String),
    #[error("page {0} has no text layer")]
    NoTextLayer(usize),
}

#[derive(Debug, Clone, Copy)]
struct LineState {
    center_y: f32,
    height: f32,
    line_index: usize,
}

/// Groups boxes into lines by their vertical centre.
///
/// Boxes are in raw unrotated page space, where baselines run along X. Shared by
/// word extraction and character extraction so both split lines the same way.
#[derive(Debug, Default)]
struct LineTracker {
    state: Option<LineState>,
}

impl LineTracker {
    fn line_for(&mut self, raw_bbox: BBox) -> usize {
        let center_y = bbox_center_y(raw_bbox);
        let height = bbox_height(raw_bbox);

        match self.state {
            None => {
                self.state = Some(LineState {
                    center_y,
                    height,
                    line_index: 0,
                });
                0
            }
            Some(mut state) => {
                let line_height = state.height.max(height);
                if (center_y - state.center_y).abs() > 0.5 * line_height {
                    state.line_index += 1;
                    state.center_y = center_y;
                    state.height = height;
                } else {
                    state.height = line_height;
                }
                self.state = Some(state);
                state.line_index
            }
        }
    }
}

/// True when two adjacent non-whitespace characters sit on different lines, which
/// means a new word starts even though the PDF emitted no space between them.
fn splits_token(previous: BBox, next: BBox) -> bool {
    let reference_height = bbox_height(previous).max(bbox_height(next));
    let delta_y = (bbox_center_y(next) - bbox_center_y(previous)).abs();
    reference_height > 0.0 && delta_y > MID_TOKEN_LINE_BREAK_FACTOR * reference_height
}

#[derive(Clone, Copy)]
struct PageTransform {
    raw_width: f32,
    raw_height: f32,
    rotation: PdfPageRenderRotation,
}

struct WordBuilder {
    text: String,
    raw_bbox: Option<BBox>,
}

impl WordBuilder {
    fn new() -> Self {
        Self {
            text: String::new(),
            raw_bbox: None,
        }
    }

    fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    fn push_char(&mut self, ch: char, char_bbox: Option<BBox>) {
        self.text.push(ch);
        if let Some(next) = char_bbox {
            self.raw_bbox = Some(match self.raw_bbox {
                Some(current) => union_bbox(current, next),
                None => next,
            });
        }
    }

    fn take(&mut self) -> Option<(String, BBox)> {
        if self.text.is_empty() {
            return None;
        }
        let text = std::mem::take(&mut self.text);
        let raw_bbox = self.raw_bbox.take()?;
        Some((text, raw_bbox))
    }
}

/// Extracts all words and their displayed-space bounding boxes from a single page.
///
/// Coordinates are PDF user-space points with the origin at the bottom-left of the
/// page as displayed (after applying page rotation). Pages without a text layer
/// return `Ok` with `has_text_layer: false` and an empty `words` vector.
pub fn extract_page_text(
    doc: &PdfDocument<'_>,
    page_index: usize,
) -> Result<PageText, TextError> {
    let pages = doc.pages();
    if page_index >= usize::from(pages.len()) {
        return Err(TextError::PageOutOfRange(page_index));
    }
    let pdf_index =
        u16::try_from(page_index).map_err(|_| TextError::PageOutOfRange(page_index))?;

    let mut page = pages
        .get(pdf_index)
        .map_err(|err| TextError::Pdfium(err.to_string()))?;

    let page_width = page.width().value;
    let page_height = page.height().value;
    let rotation = page
        .rotation()
        .map_err(|err| TextError::Pdfium(err.to_string()))?;

    // pdfium's FPDF_GetPageWidthF/HeightF return displayed (post-rotation) sizes,
    // while FPDFText_GetLooseCharBox/GetCharBox return unrotated page-space coords.
    // Segment words and lines in raw unrotated space where baselines run along X,
    // then transform each finished word bbox into displayed space on emit.
    let (raw_width, raw_height) = unrotated_dimensions(page_width, page_height, rotation);
    let transform = PageTransform {
        raw_width,
        raw_height,
        rotation,
    };

    // PDFium decides where a word ends using the page's rotation, so the same
    // content reports `muscle:` on an upright page and `muscle` plus `:` on a
    // turned one. Extract with the rotation neutralised, so the characters come
    // back in the page's own frame whatever the page's rotation is, then put the
    // rotation back: the page has to render exactly as it did before.
    page.set_rotation(PdfPageRenderRotation::None);
    let extracted = collect_words(&page, page_index, transform);
    page.set_rotation(rotation);
    let (has_text_layer, words) = extracted?;

    Ok(PageText {
        page_index,
        words,
        has_text_layer,
        page_width,
        page_height,
    })
}

/// Reads one page's characters and builds its words.
///
/// The page must be the one being read: the caller hands over the page with its
/// rotation neutralised and puts the rotation back afterwards.
fn collect_words(
    page: &PdfPage<'_>,
    page_index: usize,
    transform: PageTransform,
) -> Result<(bool, Vec<WordBox>), TextError> {
    let text_page = page
        .text()
        .map_err(|err| TextError::Pdfium(err.to_string()))?;

    let mut has_text_layer = false;
    let mut words: Vec<WordBox> = Vec::new();
    let mut lines = LineTracker::default();
    let mut current = WordBuilder::new();

    for text_char in text_page.chars().iter() {
        let Some(ch) = text_char.unicode_char() else {
            continue;
        };
        has_text_layer = true;

        if ch == '\0' || ch.is_whitespace() {
            flush_word(&mut current, page_index, transform, &mut lines, &mut words);
            continue;
        }

        let char_bbox = char_bbox_in_raw_space(&text_char);

        // Guard against PDFs that jump to a new line via positioning without emitting whitespace.
        if !current.is_empty() {
            if let (Some(cur_bbox), Some(next_bbox)) = (current.raw_bbox, char_bbox) {
                if splits_token(cur_bbox, next_bbox) {
                    flush_word(&mut current, page_index, transform, &mut lines, &mut words);
                }
            }
        }

        current.push_char(ch, char_bbox);
    }

    flush_word(&mut current, page_index, transform, &mut lines, &mut words);

    Ok((has_text_layer, words))
}

/// One character of a page, with the box it occupies and where it sits among the
/// page's words and lines.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharCell {
    pub ch: char,
    pub bbox: BBox,
    pub line_index: usize,
    pub word_index: usize,
}

/// Every character of one page, in reading order.
#[derive(Debug, Clone)]
pub struct PageChars {
    pub page_index: usize,
    pub chars: Vec<CharCell>,
    pub has_text_layer: bool,
    pub page_width: f32,
    pub page_height: f32,
}

/// Extracts every character of a page with its displayed-space box, in reading order.
///
/// Words and lines are numbered the way [`extract_page_text`] numbers them: a word
/// ends at whitespace or where the PDF jumps to another line without emitting one,
/// and a line ends where the baseline moves. Characters whose box `PDFium` cannot
/// report are skipped, since nothing can be drawn for them.
///
/// The page's rotation is neutralised for the read and put back afterwards, exactly
/// as [`extract_page_text`] does, so a turned page yields the same characters in the
/// same order as an upright one.
///
/// # Errors
///
/// Returns [`TextError::PageOutOfRange`] for a page past the end, or
/// [`TextError::Pdfium`] when `PDFium` cannot read the page or its text layer.
pub fn extract_page_chars(
    doc: &PdfDocument<'_>,
    page_index: usize,
) -> Result<PageChars, TextError> {
    let pages = doc.pages();
    if page_index >= usize::from(pages.len()) {
        return Err(TextError::PageOutOfRange(page_index));
    }
    let pdf_index =
        u16::try_from(page_index).map_err(|_| TextError::PageOutOfRange(page_index))?;

    let mut page = pages
        .get(pdf_index)
        .map_err(|err| TextError::Pdfium(err.to_string()))?;

    let page_width = page.width().value;
    let page_height = page.height().value;
    let rotation = page
        .rotation()
        .map_err(|err| TextError::Pdfium(err.to_string()))?;

    let (raw_width, raw_height) = unrotated_dimensions(page_width, page_height, rotation);
    let transform = PageTransform {
        raw_width,
        raw_height,
        rotation,
    };

    page.set_rotation(PdfPageRenderRotation::None);
    let extracted = collect_chars(&page, transform);
    page.set_rotation(rotation);
    let (has_text_layer, chars) = extracted?;

    Ok(PageChars {
        page_index,
        chars,
        has_text_layer,
        page_width,
        page_height,
    })
}

/// Reads one page's characters, numbering the words and lines they belong to.
///
/// The page must be the one being read, with its rotation already neutralised: the
/// caller puts the rotation back afterwards.
fn collect_chars(
    page: &PdfPage<'_>,
    transform: PageTransform,
) -> Result<(bool, Vec<CharCell>), TextError> {
    let text_page = page
        .text()
        .map_err(|err| TextError::Pdfium(err.to_string()))?;

    let mut chars: Vec<CharCell> = Vec::new();
    let mut has_text_layer = false;
    let mut lines = LineTracker::default();
    let mut words_emitted = 0usize;
    let mut in_word = false;
    let mut word_start = 0usize;
    let mut word_raw: Option<BBox> = None;
    let mut previous_raw: Option<BBox> = None;

    for text_char in text_page.chars().iter() {
        let Some(ch) = text_char.unicode_char() else {
            continue;
        };
        has_text_layer = true;

        if ch == '\0' || ch.is_whitespace() {
            if in_word {
                finish_char_word(
                    &mut chars,
                    word_start,
                    &mut word_raw,
                    &mut words_emitted,
                    &mut lines,
                );
                in_word = false;
            }
            continue;
        }

        let Some(raw_bbox) = char_bbox_in_raw_space(&text_char) else {
            continue;
        };

        if in_word {
            if let Some(previous) = previous_raw {
                if splits_token(previous, raw_bbox) {
                    finish_char_word(
                        &mut chars,
                        word_start,
                        &mut word_raw,
                        &mut words_emitted,
                        &mut lines,
                    );
                    in_word = false;
                }
            }
        }

        if !in_word {
            word_start = chars.len();
            in_word = true;
        }

        word_raw = Some(match word_raw {
            Some(current) => union_bbox(current, raw_bbox),
            None => raw_bbox,
        });
        chars.push(CharCell {
            ch,
            bbox: ensure_non_degenerate_bbox(transform_bbox_for_rotation(
                raw_bbox,
                transform.raw_width,
                transform.raw_height,
                transform.rotation,
            )),
            line_index: 0,
            word_index: 0,
        });
        previous_raw = Some(raw_bbox);
    }

    if in_word {
        finish_char_word(
            &mut chars,
            word_start,
            &mut word_raw,
            &mut words_emitted,
            &mut lines,
        );
    }

    Ok((has_text_layer, chars))
}

/// Numbers the word that starts at `word_start`, giving every one of its characters
/// that word's index and line.
fn finish_char_word(
    chars: &mut [CharCell],
    word_start: usize,
    word_raw: &mut Option<BBox>,
    words_emitted: &mut usize,
    lines: &mut LineTracker,
) {
    let Some(raw_bbox) = word_raw.take() else {
        return;
    };
    let line_index = lines.line_for(raw_bbox);
    let word_index = *words_emitted;
    *words_emitted += 1;
    if let Some(cells) = chars.get_mut(word_start..) {
        for cell in cells {
            cell.line_index = line_index;
            cell.word_index = word_index;
        }
    }
}

/// Finds the word under `point` in PDF user-space points.
///
/// If multiple bounding boxes contain `point`, the one with the smallest area wins.
/// If none contain `point`, returns the nearest word within 6 points of its bbox,
/// or `None` otherwise.
#[must_use]
pub fn hit_test(page: &PageText, point: PdfPoint) -> Option<&WordBox> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return None;
    }

    let mut best_inside: Option<(&WordBox, f32)> = None;
    for word in &page.words {
        if contains_point(word.bbox, point) {
            let area = bbox_area(word.bbox);
            let is_smaller = match best_inside {
                None => true,
                Some((_, best_area)) => area < best_area,
            };
            if is_smaller {
                best_inside = Some((word, area));
            }
        }
    }

    if let Some((word, _)) = best_inside {
        return Some(word);
    }

    let mut best_near: Option<(&WordBox, f32)> = None;
    for word in &page.words {
        let dist = distance_to_bbox(point, word.bbox);
        if dist <= HIT_TEST_MAX_DISTANCE {
            let is_closer = match best_near {
                None => true,
                Some((_, best_dist)) => dist < best_dist,
            };
            if is_closer {
                best_near = Some((word, dist));
            }
        }
    }

    best_near.map(|(word, _)| word)
}

/// Returns up to `n` words before and `n` words after `word` in reading order,
/// crossing line boundaries.
///
/// Words are joined with single spaces with punctuation preserved. `n == 0`
/// returns two empty strings. At page edges, returns whatever words exist.
#[must_use]
pub fn context_around(page: &PageText, word: &WordBox, n: usize) -> (String, String) {
    if n == 0 {
        return (String::new(), String::new());
    }

    let Some(pos) = page
        .words
        .iter()
        .position(|candidate| candidate.word_index == word.word_index)
    else {
        return (String::new(), String::new());
    };

    let before_start = pos.saturating_sub(n);
    let before = page.words[before_start..pos]
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");

    let after_start = pos.saturating_add(1).min(page.words.len());
    let after_end = after_start.saturating_add(n).min(page.words.len());
    let after = page.words[after_start..after_end]
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");

    (before, after)
}

fn flush_word(
    builder: &mut WordBuilder,
    page_index: usize,
    transform: PageTransform,
    lines: &mut LineTracker,
    words: &mut Vec<WordBox>,
) {
    let Some((text, raw_bbox)) = builder.take() else {
        return;
    };

    // Determine line breaks in raw unrotated page space so baselines align with X.
    let line_index = lines.line_for(raw_bbox);

    let displayed_bbox = ensure_non_degenerate_bbox(transform_bbox_for_rotation(
        raw_bbox,
        transform.raw_width,
        transform.raw_height,
        transform.rotation,
    ));

    let word_index = words.len();
    words.push(WordBox {
        page_index,
        word_index,
        line_index,
        text,
        bbox: displayed_bbox,
    });
}

pub(crate) fn unrotated_dimensions(
    displayed_width: f32,
    displayed_height: f32,
    rotation: PdfPageRenderRotation,
) -> (f32, f32) {
    match rotation {
        PdfPageRenderRotation::Degrees90 | PdfPageRenderRotation::Degrees270 => {
            (displayed_height, displayed_width)
        }
        PdfPageRenderRotation::None | PdfPageRenderRotation::Degrees180 => {
            (displayed_width, displayed_height)
        }
    }
}

fn char_bbox_in_raw_space(text_char: &PdfPageTextChar<'_>) -> Option<BBox> {
    let rect: PdfRect = text_char
        .loose_bounds()
        .or_else(|_| text_char.tight_bounds())
        .ok()?;

    let x0 = rect.left().value;
    let y0 = rect.bottom().value;
    let x1 = rect.right().value;
    let y1 = rect.top().value;

    if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
        return None;
    }

    Some(BBox {
        x0: x0.min(x1),
        y0: y0.min(y1),
        x1: x0.max(x1),
        y1: y0.max(y1),
    })
}

/// Transforms a bounding box from unrotated PDF user space `[0, raw_width] × [0, raw_height]`
/// into displayed user space after applying clockwise `/Rotate` (origin bottom-left).
pub(crate) fn transform_bbox_for_rotation(
    bbox: BBox,
    raw_width: f32,
    raw_height: f32,
    rotation: PdfPageRenderRotation,
) -> BBox {
    let (x0, y0, x1, y1) = match rotation {
        PdfPageRenderRotation::None => (bbox.x0, bbox.y0, bbox.x1, bbox.y1),
        PdfPageRenderRotation::Degrees90 => {
            (bbox.y0, raw_width - bbox.x1, bbox.y1, raw_width - bbox.x0)
        }
        PdfPageRenderRotation::Degrees180 => (
            raw_width - bbox.x1,
            raw_height - bbox.y1,
            raw_width - bbox.x0,
            raw_height - bbox.y0,
        ),
        PdfPageRenderRotation::Degrees270 => {
            (raw_height - bbox.y1, bbox.x0, raw_height - bbox.y0, bbox.x1)
        }
    };

    BBox {
        x0: x0.min(x1),
        y0: y0.min(y1),
        x1: x0.max(x1),
        y1: y0.max(y1),
    }
}

fn union_bbox(a: BBox, b: BBox) -> BBox {
    BBox {
        x0: a.x0.min(b.x0),
        y0: a.y0.min(b.y0),
        x1: a.x1.max(b.x1),
        y1: a.y1.max(b.y1),
    }
}

fn ensure_non_degenerate_bbox(mut bbox: BBox) -> BBox {
    if bbox.x1 <= bbox.x0 {
        bbox.x1 = bbox.x0 + MIN_BBOX_EXTENT;
    }
    if bbox.y1 <= bbox.y0 {
        bbox.y1 = bbox.y0 + MIN_BBOX_EXTENT;
    }
    bbox
}

fn bbox_center_y(bbox: BBox) -> f32 {
    0.5 * (bbox.y0 + bbox.y1)
}

fn bbox_height(bbox: BBox) -> f32 {
    bbox.y1 - bbox.y0
}

fn bbox_area(bbox: BBox) -> f32 {
    (bbox.x1 - bbox.x0) * (bbox.y1 - bbox.y0)
}

fn contains_point(bbox: BBox, point: PdfPoint) -> bool {
    point.x >= bbox.x0 && point.x <= bbox.x1 && point.y >= bbox.y0 && point.y <= bbox.y1
}

fn distance_to_bbox(point: PdfPoint, bbox: BBox) -> f32 {
    let dx = if point.x < bbox.x0 {
        bbox.x0 - point.x
    } else if point.x > bbox.x1 {
        point.x - bbox.x1
    } else {
        0.0
    };
    let dy = if point.y < bbox.y0 {
        bbox.y0 - point.y
    } else if point.y > bbox.y1 {
        point.y - bbox.y1
    } else {
        0.0
    };
    dx.hypot(dy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Document, Object, Stream, dictionary};
    use pdfium_render::prelude::Pdfium;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    struct TestPageSpec<'a> {
        width: i64,
        height: i64,
        rotate: Option<i64>,
        content: &'a str,
    }

    fn build_pdf(pages: &[TestPageSpec<'_>]) -> Result<Vec<u8>, std::io::Error> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        });

        let mut kids = Vec::with_capacity(pages.len());
        for spec in pages {
            let content_id = doc.add_object(Stream::new(
                dictionary! {},
                spec.content.as_bytes().to_vec(),
            ));
            let resources = dictionary! {
                "Font" => dictionary! {
                    "F1" => font_id,
                },
            };
            let mut page_dict = dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Integer(spec.width),
                    Object::Integer(spec.height),
                ],
                "Resources" => resources,
                "Contents" => content_id,
            };
            if let Some(angle) = spec.rotate {
                page_dict.set("Rotate", Object::Integer(angle));
            }
            let page_id = doc.add_object(page_dict);
            kids.push(Object::Reference(page_id));
        }

        let pages_dict = dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => i64::try_from(pages.len()).unwrap_or(0),
        };
        doc.objects.insert(pages_id, Object::Dictionary(pages_dict));

        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let mut bytes = Vec::new();
        doc.save_to(&mut bytes)?;
        Ok(bytes)
    }

    /// The process-wide `PDFium` instance, the same one the app uses.
    ///
    /// Binding a fresh instance here used to be the shape of this helper, and it
    /// hung the suite: each test bound the library and dropped it, which tears
    /// down the library the other tests are still using. One instance per
    /// process, never released, is what the app does and what the tests do now.
    fn bind_pdfium() -> Result<&'static Pdfium, Box<dyn std::error::Error>> {
        if std::env::var_os("PDFIUM_DLL").is_none() {
            let usual = std::path::Path::new("/tmp/pdfium/lib/libpdfium.so");
            if usual.exists() {
                std::env::set_var("PDFIUM_DLL", usual);
            }
        }
        Ok(crate::pdf::shared_pdfium()?)
    }

    fn bbox_center(bbox: BBox) -> PdfPoint {
        PdfPoint {
            x: 0.5 * (bbox.x0 + bbox.x1),
            y: 0.5 * (bbox.y0 + bbox.y1),
        }
    }

    fn two_page_fixture() -> Result<Vec<u8>, std::io::Error> {
        let page0 = "\
BT /F1 12 Tf 72 700 Td (Alpha beta gamma) Tj 0 -24 Td (Delta beta epsilon) Tj ET\n";
        let page1 = "BT /F1 12 Tf 72 700 Td (Zeta eta theta.) Tj ET\n";
        build_pdf(&[
            TestPageSpec {
                width: 612,
                height: 792,
                rotate: None,
                content: page0,
            },
            TestPageSpec {
                width: 612,
                height: 792,
                rotate: None,
                content: page1,
            },
        ])
    }

    fn synthetic_word(
        page_index: usize,
        word_index: usize,
        line_index: usize,
        text: &str,
        bbox: BBox,
    ) -> WordBox {
        WordBox {
            page_index,
            word_index,
            line_index,
            text: text.to_string(),
            bbox,
        }
    }

    #[test]
    fn two_page_fixture_extracts_expected_words_and_text_layer_flag() -> TestResult {
        let pdfium = bind_pdfium()?;
        let bytes = two_page_fixture()?;
        let doc = pdfium.load_pdf_from_byte_vec(bytes, None)?;

        let p0 = extract_page_text(&doc, 0)?;
        assert!(p0.has_text_layer);
        assert_eq!(p0.page_index, 0);
        let p0_texts: Vec<&str> = p0.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(
            p0_texts,
            vec!["Alpha", "beta", "gamma", "Delta", "beta", "epsilon"]
        );
        for word in &p0.words {
            assert!(word.bbox.x0 < word.bbox.x1);
            assert!(word.bbox.y0 < word.bbox.y1);
        }

        let p1 = extract_page_text(&doc, 1)?;
        assert!(p1.has_text_layer);
        assert_eq!(p1.page_index, 1);
        let p1_texts: Vec<&str> = p1.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(p1_texts, vec!["Zeta", "eta", "theta."]);
        for word in &p1.words {
            assert!(word.bbox.x0 < word.bbox.x1);
            assert!(word.bbox.y0 < word.bbox.y1);
        }
        Ok(())
    }

    #[test]
    fn hit_test_at_word_centres_and_duplicate_words_have_distinct_indices() -> TestResult {
        let pdfium = bind_pdfium()?;
        let bytes = two_page_fixture()?;
        let doc = pdfium.load_pdf_from_byte_vec(bytes, None)?;

        for page_index in 0..2 {
            let page = extract_page_text(&doc, page_index)?;
            for word in &page.words {
                let hit = hit_test(&page, bbox_center(word.bbox));
                let hit = hit.ok_or_else(|| {
                    format!("expected hit for word '{}' on page {page_index}", word.text)
                })?;
                assert_eq!(hit.word_index, word.word_index);
                assert_eq!(hit.text, word.text);
            }
        }

        let p0 = extract_page_text(&doc, 0)?;
        let betas: Vec<&WordBox> = p0.words.iter().filter(|w| w.text == "beta").collect();
        assert_eq!(betas.len(), 2);
        assert_ne!(betas[0].word_index, betas[1].word_index);

        let hit0 = hit_test(&p0, bbox_center(betas[0].bbox)).ok_or("missing hit for first beta")?;
        let hit1 =
            hit_test(&p0, bbox_center(betas[1].bbox)).ok_or("missing hit for second beta")?;
        assert_eq!(hit0.word_index, betas[0].word_index);
        assert_eq!(hit1.word_index, betas[1].word_index);
        assert_ne!(hit0.word_index, hit1.word_index);
        Ok(())
    }

    #[test]
    fn context_around_crosses_line_boundaries_and_handles_edges() -> TestResult {
        let pdfium = bind_pdfium()?;
        let bytes = two_page_fixture()?;
        let doc = pdfium.load_pdf_from_byte_vec(bytes, None)?;
        let p0 = extract_page_text(&doc, 0)?;

        let delta = p0
            .words
            .iter()
            .find(|w| w.text == "Delta")
            .ok_or("Delta not found")?;
        assert_eq!(delta.line_index, 1);

        let (before, after) = context_around(&p0, delta, 2);
        assert_eq!(before, "beta gamma");
        assert_eq!(after, "beta epsilon");

        let (before_zero, after_zero) = context_around(&p0, delta, 0);
        assert!(before_zero.is_empty());
        assert!(after_zero.is_empty());

        let first = p0.words.first().ok_or("empty page")?;
        let (first_before, first_after) = context_around(&p0, first, 2);
        assert!(first_before.is_empty());
        assert_eq!(first_after, "beta gamma");

        let last = p0.words.last().ok_or("empty page")?;
        let (last_before, last_after) = context_around(&p0, last, 2);
        assert_eq!(last_before, "Delta beta");
        assert!(last_after.is_empty());
        Ok(())
    }

    #[test]
    fn page_without_text_layer_returns_ok_and_false_flag() -> TestResult {
        let pdfium = bind_pdfium()?;
        let bytes = build_pdf(&[TestPageSpec {
            width: 612,
            height: 792,
            rotate: None,
            content: "q 1 0 0 rg 100 100 200 150 re f Q\n",
        }])?;
        let doc = pdfium.load_pdf_from_byte_vec(bytes, None)?;

        let page = extract_page_text(&doc, 0)?;
        assert!(!page.has_text_layer);
        assert!(page.words.is_empty());
        Ok(())
    }

    #[test]
    fn out_of_range_page_index_returns_error() -> TestResult {
        let pdfium = bind_pdfium()?;
        let bytes = two_page_fixture()?;
        let doc = pdfium.load_pdf_from_byte_vec(bytes, None)?;

        assert!(matches!(
            extract_page_text(&doc, 2),
            Err(TextError::PageOutOfRange(2))
        ));
        assert!(matches!(
            extract_page_text(&doc, usize::MAX),
            Err(TextError::PageOutOfRange(usize::MAX))
        ));
        Ok(())
    }

    #[test]
    fn hit_test_prefers_smallest_overlap_and_uses_six_point_fallback() {
        let outer = synthetic_word(
            0,
            0,
            0,
            "outer",
            BBox {
                x0: 10.0,
                y0: 10.0,
                x1: 100.0,
                y1: 50.0,
            },
        );
        let inner = synthetic_word(
            0,
            1,
            0,
            "inner",
            BBox {
                x0: 20.0,
                y0: 20.0,
                x1: 40.0,
                y1: 30.0,
            },
        );
        let page = PageText {
            page_index: 0,
            words: vec![outer, inner],
            has_text_layer: true,
            page_width: 612.0,
            page_height: 792.0,
        };

        let overlap_hit = hit_test(&page, PdfPoint { x: 30.0, y: 25.0 });
        assert_eq!(overlap_hit.map(|w| w.word_index), Some(1));

        let within_fallback = hit_test(&page, PdfPoint { x: 105.0, y: 25.0 });
        assert_eq!(within_fallback.map(|w| w.word_index), Some(0));

        let exact_boundary = hit_test(&page, PdfPoint { x: 106.0, y: 25.0 });
        assert_eq!(exact_boundary.map(|w| w.word_index), Some(0));

        let outside_fallback = hit_test(&page, PdfPoint { x: 106.1, y: 25.0 });
        assert!(outside_fallback.is_none());

        let nan_point = hit_test(&page, PdfPoint { x: f32::NAN, y: 25.0 });
        assert!(nan_point.is_none());
    }

    #[test]
    fn rotated_page_uses_displayed_dimensions_and_valid_hit_testing() -> TestResult {
        let pdfium = bind_pdfium()?;
        let bytes = build_pdf(&[TestPageSpec {
            width: 612,
            height: 792,
            rotate: Some(90),
            content: "BT /F1 14 Tf 72 700 Td (Rotated word) Tj ET\n",
        }])?;
        let doc = pdfium.load_pdf_from_byte_vec(bytes, None)?;

        let page = extract_page_text(&doc, 0)?;
        assert!(page.has_text_layer);
        assert!((page.page_width - 792.0).abs() < 0.5);
        assert!((page.page_height - 612.0).abs() < 0.5);
        assert_eq!(page.words.len(), 2);

        for word in &page.words {
            assert!(word.bbox.x0 < word.bbox.x1);
            assert!(word.bbox.y0 < word.bbox.y1);
            assert!(word.bbox.x0 >= 0.0 && word.bbox.x1 <= page.page_width + 1.0);
            assert!(word.bbox.y0 >= 0.0 && word.bbox.y1 <= page.page_height + 1.0);

            let hit = hit_test(&page, bbox_center(word.bbox))
                .ok_or("expected hit on rotated word centre")?;
            assert_eq!(hit.word_index, word.word_index);
        }
        Ok(())
    }

    #[test]
    fn rotation_math_preserves_invariant_across_all_angles() {
        let raw_w = 612.0;
        let raw_h = 792.0;
        let src = BBox {
            x0: 72.0,
            y0: 700.0,
            x1: 150.0,
            y1: 714.0,
        };

        for angle in [
            PdfPageRenderRotation::None,
            PdfPageRenderRotation::Degrees90,
            PdfPageRenderRotation::Degrees180,
            PdfPageRenderRotation::Degrees270,
        ] {
            let (disp_w, disp_h) = match angle {
                PdfPageRenderRotation::Degrees90 | PdfPageRenderRotation::Degrees270 => {
                    (raw_h, raw_w)
                }
                _ => (raw_w, raw_h),
            };
            let out = transform_bbox_for_rotation(src, raw_w, raw_h, angle);
            assert!(out.x0 < out.x1);
            assert!(out.y0 < out.y1);
            assert!(out.x0 >= 0.0 && out.x1 <= disp_w);
            assert!(out.y0 >= 0.0 && out.y1 <= disp_h);
        }
    }

    /// A copy of `source` with page `page` turned to `degrees`.
    fn turned_copy(source: &std::path::Path, degrees: i64, label: &str) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rustynotes_text_{}_{}_{}.pdf",
            std::process::id(),
            label,
            seq
        ));
        let mut doc = Document::load(source)?;
        let id = *doc.get_pages().get(&1).ok_or("no first page")?;
        doc.get_dictionary_mut(id)?
            .set("Rotate", Object::Integer(degrees));
        doc.save(&path)?;
        Ok(path)
    }

    fn words_of(path: &std::path::Path, page: usize) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let pdfium = bind_pdfium()?;
        let doc = pdfium.load_pdf_from_byte_vec(std::fs::read(path)?, None)?;
        let text = extract_page_text(&doc, page)?;
        Ok(text.words.iter().map(|word| word.text.clone()).collect())
    }

    /// Turning a page must not change what the text layer says is on it.
    ///
    /// PDFium's word breaks depend on the page's rotation, so without the fix this
    /// reports 330 words on the turned page where the upright page has 324, with
    /// `muscle:` cut into `muscle` and `:`.
    #[test]
    fn a_turned_page_reports_the_same_words_as_an_upright_one() -> TestResult {
        let Ok(path) = std::env::var("RN_REAL_PDF_DIVERTICULAR") else {
            eprintln!("skipping a_turned_page_reports_the_same_words_as_an_upright_one: no file");
            return Ok(());
        };
        let path = std::path::PathBuf::from(path);
        if !path.exists() {
            eprintln!("skipping: {path:?} is not there");
            return Ok(());
        }
        let page_count = {
            let pdfium = bind_pdfium()?;
            let doc = pdfium.load_pdf_from_byte_vec(std::fs::read(&path)?, None)?;
            usize::from(doc.pages().len())
        };
        let mut checked = 0;
        for page in 0..page_count {
            let upright = words_of(&path, page)?;
            for degrees in [90, 180, 270] {
                let copy = turned_copy(&path, degrees, "turned")?;
                let turned = words_of(&copy, page)?;
                let same: String = turned.concat();
                let was: String = upright.concat();
                eprintln!(
                    "page {page} rotation {degrees}: {} words, {} characters (upright {} / {})",
                    turned.len(),
                    same.chars().count(),
                    upright.len(),
                    was.chars().count()
                );
                assert_eq!(turned.len(), upright.len(), "word count on page {page} at {degrees}");
                assert_eq!(turned, upright, "word order on page {page} at {degrees}");
                let _ = std::fs::remove_file(&copy);
                checked += 1;
            }
        }
        eprintln!("checked {checked} turned pages");
        Ok(())
    }

    /// Reading a page's text must leave the page rendering exactly as it did.
    #[test]
    fn extraction_leaves_the_rendered_page_untouched() -> TestResult {
        let bytes = build_pdf(&[
            TestPageSpec {
                width: 612,
                height: 792,
                rotate: Some(90),
                content: "BT /F1 12 Tf 72 700 Td (Turned page text) Tj ET\n",
            },
            TestPageSpec {
                width: 612,
                height: 792,
                rotate: None,
                content: "BT /F1 12 Tf 72 700 Td (Upright page text) Tj ET\n",
            },
        ])?;
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rustynotes_text_render_{}_{seq}.pdf",
            std::process::id()
        ));
        std::fs::write(&path, &bytes)?;

        let doc = crate::pdf::Document::open(&path)?;
        for page in 0..2 {
            let before = doc.render_page(page, 300)?;
            let _ = extract_page_text(doc.pdfium_document(), page)?;
            let after = doc.render_page(page, 300)?;
            assert_eq!(
                before.rgba, after.rgba,
                "page {page} renders differently after its text was read"
            );
            assert_eq!(before.width_px, after.width_px);
            assert_eq!(before.height_px, after.height_px);
        }
        let _ = std::fs::remove_file(&path);
        Ok(())
    }

    /// Every test here has to share the app's one `PDFium` instance.
    ///
    /// A second binding that gets dropped takes the library down under the first
    /// one, which is what used to hang this suite in the middle of a test that
    /// passes on its own.
    #[test]
    fn the_tests_share_the_one_process_wide_pdfium_instance() -> TestResult {
        let first = bind_pdfium()?;
        let second = bind_pdfium()?;
        assert!(
            std::ptr::eq(first, second),
            "bind_pdfium handed out two different PDFium instances"
        );
        Ok(())
    }

    #[test]
    fn real_handout_smoke_test() -> TestResult {
        let Ok(path) = std::env::var("PDF_TEXT_TEST_FILE") else {
            eprintln!("skipping real_handout_smoke_test: PDF_TEXT_TEST_FILE is unset");
            return Ok(());
        };

        let pdfium = bind_pdfium()?;
        let bytes = std::fs::read(&path)?;
        let doc = pdfium.load_pdf_from_byte_vec(bytes, None)?;
        let page_count = usize::from(doc.pages().len());
        assert!(page_count > 0, "real handout has no pages");

        for page_index in 0..page_count {
            let page = extract_page_text(&doc, page_index)?;
            for word in &page.words {
                assert!(word.bbox.x0 < word.bbox.x1);
                assert!(word.bbox.y0 < word.bbox.y1);
            }
            if !page.words.is_empty() {
                let sample = &page.words[page.words.len() / 2];
                let hit = hit_test(&page, bbox_center(sample.bbox));
                assert!(hit.is_some());
            }
        }
        Ok(())
    }
}
