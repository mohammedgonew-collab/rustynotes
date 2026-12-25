//! A box that ends at the right edge of the text area: the added line stays inside it.

mod common;

use common::{build_runs_page, page_on_disk, reference_at, Page, Run, FACE};
use rustynotes_core::pdf::edit::{self, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

/// The text area this page is set in: 612 wide, 72 either side.
const RIGHT_MARGIN: f32 = 540.0;

#[test]
fn a_box_at_the_right_edge_keeps_its_line_inside_the_text_area() {
    let runs = [
        Run { resource: "F1", face: "LiberationSans", program: FACE, size: 20.0, x: 367.66, y: 700.0, text: "Enhance the health" },
        reference_at(72.0),
    ];
    let path = page_on_disk("right-edge", build_runs_page(&runs));
    let before = Page::read(&path);
    let line_before = before.boxes("Enhance the health");
    let right = line_before.iter().map(|b| b[2]).fold(f32::MIN, f32::max);
    println!("BOX right edge {right:.2}");

    let document = OpenDocument::open(&path).expect("open the page");
    let raw = edit::page_chars(document.pdfium_document(), 0).expect("page chars");
    let text: String = raw.iter().map(|c| c.text.as_str()).collect();
    let at = |needle: &str| text[..text.find(needle).expect("on the page")].chars().count();
    let (start, end) = (at("Enhance the health"), at("Enhance the health") + "Enhance the health".chars().count());
    let outcome = edit::wrap_run_into_lines_from(
        document.pdfium_document(),
        &path,
        RunTarget { page_index: 0, start, end },
        &["Enhance the".to_string(), "health".to_string()],
        &[],
    )
    .expect("the wrap served the line");
    drop(document);
    std::fs::write(&path, &outcome.bytes).expect("save the rewrite");

    let added = &outcome.added[0];
    println!("ADDED rect {:?}", added.rect);
    assert!(
        added.rect[2] <= RIGHT_MARGIN + 0.05,
        "the added line runs past the right edge: {:.2} > {:.2}",
        added.rect[2],
        RIGHT_MARGIN
    );
    assert!(added.rect[2] <= right + 0.05, "the added line is wider than the box: {:.2} vs {:.2}", added.rect[2], right);
    assert!(!added.used_fallback, "no face was substituted");
}
