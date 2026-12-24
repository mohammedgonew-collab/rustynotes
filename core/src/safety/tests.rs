//! Tests for the version store.
//!
//! The store keeps process-wide state, so these run one at a time. `core/.cargo/config.toml`
//! sets `RUST_TEST_THREADS=1` for that reason, so a plain `cargo test` already runs them
//! one at a time; passing `--test-threads` by hand breaks them, because a test that
//! reconfigures the store or starts a session takes the ground out from under whichever
//! test is running beside it. Every test points the store at its own folder first, so
//! nothing here touches the real app data folder.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Once;

use lopdf::{dictionary, Document, Object, Stream};

use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> std::io::Result<Self> {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!(
            "rustynotes_safety_{}_{}_{}",
            std::process::id(),
            label,
            seq
        ));
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Points the store at a fresh folder and starts from the default policy.
fn store(dir: &TempDir) -> PathBuf {
    let root = dir.join("versions");
    configure(&root);
    configure_policy(Policy::DEFAULT);
    begin_session();
    root
}

/// A three-page PDF with a real text layer, built the way the page tests build one.
fn build_pdf(pages: usize) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let font = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    });
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for index in 0..pages {
        let content = doc.add_object(Stream::new(
            dictionary! {},
            format!("BT /F1 18 Tf 72 720 Td (Page {index}) Tj ET").into_bytes(),
        ));
        let page = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => Object::Reference(pages_id),
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! {
                "Font" => dictionary! { "F1" => Object::Reference(font) },
            },
            "Contents" => Object::Reference(content),
        });
        kids.push(Object::Reference(page));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => pages as i64,
        }),
    );
    let catalog = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => Object::Reference(pages_id),
    });
    doc.trailer.set("Root", Object::Reference(catalog));

    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).expect("fixture saves");
    bytes
}

/// The library the app loads at runtime, so the page tools and text edits can run.
static PDFIUM: Once = Once::new();

fn bind_pdfium() {
    PDFIUM.call_once(|| {
        if env::var_os("PDFIUM_DLL").is_some() {
            return;
        }
        for candidate in [
            "/tmp/pdfium/lib/libpdfium.so",
            "/workspace/pdfium/lib/libpdfium.so",
        ] {
            if Path::new(candidate).exists() {
                env::set_var("PDFIUM_DLL", candidate);
                return;
            }
        }
    });
}

fn write_pdf(path: &Path, pages: usize) -> TestResult {
    fs::write(path, build_pdf(pages))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Names and dates
// ---------------------------------------------------------------------------

#[test]
fn dates_round_trip() {
    assert_eq!(iso_for(0), "1970-01-01T00:00:00Z");
    assert_eq!(stamp_for(0), "19700101T000000Z");

    // 2026-12-22T23:41:07Z, the moment this module was written.
    let unix = days_from_civil(2026, 12, 22) * 86_400 + 23 * 3_600 + 41 * 60 + 7;
    assert_eq!(iso_for(unix as u64), "2026-12-22T23:41:07Z");
    assert_eq!(unix_from_stamp("20261222T234107Z"), Some(unix as u64));

    // A leap day, because the month arithmetic is where this usually breaks.
    let leap = days_from_civil(2024, 2, 29) * 86_400;
    assert_eq!(iso_for(leap as u64), "2024-02-29T00:00:00Z");
    assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));

    for stamp in ["19991231T235959Z", "20200101T000000Z", "20300101T000000Z"] {
        let seconds = unix_from_stamp(stamp).expect("a stamp parses");
        assert_eq!(stamp_for(seconds), stamp);
    }
}

#[test]
fn a_long_name_is_shortened_and_keeps_its_extension() {
    let long = format!("{}.pdf", "a".repeat(300));
    let short = shorten(&long);
    assert!(short.chars().count() <= MAX_NAME_CHARS);
    assert!(short.ends_with(".pdf"));
    assert_eq!(shorten("Cardio-Lecture-3.pdf"), "Cardio-Lecture-3.pdf");
}

#[test]
fn the_store_folder_names_the_file_and_its_path() {
    let dir = TempDir::new("folders").expect("temp dir");
    let root = store(&dir);
    let one = dir_for(&root, Path::new("/handouts/Cardio/Cardio-Lecture-3.pdf"));
    let two = dir_for(&root, Path::new("/handouts/Resp/Resp-Lecture-3.pdf"));
    let same_name = dir_for(&root, Path::new("/handouts/Neuro/Cardio-Lecture-3.pdf"));
    let name = one.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("Cardio-Lecture-3-"), "{name}");
    assert_ne!(one, two);
    // Same file name, different folder: still two stores.
    assert_ne!(one, same_name);
}

// ---------------------------------------------------------------------------
// Taking a copy
// ---------------------------------------------------------------------------

#[test]
fn a_copy_is_taken_once_per_session() -> TestResult {
    let dir = TempDir::new("once").expect("temp dir");
    let root = store(&dir);
    let handout = dir.join("Cardio-Lecture-3.pdf");
    fs::write(&handout, b"the original")?;

    let first = guard(&handout)?.expect("the first write copies the file aside");
    assert_eq!(fs::read_to_string(&first.path)?, "the original");
    assert!(first.id.ends_with("Cardio-Lecture-3.pdf"), "{}", first.id);
    assert!(first.path.starts_with(root.to_string_lossy().as_ref()));

    // The same session does not copy it again, however many writes follow.
    assert!(guard(&handout)?.is_none());
    assert!(guard(&handout)?.is_none());
    assert_eq!(versions_for(&handout)?.len(), 1);

    // A new session - a document opened again - copies what is there now.
    fs::write(&handout, b"after the first session")?;
    begin_session();
    let second = guard(&handout)?.expect("a new session copies again");
    assert_eq!(fs::read_to_string(&second.path)?, "after the first session");
    let versions = versions_for(&handout)?;
    assert_eq!(versions.len(), 2);
    // Newest first.
    assert_eq!(versions[0].id, second.id);
    Ok(())
}

#[test]
fn a_file_that_is_not_there_yet_is_not_copied() -> TestResult {
    let dir = TempDir::new("missing").expect("temp dir");
    let _root = store(&dir);
    let output = dir.join("rotated.pdf");
    assert!(guard(&output)?.is_none());
    assert!(versions_for(&output)?.is_empty());
    Ok(())
}

#[test]
fn the_newest_five_copies_of_a_file_are_kept() -> TestResult {
    let dir = TempDir::new("retention").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    fs::write(&handout, b"version 0")?;

    let mut written = Vec::new();
    for round in 0..8 {
        begin_session();
        let kept = guard(&handout)?.expect("each session copies once");
        assert_eq!(fs::read_to_string(&kept.path)?, format!("version {round}"));
        written.push(kept.id);
        fs::write(&handout, format!("version {}", round + 1))?;
    }

    let versions = versions_for(&handout)?;
    assert_eq!(versions.len(), DEFAULT_KEEP_PER_FILE);
    // The five most recent are the ones left, newest first.
    let expected: Vec<String> = written.iter().rev().take(5).cloned().collect();
    let got: Vec<String> = versions.iter().map(|version| version.id.clone()).collect();
    assert_eq!(got, expected);
    // The deleted ones are gone from the disk, digest sidecars and all.
    for old in &written[..3] {
        assert!(!versions.iter().any(|version| &version.id == old));
    }
    let folder = Path::new(&versions[0].path)
        .parent()
        .expect("a copy has a folder");
    let mut files_on_disk = 0;
    for entry in fs::read_dir(folder)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".sha256") && !name.ends_with(".meta") && name != "source.txt" {
            files_on_disk += 1;
        }
    }
    assert_eq!(files_on_disk, DEFAULT_KEEP_PER_FILE);
    Ok(())
}

#[test]
fn the_store_stays_under_its_size_cap() -> TestResult {
    let dir = TempDir::new("cap").expect("temp dir");
    let root = dir.join("versions");
    configure(&root);
    configure_policy(Policy {
        keep_per_file: 5,
        store_limit_bytes: 4_000,
    });
    begin_session();

    // Four files, three sessions each: 1 KiB of copy per session, 12 KiB in all.
    let payload = vec![b'x'; 1_000];
    for file in 0..4 {
        let handout = dir.join(&format!("Handout-{file}.pdf"));
        fs::write(&handout, &payload)?;
        for _ in 0..3 {
            begin_session();
            guard(&handout)?.expect("copied");
        }
    }

    let mut total = 0_u64;
    let mut kept_per_file = Vec::new();
    for file in 0..4 {
        let versions = versions_for(&dir.join(&format!("Handout-{file}.pdf")))?;
        assert!(
            !versions.is_empty(),
            "every file keeps at least its newest copy"
        );
        kept_per_file.push(versions.len());
        total += versions.iter().map(|version| version.bytes).sum::<u64>();
    }
    assert!(total <= 4_000, "{total} bytes kept, cap was 4000");
    assert!(
        kept_per_file.iter().sum::<usize>() < 12,
        "old copies were deleted"
    );
    Ok(())
}

#[test]
fn a_store_that_cannot_be_written_stops_the_write() -> TestResult {
    let dir = TempDir::new("readonly").expect("temp dir");
    let root = dir.join("versions");
    // A regular file where the store's folder should be: creating the folder fails,
    // which is the same path a full disk or a read-only profile takes.
    fs::write(&root, b"not a folder")?;
    configure(&root);
    configure_policy(Policy::DEFAULT);
    begin_session();

    let handout = dir.join("Cardio.pdf");
    fs::write(&handout, b"the original")?;

    let error = guard(&handout).expect_err("the copy cannot be made");
    assert!(matches!(error, BackupError::Copy { .. }), "{error}");
    assert!(
        error.to_string().contains("The file was not changed"),
        "{error}"
    );

    // And the write path refuses: the handout still holds what it held.
    let refused = replace_file(&handout, b"a new version");
    assert!(refused.is_err());
    assert_eq!(fs::read_to_string(&handout)?, "the original");
    Ok(())
}

// ---------------------------------------------------------------------------
// Putting a copy back
// ---------------------------------------------------------------------------

#[test]
fn a_kept_copy_can_be_put_back() -> TestResult {
    let dir = TempDir::new("restore").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    write_pdf(&handout, 3)?;
    let original = fs::read(&handout)?;

    let kept = guard(&handout)?.expect("copied");
    // A session's worth of editing, ending in a two-page document.
    begin_session();
    write_pdf(&handout, 2)?;

    let report = restore(&handout, &kept.id)?;
    assert_eq!(fs::read(&handout)?, original);
    assert_eq!(report.digest, kept.digest.clone().unwrap());
    assert!(
        report.structure.starts_with("3 page(s)"),
        "{}",
        report.structure
    );
    assert!(report.checks.len() >= 3, "{:?}", report.checks);
    // The restore is itself undoable: what was there before was copied aside.
    let previous = report
        .previous
        .expect("the state before the restore was kept");
    assert_eq!(fs::read(&previous.path)?, build_pdf(2));
    Ok(())
}

#[test]
fn a_damaged_copy_is_refused_and_the_file_left_alone() -> TestResult {
    let dir = TempDir::new("damaged").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    write_pdf(&handout, 3)?;
    let kept = guard(&handout)?.expect("copied");
    write_pdf(&handout, 2)?;
    let current = fs::read(&handout)?;

    // Something ate half the copy on disk.
    let mut damaged = fs::read(&kept.path)?;
    damaged.truncate(damaged.len() / 2);
    fs::write(&kept.path, &damaged)?;

    let error = restore(&handout, &kept.id).expect_err("a damaged copy is refused");
    assert!(matches!(error, BackupError::Verification { .. }), "{error}");
    assert_eq!(fs::read(&handout)?, current, "the file was not touched");
    Ok(())
}

#[test]
fn a_copy_of_a_deleted_file_can_still_be_found_and_put_back() -> TestResult {
    let dir = TempDir::new("deleted").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    write_pdf(&handout, 3)?;
    let kept = guard(&handout)?.expect("copied");
    fs::remove_file(&handout)?;

    // The store still answers for a path that is no longer there.
    let versions = versions_for(&handout)?;
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].id, kept.id);

    let report = restore(&handout, &kept.id)?;
    assert!(report.previous.is_none(), "there was nothing to replace");
    assert_eq!(fs::read(&handout)?, build_pdf(3));
    Ok(())
}

#[test]
fn a_path_keeps_its_identity_when_the_file_is_gone() -> TestResult {
    // The store folder is named from a digest of this string, so it must not change when
    // the file does: on Windows an existing path canonicalises to the `\\?\C:\...` form
    // and a missing one does not, which is how a deleted handout lost its copies.
    let dir = TempDir::new("identity").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    fs::write(&handout, b"the original")?;
    let before = absolute_path(&handout);
    fs::remove_file(&handout)?;
    let after = absolute_path(&handout);
    assert_eq!(before, after, "the store folder is named from this path");
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_copy_is_still_found_after_deletion_through_a_symlinked_folder() -> TestResult {
    // The same shape on a system whose temporary folder is reached through a link: while
    // the file exists the link resolves, and once it is gone the caller's spelling comes
    // back, so the two lookups land in different store folders.
    let dir = TempDir::new("deleted-link").expect("temp dir");
    let _root = store(&dir);
    let real = dir.join("real");
    fs::create_dir_all(&real)?;
    let link = dir.join("link");
    std::os::unix::fs::symlink(&real, &link)?;

    let handout = link.join("Cardio.pdf");
    write_pdf(&handout, 2)?;
    let kept = guard(&handout)?.expect("copied");
    fs::remove_file(&handout)?;

    let versions = versions_for(&handout)?;
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].id, kept.id);
    Ok(())
}

#[test]
fn an_unknown_copy_is_reported_by_name() -> TestResult {
    let dir = TempDir::new("unknown").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    write_pdf(&handout, 1)?;
    guard(&handout)?.expect("copied");

    let error = restore(&handout, "20260101T000000Z__0001__Cardio.pdf").expect_err("no such copy");
    match error {
        BackupError::NoSuchVersion { file, version } => {
            assert_eq!(file, "Cardio.pdf");
            assert!(version.starts_with("20260101"), "{version}");
        }
        other => panic!("unexpected error: {other}"),
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The write paths themselves
// ---------------------------------------------------------------------------

#[test]
fn a_page_tool_keeps_the_file_it_writes_over() -> TestResult {
    bind_pdfium();
    let dir = TempDir::new("pageop").expect("temp dir");
    let _root = store(&dir);
    let input = dir.join("handout.pdf");
    let output = dir.join("rotated.pdf");
    write_pdf(&input, 3)?;
    // A file already at the output path, with different bytes: writing the rotation
    // over it must keep a copy of what was there.
    write_pdf(&output, 1)?;
    let previous = fs::read(&output)?;

    let report = crate::pdf::pages::rotate_pages(&input, &output, &[0], 90)
        .map_err(|err| format!("rotate failed: {err}"))?;
    assert_eq!(report.pages_after, 3);
    assert_ne!(fs::read(&output)?, previous);

    let versions = versions_for(&output)?;
    assert_eq!(versions.len(), 1, "the file that was overwritten was kept");
    assert_eq!(fs::read(&versions[0].path)?, previous);

    // A second page operation in the same session does not add another copy.
    let again = dir.join("again.pdf");
    crate::pdf::pages::delete_pages(&input, &again, &[2])
        .map_err(|err| format!("delete failed: {err}"))?;
    assert!(
        versions_for(&again)?.is_empty(),
        "a new file has nothing to keep"
    );
    assert_eq!(versions_for(&output)?.len(), 1);
    Ok(())
}

// ---------------------------------------------------------------------------
// The notes database that belongs to a version
// ---------------------------------------------------------------------------

/// A notes database beside `pdf`, with one row in it, the way the app leaves one.
fn make_notes(pdf: &Path, body: &str) -> TestResult {
    let path = crate::store::sidecar_path(pdf)?;
    let conn = rusqlite::Connection::open(&path)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS notes (id INTEGER PRIMARY KEY, body TEXT);
         CREATE TABLE IF NOT EXISTS marks (id INTEGER PRIMARY KEY, kind TEXT);",
    )?;
    conn.execute("INSERT INTO notes (body) VALUES (?1)", [body])?;
    Ok(())
}

fn notes_rows(pdf: &Path) -> Result<i64, Box<dyn std::error::Error>> {
    let path = crate::store::sidecar_path(pdf)?;
    let conn =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let count = conn.query_row("SELECT count(*) FROM notes", [], |row| row.get(0))?;
    Ok(count)
}

#[test]
fn the_notes_are_kept_with_the_page() -> TestResult {
    let dir = TempDir::new("notes-kept").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    write_pdf(&handout, 2)?;
    make_notes(&handout, "the first note")?;

    let kept = guard(&handout)?.expect("copied");
    let notes = kept.notes.clone().expect("the notes came with the page");
    assert!(notes.id.ends_with(".notes.sqlite"), "{}", notes.id);
    assert!(
        notes.id.starts_with(&kept.id[..19]),
        "the two halves share a stamp"
    );
    assert!(notes.digest.is_some());
    assert!(Path::new(&notes.path).is_file());
    assert_eq!(
        fs::read(&notes.path)?,
        fs::read(crate::store::sidecar_path(&handout)?)?,
        "the copy is the database as it was"
    );
    Ok(())
}

#[test]
fn a_note_change_keeps_the_page_and_its_notes() -> TestResult {
    let dir = TempDir::new("notes-store").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    write_pdf(&handout, 1)?;

    let (mut notes, _warning) = crate::store::Store::open_for_pdf(&handout, &"hash".to_string())?;
    // Any change to the notes goes through the same gate, whether or not the row it
    // names exists: this deletes a note that was never there.
    assert!(!notes.delete(1)?);

    let versions = versions_for(&handout)?;
    assert_eq!(versions.len(), 1, "a note change takes a version too");
    assert!(versions[0].notes.is_some(), "and the notes are in it");
    Ok(())
}

#[test]
fn a_restore_puts_the_notes_back_with_the_page() -> TestResult {
    let dir = TempDir::new("notes-restore").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    write_pdf(&handout, 3)?;
    make_notes(&handout, "kept with the page")?;
    let kept = guard(&handout)?.expect("copied");
    assert!(kept.notes.is_some(), "the notes were copied");
    let notes_path = crate::store::sidecar_path(&handout)?;
    let kept_database = fs::read(&notes_path)?;

    // A session's worth of work: another page lost, another note added.
    write_pdf(&handout, 2)?;
    make_notes(&handout, "added after the copy")?;
    assert_eq!(notes_rows(&handout)?, 2);

    let before_restore = fs::read(&notes_path)?;

    let report = restore(&handout, &kept.id)?;
    assert_eq!(fs::read(&notes_path)?, kept_database, "the notes came back");
    assert_eq!(
        notes_rows(&handout)?,
        1,
        "and only the notes that belong to it"
    );
    assert!(
        report.notes.is_some(),
        "the report says the notes went back"
    );
    assert!(
        report
            .checks
            .iter()
            .any(|check| check.contains("integrity")),
        "{:?}",
        report.checks
    );

    // The restore is undoable, notes included: the database as it stood before the
    // restore is in the version that was just replaced.
    let previous = report.previous.expect("what was there before was kept");
    let previous_notes = previous.notes.expect("the notes as they were are kept too");
    assert_eq!(fs::read(&previous_notes.path)?, before_restore);
    Ok(())
}

#[test]
fn a_version_taken_before_the_notes_existed_leaves_the_notes_alone() -> TestResult {
    let dir = TempDir::new("notes-absent").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    write_pdf(&handout, 2)?;
    let kept = guard(&handout)?.expect("copied");
    assert!(kept.notes.is_none(), "there was no database to copy");

    // Notes appear after the copy was taken.
    make_notes(&handout, "written later")?;
    let notes_path = crate::store::sidecar_path(&handout)?;
    let before = fs::read(&notes_path)?;

    let report = restore(&handout, &kept.id)?;
    assert!(report.notes.is_none());
    assert_eq!(fs::read(&notes_path)?, before, "the notes were not touched");
    assert_eq!(notes_rows(&handout)?, 1);
    Ok(())
}

#[test]
fn the_notes_go_when_their_version_goes() -> TestResult {
    let dir = TempDir::new("notes-retention").expect("temp dir");
    let root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    write_pdf(&handout, 1)?;
    make_notes(&handout, "one")?;

    for round in 0..8 {
        begin_session();
        guard(&handout)?.expect("each session copies once");
        make_notes(&handout, &format!("round {round}"))?;
    }

    let versions = versions_for(&handout)?;
    assert_eq!(versions.len(), DEFAULT_KEEP_PER_FILE);
    assert!(versions.iter().all(|version| version.notes.is_some()));

    // Five versions, five notes copies, and nothing orphaned in the folder.
    let folder = Path::new(&versions[0].path)
        .parent()
        .expect("a copy has a folder");
    let mut documents = 0;
    let mut notes = 0;
    for entry in fs::read_dir(folder)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name.starts_with('.')
            || name.ends_with(".sha256")
            || name.ends_with(".meta")
            || name == "source.txt"
        {
            continue;
        }
        if name.ends_with(".notes.sqlite") {
            notes += 1;
        } else {
            documents += 1;
        }
    }
    assert_eq!(documents, DEFAULT_KEEP_PER_FILE);
    assert_eq!(
        notes, DEFAULT_KEEP_PER_FILE,
        "no notes copy outlived its page"
    );
    assert!(root.is_dir());
    Ok(())
}

// ---------------------------------------------------------------------------
// What a version says about itself
// ---------------------------------------------------------------------------

#[test]
fn a_version_says_how_many_pages_and_notes_it_holds() -> TestResult {
    let dir = TempDir::new("counts").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    write_pdf(&handout, 3)?;
    make_notes(&handout, "first")?;
    make_notes(&handout, "second")?;

    let kept = guard(&handout)?.expect("copied");
    assert_eq!(kept.pages, Some(3));
    assert_eq!(kept.notes_count, Some(2));

    // And it survives being listed, which is how the interface sees it.
    let listed = versions_for(&handout)?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].pages, Some(3));
    assert_eq!(listed[0].notes_count, Some(2));
    assert_eq!(listed[0].bytes, kept.bytes);
    Ok(())
}

#[test]
fn a_version_with_no_notes_says_so() -> TestResult {
    let dir = TempDir::new("counts-empty").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    write_pdf(&handout, 2)?;

    let kept = guard(&handout)?.expect("copied");
    assert_eq!(kept.pages, Some(2));
    assert!(kept.notes.is_none());
    assert_eq!(kept.notes_count, None);
    Ok(())
}

#[test]
fn the_counts_go_when_their_version_goes() -> TestResult {
    let dir = TempDir::new("counts-retention").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("Cardio.pdf");
    write_pdf(&handout, 1)?;

    for _ in 0..7 {
        begin_session();
        guard(&handout)?.expect("copied");
    }
    let versions = versions_for(&handout)?;
    assert_eq!(versions.len(), DEFAULT_KEEP_PER_FILE);
    let folder = Path::new(&versions[0].path).parent().expect("a folder");
    let mut meta = 0;
    for entry in fs::read_dir(folder)? {
        if entry?.file_name().to_string_lossy().ends_with(".meta") {
            meta += 1;
        }
    }
    assert_eq!(meta, DEFAULT_KEEP_PER_FILE, "no record outlived its copy");
    Ok(())
}

#[test]
fn a_copy_of_something_that_is_not_a_pdf_says_nothing_about_pages() -> TestResult {
    let dir = TempDir::new("counts-nonpdf").expect("temp dir");
    let _root = store(&dir);
    let handout = dir.join("notes.txt");
    fs::write(&handout, b"not a pdf at all")?;
    let kept = guard(&handout)?.expect("copied");
    assert_eq!(kept.pages, None);
    Ok(())
}

// ---------------------------------------------------------------------------
// The two sentences a failed restore can end with
// ---------------------------------------------------------------------------

#[test]
fn a_failure_before_writing_says_the_file_was_left_alone() {
    let error = BackupError::Verification {
        file: "Cardio.pdf".to_string(),
        problem: "the kept copy reads as aa but was recorded as bb, so it has been damaged since it was taken".to_string(),
    };
    assert_eq!(
        error.to_string(),
        "the kept copy of \"Cardio.pdf\" did not match (the kept copy reads as aa but was recorded \
         as bb, so it has been damaged since it was taken). The file was left as it was."
    );
}

#[test]
fn a_failure_after_writing_names_the_state_that_was_kept() {
    let error = BackupError::VerificationAfterWrite {
        file: "Cardio.pdf".to_string(),
        problem: "the file on disk reads as aa instead of bb".to_string(),
        previous: "20261222T234107Z__0001__Cardio.pdf".to_string(),
    };
    assert_eq!(
        error.to_string(),
        "the copy of \"Cardio.pdf\" was put in place but did not read back correctly (the file on \
         disk reads as aa instead of bb). The state before the restore is kept as version \
         \"20261222T234107Z__0001__Cardio.pdf\"."
    );
}

#[test]
fn a_failure_after_writing_with_nothing_kept_says_so() {
    let error = BackupError::VerificationAfterWriteUnkept {
        file: "Cardio.pdf".to_string(),
        problem: "the notes on disk read as aa instead of bb".to_string(),
    };
    assert_eq!(
        error.to_string(),
        "the copy of \"Cardio.pdf\" was put in place but did not read back correctly (the notes on \
         disk read as aa instead of bb). There was no earlier state to keep."
    );
}
// Append this to core/src/safety/tests.rs, at the end of the file.

// The suite never touches the real store
// ---------------------------------------------------------------------------

#[test]
fn a_test_run_never_uses_the_real_data_folder() {
    // The store's default location must be a throwaway folder in this build, whatever
    // the user's own data folder is. This is the test that stops a future test from
    // quietly writing copies of its fixtures into his folder.
    let root = default_root();
    if let Some(home) = std::env::var_os("HOME") {
        let real = PathBuf::from(&home)
            .join(".local")
            .join("share")
            .join("rustynotes")
            .join("versions");
        assert_ne!(root, real, "the test build must not use the real store");
        assert!(
            !root.starts_with(real.parent().expect("a parent")),
            "{root:?} is inside the real data folder"
        );
    }
    // And the variable the rest of the app reads agrees with where the store went.
    let from_env = std::env::var_os(DATA_DIR_ENV)
        .map(|dir| PathBuf::from(dir).join("versions"))
        .expect("a test build sets the variable");
    assert_eq!(from_env, root);
}
