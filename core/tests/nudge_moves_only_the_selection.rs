//! A nudge moves the text he pointed at, and nothing else on the page.

mod common;

use common::{baseline_of, build_page, page_on_disk, Page, PITCH};
use rustynotes_core::pdf::edit::{self, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

#[test]
fn a_nudged_line_moves_and_its_neighbour_does_not() {
    /* Two lines, each its own text object: the unit that moves is the block, so this
       is the case where the line he picked travels and the one under it stays. (A
       paragraph drawn as one block is the other case, refused below.) */
    let path = page_on_disk("nudge", build_two_blocks_page());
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

/// A paragraph the page draws as one block: one text object, the second line stepped
/// down with `Td`. That is how his exported slides carry a bulleted paragraph, and
/// nudging one of its lines would take the whole thing.
fn build_one_block_page() -> Vec<u8> {
    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, Document as Pdf, Object, Stream};

    let mut doc = Pdf::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font = common::add_face(&mut doc, "LiberationSans", common::FACE);
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), common::SIZE.into()]),
            Operation::new("Td", vec![72.into(), 700.into()]),
            Operation::new("Tj", vec![Object::string_literal("First line of the paragraph")]),
            Operation::new("Td", vec![0.into(), (-common::PITCH).into()]),
            Operation::new("Tj", vec![Object::string_literal("Second line of the paragraph")]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap_or_default()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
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
    doc.save_to(&mut bytes).expect("serialise");
    bytes
}


/// Two lines, each in its own text object, so they are two blocks.
fn build_two_blocks_page() -> Vec<u8> {
    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, Document as Pdf, Object, Stream};

    let mut doc = Pdf::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font = common::add_face(&mut doc, "LiberationSans", common::FACE);
    let line = |text: &str, y: f64| {
        Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), common::SIZE.into()]),
                Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 72.into(), Object::Real(y)]),
                Operation::new("Tj", vec![Object::string_literal(text)]),
                Operation::new("ET", vec![]),
            ],
        }
    };
    let first = doc.add_object(Stream::new(dictionary! {}, line("Enhance the health and", 700.0).encode().unwrap_or_default()));
    let second = doc.add_object(Stream::new(dictionary! {}, line("Second line", 700.0 - common::PITCH).encode().unwrap_or_default()));
    let content_id = doc.add_object(Stream::new(dictionary! {}, {
        let mut ops = Vec::new();
        ops.extend(line("Enhance the health and", 700.0).operations);
        ops.extend(line("Second line", 700.0 - common::PITCH).operations);
        Content { operations: ops }.encode().unwrap_or_default()
    }));
    let _ = (first, second);
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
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
    doc.save_to(&mut bytes).expect("serialise");
    bytes
}

#[test]
fn a_paragraph_drawn_as_one_block_is_refused_whole() {
    let path = page_on_disk("nudge-paragraph", build_one_block_page());
    let before = Page::read(&path);
    let (start, end) = before.range("First line of the paragraph");
    let document = OpenDocument::open(&path).expect("open the page");
    let result = edit::nudge_text(
        document.pdfium_document(),
        &path,
        0,
        &[RunTarget { page_index: 0, start, end }],
        0.0,
        -4.0,
    );
    match result {
        Err(rustynotes_core::pdf::edit::EditError::Refused(refusal)) => {
            let text = refusal.to_string();
            assert!(
                text.contains("one block of 2 lines"),
                "the refusal should name how many lines would come along, got {text:?}"
            );
        }
        other => panic!("a paragraph nudged by one line must be refused, got {other:?}"),
    }
}
