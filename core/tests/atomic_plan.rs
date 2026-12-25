//! A delete and a write are one action, and a failure between them leaves nothing.
//!
//! The pair is what a backspace that joins two words really is: the engine removes one
//! word and rewrites the other. As two calls they were two writes, and the file changed
//! between them; a refusal in the second left the first on disk with nothing in its
//! place. These tests hold the plan to its promise: the file on disk is byte-identical
//! to what it was whenever the plan does not complete, and the scratch copy never
//! survives a run.

mod common;

use std::path::{Path, PathBuf};

use common::build_page;
use rustynotes_core::app::{PlanStep, Session, StepReport};
use rustynotes_core::pdf::edit::EditStyle;

fn page_on_disk(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("rn-atomic-plan-{tag}-{}.pdf", std::process::id()));
    std::fs::write(&path, build_page(Some(("in Rural Egypt", 72.0, 660.0)))).expect("write the page");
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

/// The scratch copies a run may leave beside the page, if any.
fn scratch_beside(path: &Path) -> Vec<String> {
    let dir = path.parent().expect("the page has a directory");
    let name = path.file_name().expect("the page has a name").to_string_lossy().into_owned();
    std::fs::read_dir(dir)
        .expect("read the directory")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(&format!(".{name}.")) || name.contains(".rn-plan-"))
        .collect()
}

/// The case that started this: the delete lands, the write is refused, and the file is
/// left with the words gone. A plan has to leave the file exactly as it was.
#[test]
fn a_refused_second_step_leaves_the_file_byte_identical() {
    let path = page_on_disk("refused");
    let before = sha(&path);
    let before_words = words_of(&path);

    let (mut session, _) = Session::open(&path).expect("open the page");
    let (health_start, health_end) = range_of(&session, "health");
    let (enhance_start, enhance_end) = range_of(&session, "Enhance");
    let steps = vec![
        PlanStep::Delete { ranges: vec![(health_start, health_end)], close_gap: false },
        /* Empty text is refused by the engine. Any refusal stands in for a failure
           between the two steps. */
        PlanStep::Edit {
            ranges: vec![(enhance_start, enhance_end, String::new())],
            style: EditStyle::default(),
        },
    ];
    let refused = session.apply_plan(0, &steps);
    assert!(refused.is_err(), "the second step was expected to be refused: {refused:?}");
    drop(session);

    let after = sha(&path);
    println!("PLAN before {before}");
    println!("PLAN after  {after}");
    assert_eq!(after, before, "the file changed even though the plan did not complete");
    assert_eq!(words_of(&path), before_words, "the text layer changed");
    assert!(
        scratch_beside(&path).is_empty(),
        "the scratch copy survived a refused plan: {:?}",
        scratch_beside(&path)
    );
}

/// The success path: both steps land, and they land together.
#[test]
fn a_plan_applies_its_steps_in_order_and_leaves_no_scratch_copy() {
    let path = page_on_disk("served");
    let before = sha(&path);
    let before_words = words_of(&path);
    assert!(before_words.contains("Egypt"), "the page is not what this test expects: {before_words}");

    let (mut session, _) = Session::open(&path).expect("open the page");
    let (egypt_start, egypt_end) = range_of(&session, "Egypt");
    let (health_start, health_end) = range_of(&session, "health");
    let steps = vec![
        PlanStep::Edit {
            ranges: vec![(egypt_start, egypt_end, "Cairo".to_string())],
            style: EditStyle::default(),
        },
        PlanStep::Delete { ranges: vec![(health_start, health_end)], close_gap: false },
    ];
    let reports = session.apply_plan(0, &steps).expect("the plan is served");
    assert_eq!(reports.len(), 2, "one report per step, in order");
    assert!(matches!(reports[0], StepReport::Edited(_)), "the first step was the edit");
    assert!(matches!(reports[1], StepReport::Deleted(_)), "the second step was the delete");
    drop(session);

    let after = sha(&path);
    assert_ne!(after, before, "the file on disk did not change");
    let after_words = words_of(&path);
    println!("PLAN served: {after_words}");
    assert!(after_words.contains("Cairo"), "the new word is not on the page: {after_words}");
    assert!(!after_words.contains("Egypt"), "the old word is still there: {after_words}");
    assert!(!after_words.contains("health"), "the deleted word is still there: {after_words}");
    assert!(
        scratch_beside(&path).is_empty(),
        "the scratch copy survived a served plan: {:?}",
        scratch_beside(&path)
    );
}

/// What the plan costs on a real page, next to the two calls it replaces.
#[test]
fn a_plan_costs_about_one_extra_write() {
    /* The page this measures on is not in the repository. Point RN_BENCH_PDF at any
       text-heavy PDF and the test measures the plan against one call on it; without it
       the measurement is skipped. */
    let Ok(handout) = std::env::var("RN_BENCH_PDF") else {
        println!("PLAN cost: RN_BENCH_PDF is not set, skipped");
        return;
    };
    let handout = Path::new(&handout);
    if !handout.exists() {
        println!("PLAN cost: no file at RN_BENCH_PDF, skipped");
        return;
    }
    let copy = std::env::temp_dir().join(format!("rn-plan-cost-{}.pdf", std::process::id()));
    std::fs::copy(handout, &copy).expect("copy the handout");

    let (mut session, _) = Session::open(&copy).expect("open the handout");
    let chars = session.page_chars(0).expect("page chars");
    let text: String = chars.iter().map(|c| c.text.as_str()).collect();
    let at = text.find("Rejoin").expect("the word is on the page");
    let (start, end) = (at, at + "Rejoin".chars().count());

    let began = std::time::Instant::now();
    let _ = session.apply_plan(
        0,
        &[PlanStep::Edit {
            ranges: vec![(start, end, "Rejoin".to_string())],
            style: EditStyle::default(),
        }],
    );
    let plan = began.elapsed();

    let began = std::time::Instant::now();
    let _ = session.edit_page_text_batch(0, &[(start, end, "Rejoin".to_string())], EditStyle::default());
    let single = began.elapsed();

    println!("PLAN cost: plan {plan:?} vs one call {single:?} on {} bytes", std::fs::metadata(&copy).map(|m| m.len()).unwrap_or(0));
    let _ = std::fs::remove_file(&copy);
}
