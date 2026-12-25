//! After a write, the words the app reads back are the words the file now has.
//!
//! The editor opens on a word a click resolved to, so a model left describing the page
//! as it was before the write is how his own new text became uneditable: the click kept
//! landing on the run that used to be there. This reads the words back through the same
//! call the front end uses.

mod common;

use common::{build_page, page_on_disk};
use rustynotes_core::app::Session;
use rustynotes_core::pdf::edit::EditStyle;

const LINE: &str = "Rejoin the rest of the bowel so food continues as normal.";

#[test]
fn the_words_are_the_file_after_a_write() {
    let path = page_on_disk("model-after-write", build_page(Some((LINE, 72.0, 660.0))));
    let (mut session, _) = Session::open(&path).expect("open the page");

    let before = session.page_words(0).expect("the page's words");
    let before_text: String = before
        .words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(before_text.contains("Rejoin"), "the word is on the page: {before_text}");

    let chars = session.page_chars(0).expect("page chars");
    let text: String = chars.iter().map(|c| c.text.as_str()).collect();
    let at = text.find("Rejoin").expect("the word is on the page");
    let (start, end) = (at, at + "Rejoin".chars().count());
    session
        .edit_page_text_batch(0, &[(start, end, "Rejo".to_owned())], EditStyle::default())
        .expect("the write is served");

    let after = session.page_words(0).expect("the page's words after the write");
    let after_text: String = after
        .words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        after_text.contains("Rejo") && !after_text.contains("Rejoin"),
        "the words still describe the page before the write: {after_text}"
    );
}
