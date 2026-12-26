//! What a gap-close is allowed to move text into.
//!
//! Deleting a line and closing the gap moves the text below it up into the space the line
//! occupied. The question these tests ask is the only one that matters for a page: would
//! the text land on something that is painted there. A footer far below the paragraph, or
//! the background a slide is drawn on, is not in the way; a bar inside the space the line
//! leaves is.

mod common;

use common::{add_face, page_on_disk, widths, Page, FACE, SIZE};
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use rustynotes_core::pdf::edit::{self, DeleteMode, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

const LINE1: &str = "Enhance the health and";
const LINE2: &str = "wealth of the nation";
const LINE3: &str = "Below stays here";

/// What is painted besides the text: a rectangle given as (x, y, width, height).
#[derive(Clone, Copy)]
enum Paint {
    None,
    /// Drawn before the text, as a slide's background is.
    Background(f32, f32, f32, f32),
    /// Drawn after the text, as a bar or a panel is.
    Over(f32, f32, f32, f32),
}

fn page(paint: Paint) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = add_face(&mut doc, "LiberationSans", FACE);
    let _ = widths();

    let mut operations = Vec::new();
    if let Paint::Background(x, y, w, h) = paint {
        operations.push(Operation::new("q", vec![]));
        operations.push(Operation::new(
            "re",
            vec![x.into(), y.into(), w.into(), h.into()],
        ));
        operations.push(Operation::new(
            "rg",
            vec![0.9.into(), 0.95.into(), 1.0.into()],
        ));
        operations.push(Operation::new("f", vec![]));
        operations.push(Operation::new("Q", vec![]));
    }
    /* One text block per line, the way a page written line by line has them: a gap-close
       moves the blocks below the deleted line, and a page drawn as one block cannot be
       moved line by line at all. */
    for (text, y) in [
        (LINE1, 700.0),
        (LINE2, 700.0 - common::PITCH),
        (LINE3, 700.0 - 2.0 * common::PITCH),
    ] {
        operations.push(Operation::new("BT", vec![]));
        operations.push(Operation::new("Tf", vec!["F1".into(), SIZE.into()]));
        operations.push(Operation::new(
            "Tm",
            vec![1.into(), 0.into(), 0.into(), 1.into(), Object::Real(72.0), Object::Real(y)],
        ));
        operations.push(Operation::new("Tj", vec![Object::string_literal(text)]));
        operations.push(Operation::new("ET", vec![]));
    }
    if let Paint::Over(x, y, w, h) = paint {
        operations.push(Operation::new("q", vec![]));
        operations.push(Operation::new(
            "re",
            vec![x.into(), y.into(), w.into(), h.into()],
        ));
        operations.push(Operation::new(
            "rg",
            vec![1.0.into(), 0.8.into(), 0.2.into()],
        ));
        operations.push(Operation::new("f", vec![]));
        operations.push(Operation::new("Q", vec![]));
    }

    let content = Content { operations };
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        content.encode().unwrap_or_default(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
        "Contents" => content_id,
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).expect("serialise the page");
    bytes
}

/// Deletes the first line and closes the gap; returns (lines moved, the reason if refused).
fn close(tag: &str, paint: Paint) -> (usize, Option<String>) {
    let path = page_on_disk(tag, page(paint));
    let before = Page::read(&path);
    let (start, end) = before.range(LINE1);
    let document = OpenDocument::open(&path).expect("open the page");
    let (bytes, reports) = edit::delete_ranges_mode(
        document.pdfium_document(),
        &path,
        0,
        &[RunTarget { page_index: 0, start, end }],
        DeleteMode::CloseGap,
    )
    .expect("the delete ran");
    drop(document);
    std::fs::write(&path, &bytes).expect("save the rewrite");
    let after = Page::read(&path);
    println!("{tag}: after {:?}", after.text());
    let moved = reports.iter().map(|r| r.lines_shifted).sum();
    (moved, reports.first().and_then(|r| r.reason.clone()))
}

#[test]
fn a_bar_in_the_space_the_line_leaves_stops_the_gap_closing() {
    /* A bar drawn over the line's own band, painted after the text: the text below would
       be moved onto it. */
    let (moved, reason) = close("gap-over", Paint::Over(72.0, 698.0, 200.0, 12.0));
    assert_eq!(moved, 0, "the text was moved onto a bar painted after it");
    assert!(reason.is_some(), "the refusal did not say why");
}

#[test]
fn a_footer_far_below_the_paragraph_does_not_stop_it() {
    /* His slides: a footer band at the bottom of the sheet, nowhere near the paragraph. */
    let (moved, reason) = close("gap-footer", Paint::Over(0.0, 24.0, 612.0, 18.0));
    assert!(moved > 0, "the gap was not closed with a footer far below: {reason:?}");
    assert!(reason.is_none(), "the gap was closed but still explained: {reason:?}");
}

#[test]
fn a_background_the_text_is_drawn_on_does_not_stop_it() {
    /* The sheet's own background, painted before the text: the text sits on top of it. */
    let (moved, reason) = close("gap-background", Paint::Background(0.0, 0.0, 612.0, 792.0));
    assert!(moved > 0, "the gap was not closed on a page with a background: {reason:?}");
    assert!(reason.is_none(), "the gap was closed but still explained: {reason:?}");
}

#[test]
fn the_lines_below_come_up_by_one_line() {
    let path = page_on_disk("gap-pitch", page(Paint::None));
    let before = Page::read(&path);
    let (start, end) = before.range(LINE1);
    let first_before = before.boxes(LINE2);
    let second_before = before.boxes(LINE3);
    let document = OpenDocument::open(&path).expect("open the page");
    let (bytes, reports) = edit::delete_ranges_mode(
        document.pdfium_document(),
        &path,
        0,
        &[RunTarget { page_index: 0, start, end }],
        DeleteMode::CloseGap,
    )
    .expect("the delete ran");
    drop(document);
    std::fs::write(&path, &bytes).expect("save the rewrite");
    let after = Page::read(&path);
    /* Both lines below the deleted one move: the page closes up by a line, it does not
       leave the first line behind. */
    assert_eq!(reports[0].lines_shifted, 2, "the lines below did not move");
    let first_after = after.boxes(LINE2);
    let second_after = after.boxes(LINE3);
    let pitch = common::PITCH as f32;
    /* Larger y is higher on the sheet, so coming up is a bigger baseline. */
    let moved_by = common::baseline_of(&first_after) - common::baseline_of(&first_before);
    let second_by = common::baseline_of(&second_after) - common::baseline_of(&second_before);
    println!("first line moved {moved_by:.2} second {second_by:.2} pitch {pitch:.2}");
    assert!(
        (moved_by - pitch).abs() < 1.0,
        "the first line below moved {moved_by:.2} instead of {pitch:.2}"
    );
    assert!(
        (second_by - pitch).abs() < 1.0,
        "the second line below moved {second_by:.2} instead of {pitch:.2}"
    );
}

#[test]
fn a_bar_below_the_deleted_line_stops_the_gap_closing() {
    /* A panel drawn around the paragraph under the deleted line, the way his handouts
       draw every box. Nothing is painted in the space the line itself leaves, but the
       text below would come up beside the panel instead of inside it, so the close is
       refused and the space is left empty. */
    let (moved, reason) = close("gap-below", Paint::Over(60.0, 628.0, 420.0, 44.0));
    assert_eq!(
        moved, 0,
        "the text below was moved across a bar drawn under the line: {reason:?}"
    );
    assert!(reason.is_some(), "the refusal did not say why");
}

#[test]
fn a_refused_close_leaves_the_text_below_where_it_was() {
    let path = page_on_disk("gap-below-still", page(Paint::Over(60.0, 628.0, 420.0, 44.0)));
    let before = Page::read(&path);
    let (start, end) = before.range(LINE1);
    let third_before = common::baseline_of(&before.boxes(LINE3));
    let document = OpenDocument::open(&path).expect("open the page");
    let (bytes, reports) = edit::delete_ranges_mode(
        document.pdfium_document(),
        &path,
        0,
        &[RunTarget { page_index: 0, start, end }],
        DeleteMode::CloseGap,
    )
    .expect("the delete ran");
    drop(document);
    std::fs::write(&path, &bytes).expect("save the rewrite");
    let after = Page::read(&path);
    let third_after = common::baseline_of(&after.boxes(LINE3));
    println!("third line before {third_before:.2} after {third_after:.2}");
    assert!(
        (third_after - third_before).abs() < 0.5,
        "the text below moved by {:.2} on a close that was refused",
        third_after - third_before
    );
    assert!(
        !after.text().contains(LINE1),
        "the deleted line is still on the page: {:?}",
        after.text()
    );
    assert_eq!(reports[0].shift, 0.0, "a refused close still reported a shift");
}

#[test]
fn the_refusal_says_in_words_what_stopped_it() {
    let (_, reason) = close("gap-below-words", Paint::Over(60.0, 628.0, 420.0, 44.0));
    let reason = reason.expect("the close was refused without a reason");
    println!("reason: {reason}");
    assert!(
        reason.contains("drawn on the page"),
        "the reason does not say what was in the way: {reason}"
    );
    assert!(
        reason.contains("left empty"),
        "the reason does not say what happened to the space: {reason}"
    );
    assert!(
        !reason.contains('[') && !reason.contains('_') && !reason.to_lowercase().contains("error"),
        "the reason reads like a code, not a sentence: {reason}"
    );
}

#[test]
fn a_line_that_only_passes_over_paint_still_closes() {
    /* A rule below the last line of the paragraph. The text passes over it on the way
       up but lands in clear space, which is what closing a gap is: the room a line left
       is empty, so moving into it is safe even when there is a drawing under the column. */
    let (moved, reason) = close("gap-passed", Paint::Over(60.0, 620.0, 420.0, 8.0));
    assert!(moved > 0, "the gap was not closed over a rule the text only passes: {reason:?}");
    assert!(reason.is_none(), "the gap was closed but still explained: {reason:?}");
}

#[test]
fn a_line_landing_touching_paint_is_refused() {
    /* The third line comes up to 669.76..689.76. A bar at 691..693 leaves it 1.2pt of
       air, less than the margin a printed line needs, so the close is refused rather
       than squeezing the line onto the rule. */
    let (moved, reason) = close("gap-squeeze", Paint::Over(60.0, 691.0, 420.0, 2.0));
    assert_eq!(moved, 0, "the text was squeezed onto a rule it lands touching");
    assert!(reason.is_some(), "the refusal did not say why");
}

#[test]
fn a_line_dragged_out_of_its_frame_is_refused() {
    /* A panel drawn behind the last line of the paragraph. The line lands in clear space,
       so nothing would be drawn over - but it would leave the panel that framed it, which
       is the running footer case on his handouts: the box stays and the text moves out. */
    let (moved, reason) = close("gap-frame", Paint::Over(60.0, 635.0, 420.0, 25.0));
    assert_eq!(moved, 0, "the text was dragged out of the panel it sat in");
    assert!(reason.is_some(), "the refusal did not say why");
}
