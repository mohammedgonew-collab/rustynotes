//! The word gap after an edited word survives the edit.
//!
//! The page's word gaps are real space glyphs, which is what the handouts this app was
//! built for carry. Replacing a word with a shorter one has to leave the space after it
//! a space, sitting where the word now ends. The bug this holds down wrote a negative
//! TJ kern that opened a hole the width of the letters that left the word: the space
//! glyph was pushed away from the word, PDFium stopped reading it as a space, and the
//! page came back as "Rejothe" - one word, a character gone, with no refusal and no
//! warning. The hole is visible on the page too, so this reads the glyph boxes back
//! rather than trusting the numbers in the report.

mod common;

use common::{build_page, page_on_disk};
use rustynotes_core::pdf::edit::{self, PageChar, RunTarget};
use rustynotes_core::pdf::Document as OpenDocument;

const LINE: &str = "Rejoin the rest of the bowel so food continues as normal.";
const WANTED: &str = "Rejo the rest of the bowel so food continues as normal.";

/// Edits `word` into `replacement` on a page whose gaps are space glyphs, and returns
/// the page's characters as the reader gets them back.
fn chars_after_edit(word: &str, replacement: &str, tag: &str) -> Vec<PageChar> {
    let path = page_on_disk(tag, build_page(Some((LINE, 72.0, 660.0))));
    let document = OpenDocument::open(&path).expect("open the page");
    let chars = edit::page_chars(document.pdfium_document(), 0).expect("page chars");
    /* The word as the page's characters spell it: one entry per character the reader
       reports, and the range handed back is the one the text layer indexes, which is
       what a selection in the app is. Counting characters in the joined string instead
       would drift by one wherever the page reports a character with no text of its
       own - a synthetic line break - and a range one place off is the range that takes
       the space after the word with it. */
    let mut hay: Vec<char> = Vec::new();
    let mut positions: Vec<usize> = Vec::new();
    for (index, c) in chars.iter().enumerate() {
        if let Some(ch) = c.text.chars().next() {
            hay.push(ch);
            positions.push(index);
        }
    }
    let want: Vec<char> = word.chars().collect();
    let at = (0..=hay.len() - want.len())
        .find(|&i| hay[i..i + want.len()] == want[..])
        .expect("the word is on the page");
    let start = chars[positions[at]].index;
    let end = chars[positions[at + want.len() - 1]].index + 1;
    let outcome = edit::edit_text(
        document.pdfium_document(),
        &path,
        RunTarget { page_index: 0, start, end },
        replacement,
    )
    .expect("the edit is served");
    drop(document);

    let result = std::env::temp_dir().join(format!("rn-word-gap-{tag}-{}.pdf", std::process::id()));
    std::fs::write(&result, &outcome.bytes).expect("save the edit");
    let edited = OpenDocument::open(&result).expect("open the result");
    edit::page_chars(edited.pdfium_document(), 0).expect("the result's chars")
}

/// The line still reads as two words, and the word after the edit sits one space
/// behind it - not a hole the width of the letters that left the word.
fn assert_the_gap_survived(chars: &[PageChar]) {
    let text: String = chars.iter().map(|c| c.text.as_str()).collect();
    assert!(
        text.contains(WANTED),
        "the line lost the space after the edited word: {text:?}"
    );
    assert!(!text.contains("Rejothe"), "the words ran together: {text:?}");

    let at = (0..chars.len())
        .find(|&i| {
            i + 6 < chars.len()
                && chars[i].text == "R"
                && chars[i + 1].text == "e"
                && chars[i + 2].text == "j"
                && chars[i + 3].text == "o"
                && chars[i + 5].text == "t"
                && chars[i + 6].text == "h"
        })
        .expect("the edited word and the word after it are on the page");
    let word_end = chars[at + 3].bbox[2];
    let next_start = chars[at + 5].bbox[0];
    let gap = next_start - word_end;
    let size = chars[at + 3].font_size;
    /* One space is a quarter to a third of an em; the hole the negative kern opened is
       three quarters of an em more than that, so half an em tells them apart. */
    assert!(
        gap < 0.5 * size,
        "the word after the edit sits {gap:.2}pt behind it, at {size}pt: the gap is not one space"
    );
}

/// The word alone: the space after it is not in the requested range, so it must still be
/// on the page when the edit is done.
#[test]
fn a_shorter_replacement_keeps_the_space_after_it() {
    let chars = chars_after_edit("Rejoin", "Rejo", "six");
    assert_the_gap_survived(&chars);
}

/// The word and the space after it: the caller named the space, so the page's own space
/// code goes with the word and the space in the new text takes its place. Left in place,
/// the page keeps its space and the new text puts another beside it, and a selection that
/// had one space comes back with two.
#[test]
fn a_request_that_names_the_space_does_not_add_a_second_one() {
    let chars = chars_after_edit("Rejoin ", "Rejo ", "seven");
    assert_the_gap_survived(&chars);
}
