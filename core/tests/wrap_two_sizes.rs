//! A line that would take words set at two different sizes is refused, and nothing is
//! written.

mod common;

use common::{build_runs_page, page_on_disk, reference_run, sha, Page, Run, FACE, FACE_BOLD};
use rustynotes_core::pdf::edit::{self, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

#[test]
fn words_at_two_sizes_are_refused_and_the_file_is_untouched() {
    let runs = [
        Run { resource: "F1", face: "LiberationSans", program: FACE, size: 20.0, x: 72.0, y: 700.0, text: "Enhance" },
        Run { resource: "F2", face: "LiberationSans-Bold", program: FACE_BOLD, size: 14.0, x: 160.0, y: 700.0, text: " the" },
        reference_run(),
    ];
    let path = page_on_disk("two-sizes", build_runs_page(&runs));
    let before_sha = sha(&path);
    let before = Page::read(&path);

    let document = OpenDocument::open(&path).expect("open the page");
    let raw = edit::page_chars(document.pdfium_document(), 0).expect("page chars");
    let text: String = raw.iter().map(|c| c.text.as_str()).collect();
    let at = |needle: &str| text[..text.find(needle).expect("on the page")].chars().count();
    let (start, end) = (at("Enhance"), at("Enhance") + "Enhance".chars().count());
    let (the_from, the_to) = (at("the"), at("the") + "the".chars().count());

    let outcome = edit::wrap_run_into_lines_from(
        document.pdfium_document(),
        &path,
        RunTarget { page_index: 0, start, end },
        &["Enhance".to_string(), "the".to_string()],
        &[vec![(the_from, the_to)]],
    )
    ;
    drop(document);
    let reason = match outcome {
        Ok(_) => panic!("a line at two sizes must be refused"),
        Err(err) => err.to_string(),
    };
    println!("REASON {reason}");
    assert!(reason.contains("unsupported_layout"), "not the layout refusal: {reason}");
    assert!(reason.contains("20.00"), "the run's size is not named: {reason}");
    assert!(reason.contains("14.00"), "the other run's size is not named: {reason}");
    assert_eq!(before_sha, sha(&path), "the file changed on a refusal");
    assert!(before.text().trim_start().starts_with("Enhance the"));
}
