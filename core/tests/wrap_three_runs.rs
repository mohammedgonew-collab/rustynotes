//! A line whose words come from three runs, each with its own font resource.

mod common;

use common::{baseline_of, build_runs_page, page_on_disk, reference_run, Page, Run, FACE, FACE_BOLD, PITCH};
use rustynotes_core::pdf::edit::{self, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

#[test]
fn a_line_drawn_from_three_runs_keeps_each_of_them() {
    /* The sheet's one line is four runs: two in the regular face, one in the bold face,
       and the last back in the regular one. The box takes all of it and breaks after the
       first word, so the line below carries words drawn by three runs in a row. */
    let runs = [
        Run { resource: "F1", face: "LiberationSans", program: FACE, size: 20.0, x: 72.0, y: 700.0, text: "one" },
        Run { resource: "F2", face: "LiberationSans-Bold", program: FACE_BOLD, size: 20.0, x: 110.0, y: 700.0, text: " two" },
        Run { resource: "F3", face: "LiberationSerif", program: common::SERIF, size: 20.0, x: 152.0, y: 700.0, text: " three" },
        Run { resource: "F1", face: "LiberationSans", program: FACE, size: 20.0, x: 210.0, y: 700.0, text: " four" },
        reference_run(),
    ];
    let path = page_on_disk("three-runs", build_runs_page(&runs));
    let before = Page::read(&path);
    let line_before = before.boxes("one two three four");

    let document = OpenDocument::open(&path).expect("open the page");
    let raw = edit::page_chars(document.pdfium_document(), 0).expect("page chars");
    let text: String = raw.iter().map(|c| c.text.as_str()).collect();
    let at = |needle: &str| text[..text.find(needle).expect("on the page")].chars().count();
    let (start, end) = (at("one two three four"), at("one two three four") + "one two three four".chars().count());
    let (tail_from, tail_to) = (at("two three four"), at("two three four") + "two three four".chars().count());

    let outcome = edit::wrap_run_into_lines_from(
        document.pdfium_document(),
        &path,
        RunTarget { page_index: 0, start, end },
        &["one".to_string(), "two three four".to_string()],
        &[vec![(tail_from, tail_to)]],
    )
    .expect("the wrap served a line drawn from three runs");
    drop(document);
    std::fs::write(&path, &outcome.bytes).expect("save the rewrite");

    assert_eq!(outcome.added.len(), 1, "one line was added");
    let added = &outcome.added[0];
    println!("ADDED {:?} fonts {:?} baseline {:.2} rect {:?}", added.text, added.fonts, added.baseline, added.rect);
    assert!(!added.used_fallback, "no face was substituted");
    assert_eq!(
        added.fonts,
        vec!["F2".to_string(), "F3".to_string(), "F1".to_string()],
        "the added line draws each of its words with the run that holds it"
    );

    let after = Page::read(&path);
    let second = after.boxes("two three four");
    let expected = baseline_of(&line_before) - PITCH as f32;
    assert!(
        (baseline_of(&second) - expected).abs() < 0.6,
        "the added line is not one page pitch below the box: {:.2} vs {:.2}",
        baseline_of(&second),
        expected
    );
}
