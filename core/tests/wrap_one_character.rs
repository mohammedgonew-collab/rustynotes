//! A page whose only run is a single character: the wrap must place the line or say why
//! it cannot.

mod common;

use common::{build_runs_page, page_on_disk, sha, Page, Run, FACE};
use rustynotes_core::pdf::edit::{self, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

#[test]
fn a_single_character_run_is_placed_or_refused_with_a_reason() {
    let runs = [Run { resource: "F1", face: "LiberationSans", program: FACE, size: 20.0, x: 72.0, y: 700.0, text: "A" }];
    let path = page_on_disk("one-char", build_runs_page(&runs));
    let before_sha = sha(&path);
    let before = Page::read(&path);
    assert_eq!(before.text().trim(), "A", "the sheet reads as built: {:?}", before.text());
    let single = before.boxes("A");

    let document = OpenDocument::open(&path).expect("open the page");
    let outcome = edit::wrap_run_into_lines_from(
        document.pdfium_document(),
        &path,
        RunTarget { page_index: 0, start: 0, end: 1 },
        &["A".to_string(), "A".to_string()],
        &[],
    );
    drop(document);

    match outcome {
        Ok(outcome) => {
            let added = &outcome.added[0];
            println!("ADDED {:?} rect {:?} baseline {:.2} fonts {:?}", added.text, added.rect, added.baseline, added.fonts);
            assert!(!added.used_fallback, "no face was substituted");
            assert!((added.rect[0] - single[0][0]).abs() < 0.6, "the added line does not start at the box's left edge");
            assert!(added.baseline < single[0][1], "the added line is not below the box");
            assert!(added.baseline > 0.0 && added.rect[0] >= 0.0 && added.rect[2] <= 612.0, "the added line is off the page: {:?}", added.rect);
        }
        Err(err) => {
            let reason = err.to_string();
            println!("REFUSED {reason}");
            assert!(!reason.is_empty(), "refused with no reason");
            assert!(reason.contains('[') && reason.contains(']'), "the refusal does not name its kind: {reason}");
            assert_eq!(before_sha, sha(&path), "the file changed on a refusal");
        }
    }
}
