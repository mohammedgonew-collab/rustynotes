//! A nudge moves the text he pointed at, and nothing else on the page.

mod common;

use common::{baseline_of, build_page, page_on_disk, Page, PITCH};
use rustynotes_core::pdf::edit::{self, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

#[test]
fn a_nudged_line_moves_and_its_neighbour_does_not() {
    let path = page_on_disk("nudge", build_page(Some(("Second line", 72.0, 700.0 - PITCH))));
    let before = Page::read(&path);
    let (start, end) = before.range("Enhance the health and");
    let moved_before = baseline_of(&before.boxes("Enhance the health and"));
    let other_before = baseline_of(&before.boxes("Second line"));
    let text_before = before.text();

    let document = OpenDocument::open(&path).expect("open the page");
    let (bytes, report) = edit::nudge_text(
        document.pdfium_document(),
        &path,
        0,
        &[RunTarget { page_index: 0, start, end }],
        0.0,
        -6.0,
    )
    .expect("the nudge is served");
    drop(document);
    std::fs::write(&path, &bytes).expect("save");

    assert_eq!(report.blocks, 1, "one block moved");
    assert_eq!(report.dy, -6.0);
    let after = Page::read(&path);
    let moved_after = baseline_of(&after.boxes("Enhance the health and"));
    let other_after = baseline_of(&after.boxes("Second line"));
    assert!(
        (moved_before - moved_after - 6.0).abs() < 0.6,
        "the line moved by {:.2}, not 6", moved_before - moved_after
    );
    assert!(
        (other_before - other_after).abs() < 0.2,
        "the line below moved by {:.2} and should not have", other_before - other_after
    );
    assert_eq!(after.text(), text_before, "the text layer changed");
}

#[test]
fn a_range_the_page_does_not_have_moves_nothing() {
    let path = page_on_disk("nudge-stale", build_page(None));
    let before = Page::read(&path);
    let (start, _end) = before.range("Enhance the health and");
    let document = OpenDocument::open(&path).expect("open the page");
    /* A range that outlived its page: the characters it names are past the end. */
    let result = edit::nudge_text(
        document.pdfium_document(),
        &path,
        0,
        &[RunTarget { page_index: 0, start: start + 500, end: start + 520 }],
        0.0,
        -10.0,
    );
    assert!(result.is_err(), "a stale range must not move anything");
}
