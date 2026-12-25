//! Edit, save, then edit what was just written.
//!
//! The second click used to resolve to the run that was there before the first save, so
//! the second write landed over the text the user had just typed. This runs the sequence
//! the app runs - write, read the page's words again, find the new word, write over it -
//! and checks that the second write lands on the new text and leaves the rest alone.

mod common;

use common::{build_page, page_on_disk};
use rustynotes_core::app::Session;
use rustynotes_core::pdf::edit::EditStyle;

const LINE: &str = "Rejoin the rest of the bowel so food continues as normal.";

fn range_of(session: &Session, word: &str) -> (usize, usize) {
    let chars = session.page_chars(0).expect("page chars");
    let text: String = chars.iter().map(|c| c.text.as_str()).collect();
    let at = text.find(word).unwrap_or_else(|| panic!("{word:?} is not on the page: {text:?}"));
    (at, at + word.chars().count())
}

#[test]
fn the_second_edit_lands_on_the_text_the_first_one_wrote() {
    let path = page_on_disk("edit-save-edit", build_page(Some((LINE, 72.0, 660.0))));
    let (mut session, _) = Session::open(&path).expect("open the page");

    let (start, end) = range_of(&session, "Rejoin");
    session
        .edit_page_text_batch(0, &[(start, end, "Rejo".to_owned())], EditStyle::default())
        .expect("the first write is served");

    let words = session.page_words(0).expect("the page's words");
    let joined: String = words
        .words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        joined.contains("Rejo") && !joined.contains("Rejoin"),
        "the words did not follow the write: {joined}"
    );

    let (start, end) = range_of(&session, "Rejo");
    session
        .edit_page_text_batch(0, &[(start, end, "Rejx".to_owned())], EditStyle::default())
        .expect("the second write is served");

    let chars = session.page_chars(0).expect("page chars after the second write");
    let text: String = chars.iter().map(|c| c.text.as_str()).collect();
    assert!(
        text.contains("Rejx the rest of the bowel"),
        "the second write did not land on the new text: {text:?}"
    );
    assert!(
        !text.contains("RejoRejx") && !text.contains("RejxRejo"),
        "the two writes were both left on the page: {text:?}"
    );
}
