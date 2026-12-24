//! `--ocr-smoke <pdf> <page> [--ocr-smoke-report <file>]`: recognise one page
//! from the shipped binary and say what came back.
//!
//! This exists so a CI log can carry a real recognition line instead of a test
//! that only proves a DLL loads. It is not reachable from the app: `main` checks
//! for the flag before Tauri starts, and everything else in this module is dead
//! code to the normal path.
//!
//! It reads the file and never writes to it, so running it on a handout cannot
//! change anything. The report goes to stdout and, when asked, to a file, because
//! a release Windows build is a GUI subsystem process and its stdout is not
//! always attached to the runner's log.
//!
//! Exit codes: 0 recognised something, 1 bad arguments or unreadable page,
//! 2 the OCR engine could not load.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rustynotes_core::ocr::{self, Engine, Image};
use rustynotes_core::pdf::Document;

/// Render resolution, matching `Session::ocr_page`.
const SMOKE_DPI: u32 = 300;

/// A parsed smoke request.
pub struct Request {
    pdf: String,
    page: usize,
    report: Option<PathBuf>,
}

/// Returns a request when the arguments ask for a smoke run.
pub fn request(args: impl Iterator<Item = String>) -> Option<Request> {
    let args: Vec<String> = args.collect();
    let at = args.iter().position(|arg| arg == "--ocr-smoke")?;
    let report = args
        .iter()
        .position(|arg| arg == "--ocr-smoke-report")
        .and_then(|index| args.get(index + 1))
        .map(PathBuf::from);
    Some(Request {
        pdf: args.get(at + 1).cloned().unwrap_or_default(),
        page: args.get(at + 2).and_then(|value| value.parse().ok()).unwrap_or(0),
        report,
    })
}

/// Runs the smoke test and returns the process exit code.
pub fn run(request: Request) -> i32 {
    if request.pdf.is_empty() || request.page == 0 {
        eprintln!("usage: rustynotes.exe --ocr-smoke <pdf> <page> [--ocr-smoke-report <file>]");
        return 1;
    }
    let mut lines: Vec<String> = Vec::new();
    let code = recognise(&request, &mut lines);
    for line in &lines {
        println!("{line}");
    }
    if let Some(path) = &request.report {
        let mut body = lines.join("\n");
        body.push('\n');
        if let Err(err) = std::fs::write(path, body) {
            eprintln!("could not write {}: {err}", path.display());
            return if code == 0 { 1 } else { code };
        }
    }
    code
}

fn recognise(request: &Request, lines: &mut Vec<String>) -> i32 {
    let engine = match Engine::open_default() {
        Ok(engine) => engine,
        Err(err) => {
            lines.push(format!("engine: FAILED to load: {err}"));
            return 2;
        }
    };
    lines.push(format!(
        "engine: loaded, tessdata {:?}, missing for eng+ara: {:?}",
        engine.data_dir(),
        engine.missing_language_files(&ocr::language_string(&[]))
    ));

    let document = match Document::open(Path::new(&request.pdf)) {
        Ok(document) => document,
        Err(err) => {
            lines.push(format!("pdf: FAILED to open {}: {err}", request.pdf));
            return 1;
        }
    };
    let index = request.page - 1;
    let (page_width, page_height) = match document.page_size(index) {
        Ok(size) => size,
        Err(err) => {
            lines.push(format!("pdf: page {} unusable: {err}", request.page));
            return 1;
        }
    };

    let started = Instant::now();
    let target_width = ((page_width / 72.0) * SMOKE_DPI as f32).round() as u32;
    let rendered = match document.render_page(index, target_width.clamp(200, 4000)) {
        Ok(rendered) => rendered,
        Err(err) => {
            lines.push(format!("render: FAILED: {err}"));
            return 1;
        }
    };
    let hocr_text = match engine.recognise(
        &Image {
            width: rendered.width_px,
            height: rendered.height_px,
            rgba: &rendered.rgba,
        },
        &ocr::language_string(&[]),
        SMOKE_DPI,
    ) {
        Ok(text) => text,
        Err(err) => {
            lines.push(format!("ocr: FAILED: {err}"));
            return 2;
        }
    };
    let recognition = ocr::recognition_from_hocr(
        &hocr_text,
        (rendered.width_px, rendered.height_px),
        (page_width, page_height),
        ocr::DEFAULT_MIN_CONFIDENCE,
    );
    let elapsed = started.elapsed().as_millis();
    let text = recognition
        .words
        .iter()
        .map(|word| word.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");

    lines.push(format!(
        "page {}: {:.1}x{:.1} pt, rendered {}x{} px",
        request.page, page_width, page_height, rendered.width_px, rendered.height_px
    ));
    lines.push(format!(
        "recognised: {} words, mean confidence {:.1}, {} ms",
        recognition.words.len(),
        recognition.mean_confidence,
        elapsed
    ));
    lines.push(format!("text: {text}"));

    if recognition.words.is_empty() {
        lines.push("result: FAILED, the page produced no words".to_string());
        return 1;
    }
    lines.push("result: OK".to_string());
    let _ = std::io::stdout().flush();
    0
}
