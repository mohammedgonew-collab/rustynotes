//! OCR for pages that arrive as pictures.
//!
//! The engine is tesseract (see [`engine`]); this module owns everything above
//! it: which pages need OCR at all, how a pixel box becomes a box in page
//! points, and the shape of the result the rest of the app consumes.
//!
//! The gate matters as much as the recognition. A page that already extracts
//! text is never rendered and never recognised, so opening a normal handout
//! costs nothing and the 63-file library does not pay for OCR it does not need.

pub mod engine;
pub mod hocr;

pub use engine::{Engine, Image, OcrError};
pub use hocr::HocrWord;

/// A page with fewer extractable characters than this is treated as having no
/// text layer: a stray page number or a footer is not a usable text layer.
pub const MIN_TEXT_CHARS_FOR_TEXT_PAGE: usize = 24;

/// Lowest per-word confidence kept in the layer, 0-100.
///
/// Tesseract's own default junk filter already drops obvious noise; this only
/// removes the very worst words, which would otherwise pollute search results.
pub const DEFAULT_MIN_CONFIDENCE: f32 = 30.0;

/// A language the app ships data for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum OcrLanguage {
    /// English.
    English,
    /// Arabic.
    Arabic,
}

impl OcrLanguage {
    /// tesseract's code for this language.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "eng",
            Self::Arabic => "ara",
        }
    }

    /// Parses a code or a common short name (`en`, `eng`, `ar`, `ara`).
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "en" | "eng" | "english" => Some(Self::English),
            "ar" | "ara" | "arabic" => Some(Self::Arabic),
            _ => None,
        }
    }

    /// Every language the installer ships data for.
    #[must_use]
    pub fn shipped() -> [Self; 2] {
        [Self::English, Self::Arabic]
    }
}

/// The `+`-joined language list tesseract expects.
///
/// An empty request means "everything shipped": a scanned handout from an
/// Arabic-language course routinely mixes the two, and tesseract handles a
/// mixed list better than a guess made from the page.
#[must_use]
pub fn language_string(languages: &[OcrLanguage]) -> String {
    let chosen: Vec<&str> = if languages.is_empty() {
        OcrLanguage::shipped().iter().map(|lang| lang.code()).collect()
    } else {
        languages.iter().map(|lang| lang.code()).collect()
    };
    chosen.join("+")
}

/// Parses the language list a caller passed in, rejecting unknown codes.
///
/// # Errors
///
/// Returns [`OcrError::Symbol`] naming the code that is not shipped.
pub fn parse_languages(requested: &[String]) -> Result<Vec<OcrLanguage>, OcrError> {
    let mut out = Vec::new();
    for raw in requested {
        match OcrLanguage::from_code(raw) {
            Some(language) => {
                if !out.contains(&language) {
                    out.push(language);
                }
            }
            None => {
                return Err(OcrError::Symbol(format!(
                    "unknown OCR language {raw:?}; this build ships English and Arabic"
                )))
            }
        }
    }
    Ok(out)
}

/// One recognised word, in displayed page points with the origin at the
/// bottom-left, matching [`crate::pdf::text::WordBox`].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RecognisedWord {
    /// The word's text.
    pub text: String,
    /// `[x0, y0, x1, y1]` in page points.
    pub bbox: [f32; 4],
    /// Tesseract's confidence, 0-100.
    pub confidence: f32,
    /// Line the word sits on, in reading order.
    pub line_index: usize,
}

/// Everything recognised on one page.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PageRecognition {
    /// Words in reading order, weakest dropped.
    pub words: Vec<RecognisedWord>,
    /// Mean confidence over the kept words, 0-100.
    pub mean_confidence: f32,
}

/// Turns hOCR into page-space words.
///
/// `image` is the rendered bitmap's pixel size and `page` the page's size in
/// points; the ratio between them is the scale, and the y axis is flipped
/// because pixels run down from the top while page points run up from the
/// bottom.
#[must_use]
pub fn recognition_from_hocr(
    hocr_text: &str,
    image: (u32, u32),
    page: (f32, f32),
    min_confidence: f32,
) -> PageRecognition {
    let (image_w, image_h) = image;
    let (page_w, page_h) = page;
    if image_w == 0 || image_h == 0 || page_w <= 0.0 || page_h <= 0.0 {
        return PageRecognition {
            words: Vec::new(),
            mean_confidence: 0.0,
        };
    }
    let scale_x = page_w / image_w as f32;
    let scale_y = page_h / image_h as f32;

    let parsed = hocr::parse(hocr_text);
    let mut words = Vec::with_capacity(parsed.len());
    let mut confidence_sum = 0.0f32;
    for word in parsed {
        if word.confidence < min_confidence {
            continue;
        }
        let [x0, y0, x1, y1] = word.bbox;
        let bbox = [
            (x0 * scale_x).clamp(0.0, page_w),
            (page_h - y1 * scale_y).clamp(0.0, page_h),
            (x1 * scale_x).clamp(0.0, page_w),
            (page_h - y0 * scale_y).clamp(0.0, page_h),
        ];
        if bbox[2] <= bbox[0] || bbox[3] <= bbox[1] {
            continue;
        }
        confidence_sum += word.confidence;
        words.push(RecognisedWord {
            text: word.text,
            bbox,
            confidence: word.confidence,
            line_index: word.line_index,
        });
    }
    let mean_confidence = if words.is_empty() {
        0.0
    } else {
        confidence_sum / words.len() as f32
    };
    PageRecognition {
        words,
        mean_confidence,
    }
}

/// True when a page carries too little text to count as a text page.
#[must_use]
pub fn page_needs_ocr(text: &crate::pdf::text::PageText) -> bool {
    text_char_count(text) < MIN_TEXT_CHARS_FOR_TEXT_PAGE
}

/// Number of characters the page's own text layer yields.
#[must_use]
pub fn text_char_count(text: &crate::pdf::text::PageText) -> usize {
    text.words
        .iter()
        .map(|word| word.text.chars().filter(|ch| !ch.is_whitespace()).count())
        .sum()
}

/// True when the string contains Arabic script, so the layer can pick the face
/// that actually has the glyphs.
#[must_use]
pub fn contains_arabic(text: &str) -> bool {
    text.chars().any(|ch| {
        matches!(ch as u32,
            0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BBox;
    use crate::pdf::text::{PageText, WordBox};

    #[test]
    fn language_list_defaults_to_everything_shipped() {
        assert_eq!(language_string(&[]), "eng+ara");
        assert_eq!(language_string(&[OcrLanguage::Arabic]), "ara");
        assert_eq!(
            language_string(&[OcrLanguage::English, OcrLanguage::Arabic]),
            "eng+ara"
        );
    }

    #[test]
    fn parse_languages_accepts_short_names_and_rejects_junk() {
        let parsed = parse_languages(&["en".into(), "ara".into(), "eng".into()]).expect("parsed");
        assert_eq!(parsed, vec![OcrLanguage::English, OcrLanguage::Arabic]);
        assert!(parse_languages(&["fra".into()]).is_err());
    }

    #[test]
    fn pixel_boxes_become_page_points_with_a_flipped_y_axis() {
        // 1000x2000 px image of an A4 page (595.276 x 841.89 pt).
        let hocr_text = "<span class='ocr_line'><span class='ocrx_word' title='bbox 100 200 300 260; x_wconf 90'>Acute</span></span>";
        let page = (595.276f32, 841.89f32);
        let recognition = recognition_from_hocr(hocr_text, (1000, 2000), page, 30.0);
        assert_eq!(recognition.words.len(), 1);
        let word = &recognition.words[0];
        let expected_x0 = 100.0 * page.0 / 1000.0;
        let expected_y1 = page.1 - 200.0 * page.1 / 2000.0;
        let expected_y0 = page.1 - 260.0 * page.1 / 2000.0;
        assert!((word.bbox[0] - expected_x0).abs() < 0.01);
        assert!((word.bbox[3] - expected_y1).abs() < 0.01);
        assert!((word.bbox[1] - expected_y0).abs() < 0.01);
        assert!(word.bbox[3] > word.bbox[1], "top must be above bottom");
        assert!((recognition.mean_confidence - 90.0).abs() < 0.01);
    }

    #[test]
    fn weak_words_are_dropped() {
        let hocr_text = "<span class='ocrx_word' title='bbox 0 0 10 10; x_wconf 12'>junk</span><span class='ocrx_word' title='bbox 20 0 60 10; x_wconf 91'>real</span>";
        let recognition = recognition_from_hocr(hocr_text, (100, 100), (100.0, 100.0), 30.0);
        assert_eq!(recognition.words.len(), 1);
        assert_eq!(recognition.words[0].text, "real");
    }

    fn page_with_words(words: &[&str]) -> PageText {
        PageText {
            page_index: 0,
            has_text_layer: !words.is_empty(),
            page_width: 595.0,
            page_height: 842.0,
            words: words
                .iter()
                .enumerate()
                .map(|(index, text)| WordBox {
                    page_index: 0,
                    word_index: index,
                    line_index: 0,
                    text: (*text).to_string(),
                    bbox: BBox { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 },
                })
                .collect(),
        }
    }

    #[test]
    fn pages_are_gated_on_real_text_not_on_a_stray_number() {
        assert!(page_needs_ocr(&page_with_words(&[])));
        assert!(page_needs_ocr(&page_with_words(&["7"])));
        assert!(!page_needs_ocr(&page_with_words(&[
            "Acute", "appendicitis", "is", "the", "commonest"
        ])));
    }

    #[test]
    fn arabic_detection_covers_the_script_block() {
        assert!(contains_arabic("التهاب الزائدة"));
        assert!(!contains_arabic("Acute appendicitis"));
        assert!(contains_arabic("Alvarado score (درجة)"));
    }
}
