//! A line with nowhere to go is refused, and the file is not touched.

mod common;

use common::{build_page, page_on_disk, sha, Page, PITCH};
use rustynotes_core::pdf::edit::{self, EditError, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

#[test]
fn a_line_that_would_land_on_a_neighbour_is_refused_and_nothing_is_written() {
    /* The neighbour sits directly under the box and on the box's own left edge: there is
       no paper for the new line to land on. */
    let path = page_on_disk(
        "neighbour",
        build_page(Some(("and well-being of rural", 72.0, 700.0 - PITCH))),
    );
    let before_sha = sha(&path);
    let before = Page::read(&path);
    let before_text = before.text();
    let (start, end) = before.range("Enhance the health and");

    let document = OpenDocument::open(&path).expect("open the page");
    let outcome = edit::wrap_run_into_lines(
        document.pdfium_document(),
        &path,
        RunTarget { page_index: 0, start, end },
        &["Enhance the".to_string(), "health and".to_string()],
    );
    drop(document);

    match outcome {
        Ok(_) => panic!("a line drawn over a neighbour was written instead of refused"),
        Err(EditError::Refused(refusal)) => {
            println!("REFUSED [{}] {}", refusal.kind.code(), refusal.message);
            assert_eq!(refusal.kind.code(), "no_room", "the refusal is about the room, not the run");
            assert!(
                refusal.message.contains("widen the box") || refusal.message.contains("free some space"),
                "the refusal does not say how to get out of it: {}",
                refusal.message
            );
        }
        Err(other) => panic!("the wrong error: {other}"),
    }
    assert_eq!(sha(&path), before_sha, "a refusal must leave the file byte-identical");
    assert_eq!(Page::read(&path).text(), before_text, "a refusal must leave the text as it was");
}
