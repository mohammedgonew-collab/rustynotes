//! A line whose words come from more than one run: each part keeps its own type.

mod common;

use common::{baseline_of, build_two_run_page, page_on_disk, Page};
use rustynotes_core::pdf::edit::{self, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

#[test]
fn a_line_that_carries_words_from_two_runs_keeps_both_fonts() {
    /* The sheet draws "Enhance the" in one face and " health" in another, on the same
       baseline. The box takes all of it and breaks after "Enhance", so the line that
       has to go below carries words from both runs. */
    let path = page_on_disk("two-runs", build_two_run_page());
    let before = Page::read(&path);
    assert!(
        before.text().trim_start().starts_with("Enhance the health"),
        "the sheet reads as built: {:?}",
        before.text()
    );
    let line_before = before.boxes("Enhance the health");

    /* Ranges are page character indices, so they are counted over the page's own list
       of characters, not over a filtered view of it. */
    let document = OpenDocument::open(&path).expect("open the page");
    let raw = edit::page_chars(document.pdfium_document(), 0).expect("page chars");
    let text: String = raw.iter().map(|c| c.text.as_str()).collect();
    let at = |needle: &str| -> usize { text[..text.find(needle).expect("on the page")].chars().count() };
    let (start, end) = (at("Enhance the health"), at("Enhance the health") + "Enhance the health".chars().count());
    let (the_from, health_from, health_to) = (at("the health"), at("health"), at("health") + "health".chars().count());
    let outcome = edit::wrap_run_into_lines_from(
        document.pdfium_document(),
        &path,
        RunTarget { page_index: 0, start, end },
        &["Enhance".to_string(), "the health".to_string()],
        &[vec![(the_from, health_from), (health_from, health_to)]],
    )
    .expect("the wrap served a line drawn from two runs");
    drop(document);
    std::fs::write(&path, &outcome.bytes).expect("save the rewrite");

    assert_eq!(outcome.added.len(), 1, "one line was added");
    let added = &outcome.added[0];
    println!(
        "ADDED {:?} fonts {:?} baseline {:.2} rect {:?} fallback {}",
        added.text, added.fonts, added.baseline, added.rect, added.used_fallback
    );
    assert_eq!(added.text, "the health");
    assert!(!added.used_fallback, "no face was substituted");
    assert_eq!(
        added.fonts,
        vec!["F1".to_string(), "F2".to_string()],
        "the added line draws from the run that holds each of its words"
    );

    let after = Page::read(&path);
    println!("TEXT AFTER: {:?}", after.text());
    let second = after.boxes("the health");
    let first = after.boxes("Enhance");
    assert!(after.text().contains("Reference"), "the page's other line was disturbed");
    assert!(
        (baseline_of(&second) - (baseline_of(&line_before) - common::PITCH as f32)).abs() < 0.6,
        "the added line is not one page pitch below the box: {:.2}",
        baseline_of(&second)
    );
    assert!(
        (second[0][0] - first[0][0]).abs() < 0.6,
        "the added line does not start at the box's left edge: {:.2} vs {:.2}",
        second[0][0],
        first[0][0]
    );
}
