// Two deletions on one line: does the order they are applied in matter?
//
// The editor plans each call's range in the page as it is now and, until this change,
// counted a later range forward by the length of the earlier one. The engine takes a
// space with a deleted word, so that count is one short per deletion. This probe runs
// both ways on the real engine and prints what the page says.

use std::path::PathBuf;

use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document as Lopdf, Object, Stream};
use rustynotes_core::pdf::edit::{self, DeleteMode, RunTarget};
use rustynotes_core::pdf::text::extract_page_text;
use rustynotes_core::pdf::Document;

const LINE: &str = "Improving Access the second line";

fn build(path: &PathBuf) {
    let mut doc = Lopdf::with_version("1.5");
    let pages_id = doc.new_object_id();
    let program_id = doc.add_object(Stream::new(
        dictionary! {},
        std::fs::read("/workspace/rn/core/assets/LiberationSans-Regular.ttf").expect("face"),
    ));
    let descriptor_id = doc.add_object(dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => "LiberationSans",
        "Flags" => 32,
        "FontBBox" => vec![(-500).into(), (-300).into(), 1200.into(), 1000.into()],
        "ItalicAngle" => 0,
        "Ascent" => 905,
        "Descent" => -212,
        "CapHeight" => 729,
        "StemV" => 80,
        "FontFile2" => program_id,
    });
    let mut widths = Vec::new();
    for _ in 32..256 {
        widths.push(Object::Integer(600));
    }
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "TrueType",
        "BaseFont" => "LiberationSans",
        "Encoding" => "WinAnsiEncoding",
        "FirstChar" => 32,
        "LastChar" => 255,
        "Widths" => widths,
        "FontDescriptor" => descriptor_id,
    });
    let operations = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), 20.into()]),
        Operation::new("Td", vec![72.into(), 700.into()]),
        Operation::new("Tj", vec![Object::string_literal(LINE)]),
        Operation::new("ET", vec![]),
    ];
    let content = Content { operations };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap_or_default()));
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
    doc.save_to(&mut bytes).expect("serialise");
    std::fs::write(path, bytes).expect("write");
}

fn ranges(path: &PathBuf) -> (usize, usize, usize, usize) {
    let doc = Document::open(path).expect("open");
    let chars = edit::page_chars(doc.pdfium_document(), 0).expect("chars");
    let text: String = chars.iter().map(|c| c.text.clone()).collect();
    let access = text.find("Access").expect("Access");
    let the = text.find("the second").expect("the");
    (access, access + 6, the, the + 3)
}

fn delete(path: &PathBuf, ranges: &[(usize, usize)]) {
    for (start, end) in ranges {
        let doc = Document::open(path).expect("open");
        let (bytes, _) = edit::delete_ranges_mode(
            doc.pdfium_document(),
            path,
            0,
            &[RunTarget { page_index: 0, start: *start, end: *end }],
            DeleteMode::Empty,
        )
        .expect("delete");
        drop(doc);
        std::fs::write(path, bytes).expect("write");
    }
}

fn text_of(path: &PathBuf) -> String {
    let doc = Document::open(path).expect("open");
    let chars = edit::page_chars(doc.pdfium_document(), 0).expect("chars");
    chars.iter().map(|c| c.text.clone()).collect()
}

fn main() {
    /* From the end: the second word goes first, so the first range is still where it was. */
    let back = PathBuf::from("/tmp/delete-two-desc.pdf");
    build(&back);
    let (a0, a1, t0, t1) = ranges(&back);
    delete(&back, &[(t0, t1), (a0, a1)]);
    println!("DESCENDING {:?}", text_of(&back));

    /* From the front, counting forward by the word's own length - what the editor did. */
    let front = PathBuf::from("/tmp/delete-two-asc.pdf");
    build(&front);
    let (a0, a1, t0, t1) = ranges(&front);
    let shift = a1 - a0;
    delete(&front, &[(a0, a1), (t0 - shift, t1 - shift)]);
    println!("ASCENDING  {:?}", text_of(&front));
}
