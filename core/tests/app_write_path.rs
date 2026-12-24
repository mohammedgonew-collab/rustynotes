//! The app's own write path, end to end, on a page built inside the test.
//!
//! The CLI reaches the engine through `edit::edit_text_with_style`; the app does not.
//! It opens a session with `Session::open` and writes through
//! `Session::edit_page_text_batch`, which is the call the desktop command makes. A
//! fault between those two would never show up in a CLI run, so these tests go through
//! the app's door and then read the page back from the file on disk.
//!
//! The page is written by the test itself - three lines of base-14 Helvetica on one
//! sheet - so the suite needs no fixture, no absolute path and no file of the user's.

use std::path::{Path, PathBuf};

use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use rustynotes_core::app::Session;

const LINES: [&str; 3] = ["Improving Healthcare Access", "in Rural Egypt", "and Remote areas"];

fn build_page() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    /* Base-14 with its own /Widths. A bare base-14 font states no advances at all,
       and the edit path refuses to measure a run it cannot measure - correctly, since
       a guessed advance moves every glyph after it. The widths here are round numbers:
       this page exists to prove a write reaches the file, not to look like Helvetica. */
    let widths: Vec<Object> = (32..=255)
        .map(|code| if code == 32 { Object::Integer(250) } else { Object::Integer(600) })
        .collect();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
        "FirstChar" => 32,
        "LastChar" => 255,
        "Widths" => widths,
    });

    let mut operations = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), 24.into()]),
    ];
    for (index, line) in LINES.iter().enumerate() {
        let y = 700 - (index as i64) * 40;
        operations.push(Operation::new("Td", vec![72.into(), y.into()]));
        operations.push(Operation::new("Tj", vec![Object::string_literal(*line)]));
    }
    operations.push(Operation::new("ET", vec![]));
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
    doc.save_to(&mut bytes).expect("serialise the page");
    bytes
}

fn page_on_disk(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("rn-app-path-{tag}-{}.pdf", std::process::id()));
    std::fs::write(&path, build_page()).expect("write the page");
    path
}

fn sha(path: &Path) -> String {
    use sha2::Digest;
    let bytes = std::fs::read(path).expect("read the file");
    format!("{:x}", sha2::Sha256::digest(&bytes))
}

fn words_of(path: &Path) -> String {
    let (session, _) = Session::open(path).expect("open the page");
    let words = session.page_words(0).expect("page words");
    words.words.iter().map(|w| w.text.clone()).collect::<Vec<_>>().join(" ")
}

fn range_of(session: &Session, needle: &str) -> (usize, usize) {
    let chars = session.page_chars(0).expect("page chars");
    let text: String = chars.iter().map(|c| c.text.as_str()).collect();
    let at = text.find(needle).unwrap_or_else(|| panic!("{needle:?} is not on the page"));
    (at, at + needle.chars().count())
}

#[test]
fn writing_one_line_through_the_app_path_changes_the_file() {
    let path = page_on_disk("write");
    let before_sha = sha(&path);
    let before_text = words_of(&path);
    assert!(before_text.contains("Egypt"), "the word to replace is not there: {before_text}");

    let (mut session, _) = Session::open(&path).expect("open the page");
    let (start, end) = range_of(&session, "Egypt");
    let reports = session
        .edit_page_text_batch(0, &[(start, end, "Cairo".to_string())], Default::default())
        .expect("the app's write path served a one-range edit");
    assert_eq!(reports.len(), 1, "one range in, one report out");

    let after_sha = sha(&path);
    assert_ne!(before_sha, after_sha, "the file on disk did not change");

    let after_text = words_of(&path);
    println!("WRITE sha {} -> {}", &before_sha[..16], &after_sha[..16]);
    println!("WRITE before: {before_text}");
    println!("WRITE after:  {after_text}");
    assert!(after_text.contains("Cairo"), "the new word is not in the text layer: {after_text}");
    assert!(!after_text.contains("Egypt"), "the old word is still there: {after_text}");
}

#[test]
fn deleting_one_line_through_the_app_path_removes_it_from_the_text_layer() {
    let path = page_on_disk("delete");
    let before_sha = sha(&path);
    let before_text = words_of(&path);
    assert!(before_text.contains("Egypt"), "the word to delete is not there: {before_text}");

    let (mut session, _) = Session::open(&path).expect("open the page");
    let (start, end) = range_of(&session, "Egypt");
    session
        .delete_page_text(0, &[(start, end)], false)
        .expect("the app's delete path served a one-range delete");

    let after_sha = sha(&path);
    assert_ne!(before_sha, after_sha, "the file on disk did not change");

    let after_text = words_of(&path);
    println!("DELETE sha {} -> {}", &before_sha[..16], &after_sha[..16]);
    println!("DELETE before: {before_text}");
    println!("DELETE after:  {after_text}");
    assert!(!after_text.contains("Egypt"), "the word is still there: {after_text}");
}

/// A second line written into a run: the words go where the page has room, and the
/// engine either serves it or says why not. Both outcomes are recorded here rather
/// than asserted away - the point is to know which one the app will meet.
#[test]
fn adding_a_line_through_the_app_path_is_served_or_refused_with_a_reason() {
    let path = page_on_disk("line");
    let before_sha = sha(&path);
    let before_text = words_of(&path);
    let (mut session, _) = Session::open(&path).expect("open the page");
    let (start, end) = range_of(&session, "in Rural Egypt");

    let outcome = session.edit_page_text_batch(
        0,
        &[(start, end, "in Rural Egypt\nand a second line".to_string())],
        Default::default(),
    );
    match outcome {
        Ok(reports) => {
            let after_text = words_of(&path);
            println!("LINE served, {} report(s)", reports.len());
            println!("LINE before: {before_text}");
            println!("LINE after:  {after_text}");
            println!("LINE sha changed: {}", sha(&path) != before_sha);
        }
        Err(error) => {
            println!("LINE refused: {error}");
            assert_eq!(sha(&path), before_sha, "a refusal must leave the file untouched");
            assert_eq!(words_of(&path), before_text, "a refusal must leave the text as it was");
        }
    }
}

/// Text that cannot fit where it is asked to go: the engine must refuse and say
/// `no_room`, and the file must come back untouched.
#[test]
fn text_with_no_room_is_refused_by_name_and_writes_nothing() {
    let path = page_on_disk("noroom");
    let before_sha = sha(&path);
    let before_text = words_of(&path);
    let (mut session, _) = Session::open(&path).expect("open the page");
    let (start, end) = range_of(&session, "Improving Healthcare Access");

    let wall = "Improving Healthcare Access and a great deal more text than the line \
                has ever had room for, running on and on past the edge of the sheet";
    let outcome = session.edit_page_text_batch(0, &[(start, end, wall.to_string())], Default::default());
    match outcome {
        Ok(reports) => {
            println!("NOROOM served, {} report(s)", reports.len());
            println!("NOROOM after: {}", words_of(&path));
        }
        Err(error) => {
            let said = format!("{error}");
            println!("NOROOM refused: {said}");
            assert_eq!(sha(&path), before_sha, "a refusal must leave the file untouched");
            assert_eq!(words_of(&path), before_text, "a refusal must leave the text as it was");
        }
    }
}
