//! Run one real edit on a real page, through the production edit path, and show
//! what it did.
//!
//! ```text
//! PDFIUM_DLL=/path/to/libpdfium.so \
//!   cargo run --example verify_edit -- page.pdf 1 "Rejoin" "Rejo"
//! ```
//!
//! Arguments: `<pdf> <page> <word> <replacement> [out-dir]`, the page one-based as
//! a reader counts pages.
//!
//! It writes `before.png`, `after.png` and `after.pdf` into the output directory
//! (the current directory by default), prints the line the word sits on before and
//! after the edit, and prints the engine's own report of what it measured.
//!
//! Exit status: 0 when the edit was applied, 2 when the engine refused it (the file
//! is then untouched and the refusal is printed), 1 on any other error.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rustynotes_core::pdf::edit::{self, PageChar, RunTarget};
use rustynotes_core::pdf::Document;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 4 {
        eprintln!(
            "usage: verify_edit <pdf> <page> <word> <replacement> [out-dir]\n\
             \n\
             Runs one real edit through the engine and writes before.png, after.png\n\
             and after.pdf. The page is one-based. PDFIUM_DLL must point at the\n\
             pdfium library (libpdfium.so on Linux)."
        );
        return ExitCode::from(1);
    }
    let pdf = PathBuf::from(&args[0]);
    let page: usize = match args[1].parse::<usize>() {
        Ok(n) if n >= 1 => n - 1,
        _ => {
            eprintln!("the page has to be a whole number, one or more, as a reader counts them");
            return ExitCode::from(1);
        }
    };
    let word = args[2].clone();
    let replacement = args[3].clone();
    let out_dir = PathBuf::from(args.get(4).cloned().unwrap_or_else(|| ".".to_string()));

    match run(&pdf, page, &word, &replacement, &out_dir) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(1)
        }
    }
}

fn run(
    pdf: &Path,
    page: usize,
    word: &str,
    replacement: &str,
    out_dir: &Path,
) -> Result<ExitCode, String> {
    if !pdf.exists() {
        return Err(format!("no file at {}", pdf.display()));
    }
    std::fs::create_dir_all(out_dir).map_err(|e| format!("could not make {}: {e}", out_dir.display()))?;

    let document = Document::open(pdf).map_err(|e| format!("could not open {}: {e}", pdf.display()))?;
    if page >= document.page_count() {
        return Err(format!(
            "{} has {} page(s), so page {} does not exist",
            pdf.display(),
            document.page_count(),
            page + 1
        ));
    }
    let chars = edit::page_chars(document.pdfium_document(), page)
        .map_err(|e| format!("could not read the text layer of page {}: {e}", page + 1))?;
    if chars.is_empty() {
        return Err(format!("page {} has no text layer at all", page + 1));
    }

    let target = find_word(&chars, word).ok_or_else(|| {
        format!(
            "the word {word:?} is not on page {} (the page's text is printed below)\n---\n{}\n---",
            page + 1,
            page_text(&chars)
        )
    })?;
    let line_before = line_of(&chars, target.0);

    let before_png = out_dir.join("before.png");
    render(&document, page, &before_png)?;
    println!("page {} of {}", page + 1, pdf.display());
    println!("before: {:?}", line_before);
    println!(
        "        the word {word:?} is page characters {}..{}",
        chars[target.0].index,
        chars[target.1].index + 1
    );
    println!("        rendered to {}", before_png.display());

    let outcome = match edit::edit_text(
        document.pdfium_document(),
        pdf,
        RunTarget {
            page_index: page,
            start: chars[target.0].index,
            end: chars[target.1].index + 1,
        },
        replacement,
    ) {
        Ok(outcome) => outcome,
        Err(edit::EditError::Refused(refusal)) => {
            println!("REFUSED: {refusal}");
            println!("        the file is untouched, which is what a refusal means");
            return Ok(ExitCode::from(2));
        }
        Err(other) => return Err(format!("the edit failed: {other}")),
    };

    let after_pdf = out_dir.join("after.pdf");
    std::fs::write(&after_pdf, &outcome.bytes)
        .map_err(|e| format!("could not write {}: {e}", after_pdf.display()))?;
    let report = &outcome.report;
    println!(
        "report: {} {:?} at {} pt, {:.3} pt -> {:.3} pt, shifted the rest of the line by {:.3} pt",
        report.font, report.font_base, report.font_size, report.width_old, report.width_new, report.shift_next
    );
    if report.used_fallback {
        println!(
            "        set in the bundled fallback face: {:?}",
            report.fallback_face
        );
    }
    println!("        wrote {}", after_pdf.display());

    let edited = Document::open(&after_pdf).map_err(|e| format!("could not reopen the result: {e}"))?;
    let after_chars = edit::page_chars(edited.pdfium_document(), page)
        .map_err(|e| format!("could not read the result's text layer: {e}"))?;
    let baseline = chars[target.0].bbox[1];
    println!("after:  {:?}", line_of_baseline(&after_chars, baseline));
    let after_png = out_dir.join("after.png");
    render(&edited, page, &after_png)?;
    println!("        rendered to {}", after_png.display());

    Ok(ExitCode::SUCCESS)
}

fn render(document: &Document, page: usize, path: &Path) -> Result<(), String> {
    let rendered = document
        .render_page(page, 1400)
        .map_err(|e| format!("could not render page {}: {e}", page + 1))?;
    let file = std::fs::File::create(path).map_err(|e| format!("could not create {}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), rendered.width_px, rendered.height_px);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    writer
        .write_image_data(&rendered.rgba)
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    Ok(())
}

/// The page characters of the first place `word` appears, as a half-open pair of
/// positions in `chars`.
fn find_word(chars: &[PageChar], word: &str) -> Option<(usize, usize)> {
    let hay: Vec<char> = chars.iter().filter_map(|c| c.text.chars().next()).collect();
    let positions: Vec<usize> = chars
        .iter()
        .enumerate()
        .filter(|(_, c)| c.text.chars().next().is_some())
        .map(|(at, _)| at)
        .collect();
    let needle: Vec<char> = word.chars().collect();
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    let at = hay.windows(needle.len()).position(|w| w == &needle[..])?;
    Some((positions[at], positions[at + needle.len() - 1]))
}

/// The text of the line the character at `at` sits on.
fn line_of(chars: &[PageChar], at: usize) -> String {
    line_of_baseline(chars, chars[at].bbox[1])
}

/// The text of the characters whose baseline is within two points of `baseline`.
fn line_of_baseline(chars: &[PageChar], baseline: f32) -> String {
    let mut text = String::new();
    for c in chars {
        if (c.bbox[1] - baseline).abs() > 2.0 {
            continue;
        }
        if c.text.is_empty() {
            if !text.ends_with(' ') {
                text.push(' ');
            }
            continue;
        }
        text.push_str(&c.text);
    }
    text.trim_end().to_string()
}

fn page_text(chars: &[PageChar]) -> String {
    let mut text = String::new();
    let mut last = f32::NAN;
    for c in chars {
        if c.text.is_empty() {
            continue;
        }
        if !last.is_nan() && (c.bbox[1] - last).abs() > 2.0 {
            text.push('\n');
        }
        last = c.bbox[1];
        text.push_str(&c.text);
    }
    text
}
