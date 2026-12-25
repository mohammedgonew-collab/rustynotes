//! A line the page does not have yet, written into the page by the wrap.

mod common;

use common::{baseline_of, build_page, page_on_disk, sha, Page, PITCH};
use rustynotes_core::pdf::edit::{self, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

#[test]
fn a_line_the_page_did_not_have_is_written_below_it() {
    /* A second line on the same sheet, off to the right: the page's own pitch can be
       measured from it, and the new line has empty paper to land on. */
    let path = page_on_disk("wrap", build_page(Some(("Second column", 400.0, 700.0 - PITCH))));
    let before_sha = sha(&path);
    let before = Page::read(&path);
    let (start, end) = before.range("Enhance the health and");
    let line_before = before.boxes("Enhance the health and");
    let neighbour_before = before.boxes("Second column");

    let document = OpenDocument::open(&path).expect("open the page");
    let outcome = edit::wrap_run_into_lines(
        document.pdfium_document(),
        &path,
        RunTarget { page_index: 0, start, end },
        &["Enhance the".to_string(), "health and".to_string()],
    )
    .expect("the wrap served a line the page did not have");
    drop(document);
    std::fs::write(&path, &outcome.bytes).expect("save the rewrite");

    assert_ne!(before_sha, sha(&path), "the file on disk did not change");
    assert_eq!(outcome.added.len(), 1, "one line was added");
    let added = &outcome.added[0];
    println!(
        "ADDED {:?} at baseline {:.2} rect {:?} font {} fallback {}",
        added.text, added.baseline, added.rect, added.font, added.used_fallback
    );
    assert_eq!(added.text, "health and");
    assert!(!added.used_fallback, "the page's own face drew the line");
    assert_eq!(added.font, "F1", "the added line used the run's own font resource");

    let after = Page::read(&path);
    let after_text = after.text();
    println!("TEXT AFTER: {after_text:?}");
    assert!(after_text.contains("Enhance the"), "the first line is not on the page");
    assert!(after_text.contains("health and"), "the added line is not in the text layer");
    assert!(after_text.contains("Second column"), "the page's other line was disturbed");

    let first = after.boxes("Enhance the");
    let second = after.boxes("health and");
    let first_baseline = baseline_of(&first);
    let second_baseline = baseline_of(&second);
    let expected = baseline_of(&line_before) - PITCH as f32;
    println!(
        "LINES first {:.2} second {:.2} expected {:.2} left {:.2}/{:.2}",
        first_baseline, second_baseline, expected, first[0][0], second[0][0]
    );
    assert!(
        (first_baseline - baseline_of(&line_before)).abs() < 0.6,
        "the box's own line moved: {first_baseline:.2} vs {:.2}",
        baseline_of(&line_before)
    );
    assert!(
        (second_baseline - expected).abs() < 0.6,
        "the added line is not one page pitch below the box: {second_baseline:.2} vs {expected:.2}"
    );
    assert!(
        (second[0][0] - first[0][0]).abs() < 0.6,
        "the added line does not start at the box's left edge: {:.2} vs {:.2}",
        second[0][0],
        first[0][0]
    );

    let neighbour_after = after.boxes("Second column");
    for (was, now) in neighbour_before.iter().zip(neighbour_after.iter()) {
        for (a, b) in was.iter().zip(now.iter()) {
            assert!((a - b).abs() < 0.05, "text that was not selected moved: {was:?} -> {now:?}");
        }
    }

    /* And the page says exactly what it should: the old words up to the break, the new
       line's words, then the page's other line, unchanged. */
    assert_eq!(
        after.words(),
        vec!["Enhance", "the", "health", "and", "Second", "column"],
        "the page does not read as the wrap left it"
    );
}
