//! A box at the left edge of the text area: the added line starts there and does not
//! move past it.

mod common;

use common::{build_runs_page, page_on_disk, reference_run, Page, Run, FACE, PITCH};
use rustynotes_core::pdf::edit::{self, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

#[test]
fn a_box_at_the_left_edge_keeps_its_line_inside_the_text_area() {
    let runs = [
        Run { resource: "F1", face: "LiberationSans", program: FACE, size: 20.0, x: 72.0, y: 700.0, text: "Enhance the health" },
        reference_run(),
    ];
    let path = page_on_disk("left-edge", build_runs_page(&runs));
    let before = Page::read(&path);
    let line_before = before.boxes("Enhance the health");
    let left_edge = line_before.iter().map(|b| b[0]).fold(f32::MAX, f32::min);
    println!("BOX left edge {left_edge:.2}");

    let document = OpenDocument::open(&path).expect("open the page");
    let raw = edit::page_chars(document.pdfium_document(), 0).expect("page chars");
    let text: String = raw.iter().map(|c| c.text.as_str()).collect();
    let at = |needle: &str| text[..text.find(needle).expect("on the page")].chars().count();
    let (start, end) = (at("Enhance the health"), at("Enhance the health") + "Enhance the health".chars().count());
    let outcome = edit::wrap_run_into_lines_from(
        document.pdfium_document(),
        &path,
        RunTarget { page_index: 0, start, end },
        &["Enhance".to_string(), "the health".to_string()],
        &[],
    )
    .expect("the wrap served the line");
    drop(document);
    std::fs::write(&path, &outcome.bytes).expect("save the rewrite");

    let added = &outcome.added[0];
    println!("ADDED rect {:?} baseline {:.2}", added.rect, added.baseline);
    assert!(
        added.rect[0] >= left_edge - 0.05,
        "the added line starts left of the box: {:.2} vs {:.2}",
        added.rect[0],
        left_edge
    );
    assert!(
        (added.rect[0] - left_edge).abs() < 0.6,
        "the added line does not start at the box's left edge: {:.2} vs {:.2}",
        added.rect[0],
        left_edge
    );
    assert!((added.baseline - (700.0 - PITCH as f32)).abs() < 0.6, "wrong baseline {:.2}", added.baseline);
    assert!(!added.used_fallback, "no face was substituted");
}
