//! A word the page draws in two runs is refused: taking it whole would mean choosing
//! which run draws it.

mod common;

use common::{build_runs_page, page_on_disk, reference_run, sha, Page, Run, FACE, FACE_BOLD};
use rustynotes_core::pdf::edit::{self, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

#[test]
fn a_word_drawn_by_two_runs_is_refused_and_the_file_is_untouched() {
    let runs = [
        Run { resource: "F1", face: "LiberationSans", program: FACE, size: 20.0, x: 72.0, y: 700.0, text: "Keep " },
        Run { resource: "F2", face: "LiberationSans-Bold", program: FACE_BOLD, size: 20.0, x: 130.0, y: 700.0, text: "Enh" },
        Run { resource: "F3", face: "LiberationSerif", program: common::SERIF, size: 20.0, x: 165.0, y: 700.0, text: "ance" },
        reference_run(),
    ];
    let path = page_on_disk("word-across", build_runs_page(&runs));
    let before_sha = sha(&path);
    let before = Page::read(&path);
    assert!(before.text().trim_start().starts_with("Keep Enhance"), "the sheet reads as built: {:?}", before.text());

    let document = OpenDocument::open(&path).expect("open the page");
    let raw = edit::page_chars(document.pdfium_document(), 0).expect("page chars");
    let text: String = raw.iter().map(|c| c.text.as_str()).collect();
    let at = |needle: &str| text[..text.find(needle).expect("on the page")].chars().count();
    let (start, end) = (at("Keep Enhance"), at("Keep Enhance") + "Keep Enhance".chars().count());
    let (word_from, word_to) = (at("Enhance"), at("Enhance") + "Enhance".chars().count());

    let outcome = edit::wrap_run_into_lines_from(
        document.pdfium_document(),
        &path,
        RunTarget { page_index: 0, start, end },
        &["Keep".to_string(), "Enhance".to_string()],
        &[vec![(word_from, word_to)]],
    )
    ;
    drop(document);
    let reason = match outcome {
        Ok(_) => panic!("a word drawn by two runs must be refused"),
        Err(err) => err.to_string(),
    };
    println!("REASON {reason}");
    assert!(reason.contains("multi_run"), "not the multi-run refusal: {reason}");
    assert!(reason.contains("two runs"), "the reason does not say a word is split: {reason}");
    assert_eq!(before_sha, sha(&path), "the file changed on a refusal");
}
