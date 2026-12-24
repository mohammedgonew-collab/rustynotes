//! Reads the word list out of tesseract's hOCR output.
//!
//! hOCR is the only tesseract output that carries a box for every word, and it
//! is stable across tesseract 4 and 5, which is why the engine asks for it
//! instead of plain text. The parser here is deliberately small: it walks the
//! markup once, keeps a line counter from `ocr_line` spans, and reads `bbox`
//! and `x_wconf` out of each word span's `title`.

/// One recognised word, in image pixels with the origin at the top-left.
#[derive(Debug, Clone, PartialEq)]
pub struct HocrWord {
    /// The word's text, in logical order (tesseract already orders RTL runs).
    pub text: String,
    /// `[x0, y0, x1, y1]` in image pixels, y down.
    pub bbox: [f32; 4],
    /// Tesseract's confidence for this word, 0-100.
    pub confidence: f32,
    /// Zero-based line index, in the order tesseract read the lines.
    pub line_index: usize,
}

/// Extracts every word from an hOCR document.
#[must_use]
pub fn parse(hocr: &str) -> Vec<HocrWord> {
    let mut words = Vec::new();
    let mut line_index = 0usize;

    for chunk in hocr.split("<span").skip(1) {
        let Some(tag_end) = chunk.find('>') else {
            continue;
        };
        let tag = &chunk[..tag_end];
        let is_line = tag.contains("ocr_line") || tag.contains("ocrx_line");
        if is_line {
            line_index = line_index.saturating_add(1);
        }
        if !(tag.contains("ocrx_word") || tag.contains("ocr_word")) {
            continue;
        }
        let Some(title) = attribute(tag, "title") else {
            continue;
        };
        let Some(bbox) = parse_bbox(title) else {
            continue;
        };
        let rest = &chunk[tag_end + 1..];
        let body = match rest.find('<') {
            Some(end) => &rest[..end],
            None => rest,
        };
        let text = unescape(body).trim().to_string();
        if text.is_empty() {
            continue;
        }
        words.push(HocrWord {
            text,
            bbox,
            confidence: parse_confidence(title),
            line_index: line_index.saturating_sub(1),
        });
    }

    words
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0usize;
    while let Some(found) = tag[from..].find(name) {
        let start = from + found;
        let after = &tag[start + name.len()..];
        let after = after.trim_start();
        if let Some(after) = after.strip_prefix('=') {
            let after = after.trim_start();
            let quote = after.chars().next()?;
            if quote == '"' || quote == '\'' {
                let body = &after[quote.len_utf8()..];
                let end = body.find(quote)?;
                return Some(&body[..end]);
            }
        }
        from = start + name.len();
    }
    None
}

fn parse_bbox(title: &str) -> Option<[f32; 4]> {
    let start = title.find("bbox")? + 4;
    let numbers: Vec<f32> = title[start..]
        .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<f32>().ok())
        .take(4)
        .collect();
    if numbers.len() < 4 {
        return None;
    }
    let [x0, y0, x1, y1] = [numbers[0], numbers[1], numbers[2], numbers[3]];
    Some([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)])
}

fn parse_confidence(title: &str) -> f32 {
    let Some(start) = title.find("x_wconf") else {
        return 100.0;
    };
    title[start + 7..]
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .filter(|part| !part.is_empty())
        .find_map(|part| part.parse::<f32>().ok())
        .unwrap_or(100.0)
}

fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest.find(';') else {
            out.push_str(rest);
            return out;
        };
        let entity = &rest[1..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            other => other
                .strip_prefix('#')
                .and_then(|digits| {
                    if let Some(hex) = digits.strip_prefix('x').or_else(|| digits.strip_prefix('X')) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        digits.parse::<u32>().ok()
                    }
                })
                .and_then(char::from_u32),
        };
        match decoded {
            Some(ch) => out.push(ch),
            None => out.push_str(&rest[..=semi]),
        }
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html><body>
<div class='ocr_page' id='page_1' title='image "x.png"; bbox 0 0 1000 1400'>
 <div class='ocr_carea' id='block_1_1'>
  <p class='ocr_par' id='par_1_1'>
   <span class='ocr_line' id='line_1_1' title='bbox 100 100 800 140'>
    <span class='ocrx_word' id='word_1_1' title='bbox 100 100 300 140; x_wconf 96'>Acute</span>
    <span class='ocrx_word' id='word_1_2' title='bbox 320 100 560 140; x_wconf 91'>appendicitis</span>
   </span>
   <span class='ocr_line' id='line_1_2' title='bbox 100 160 700 200'>
    <span class='ocrx_word' id='word_1_3' title='bbox 100 160 420 200; x_wconf 88'>Alvarado</span>
    <span class='ocrx_word' id='word_1_4' title='bbox 440 160 700 200; x_wconf 84'>&amp; score</span>
   </span>
  </p>
 </div>
</div>
</body></html>
"#;

    #[test]
    fn reads_words_boxes_lines_and_entities() {
        let words = parse(SAMPLE);
        assert_eq!(words.len(), 4);
        assert_eq!(words[0].text, "Acute");
        assert_eq!(words[0].bbox, [100.0, 100.0, 300.0, 140.0]);
        assert!((words[0].confidence - 96.0).abs() < 0.01);
        assert_eq!(words[0].line_index, 0);
        assert_eq!(words[1].line_index, 0);
        assert_eq!(words[2].line_index, 1);
        assert_eq!(words[3].text, "& score");
    }

    #[test]
    fn arabic_words_keep_logical_order() {
        let sample = "<span class='ocr_line'><span class='ocrx_word' title='bbox 10 20 90 50; x_wconf 90'>التهاب</span><span class='ocrx_word' title='bbox 100 20 200 50; x_wconf 90'>الزائدة</span></span>";
        let words = parse(sample);
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].text, "التهاب");
        assert_eq!(words[1].text, "الزائدة");
    }

    #[test]
    fn malformed_and_empty_input_is_skipped() {
        assert!(parse("").is_empty());
        assert!(parse("<span class='ocrx_word'>no title</span>").is_empty());
        assert!(parse("<span class='ocrx_word' title='bbox 0 0 10 10'>   </span>").is_empty());
    }
}
