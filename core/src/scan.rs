//! Refreshing the library from one folder on disk.
//!
//! The folder is the one his handouts live in: a synced Drive folder that
//! classmates read too. A sweep therefore only ever *reads* it. It lists the
//! directory, reads each entry's metadata and asks for a page count; it never
//! creates, renames, moves, writes to or deletes anything inside the folder.
//! [`a_sweep_leaves_the_folder_exactly_as_it_was`] pins that down.
//!
//! What a sweep adds is every PDF the library does not already know, as a row
//! with `last_opened` of 0 (nobody has read it yet) and `added_at` set to the
//! file's modification time (when it landed in the folder). Files the app itself
//! wrote are skipped, and so is everything that is not a PDF.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::doc::{display_name_for, DocError, RecentFile, RecentStore};

/// What one sweep of the folder did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ScanReport {
    /// The folder that was swept, spelled the way the caller gave it.
    pub folder: String,
    /// PDFs this sweep added to the library.
    pub imported: usize,
    /// PDFs the library already had.
    pub known: usize,
    /// Entries passed over: not a PDF, or a file the app wrote itself.
    pub skipped: usize,
    /// PDFs whose page count could not be read. They are left out of the library
    /// rather than shown with a page count that is not true.
    pub unreadable: usize,
}

/// Why a sweep could not happen at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanError {
    /// Nothing exists at the path.
    Missing,
    /// Something is there, but it is not a directory.
    NotAFolder,
    /// The directory, or the library database, could not be read.
    Unreadable(String),
}

impl std::fmt::Display for ScanError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => write!(formatter, "the folder does not exist"),
            Self::NotAFolder => write!(formatter, "the path is not a folder"),
            Self::Unreadable(reason) => write!(formatter, "the folder could not be read: {reason}"),
        }
    }
}

impl std::error::Error for ScanError {}

impl From<ScanError> for DocError {
    fn from(err: ScanError) -> Self {
        Self::Recent(err.to_string())
    }
}

/// Whether `name` is a PDF by its extension, whatever its case.
///
/// A notes sidecar is named `<stem>.notes.sqlite` and is never a PDF, but it is
/// rejected here as well so a sweep cannot pick one up if a name ever ends in
/// both.
#[must_use]
pub fn is_pdf(name: &str) -> bool {
    if name.to_ascii_lowercase().ends_with(".notes.sqlite") {
        return false;
    }
    Path::new(name)
        .extension()
        .map_or(false, |extension| extension.eq_ignore_ascii_case("pdf"))
}

/// Whether `name` is a file the app wrote itself.
///
/// The shell names its own output `<stem>-annotated.pdf`, `<stem>-smaller.pdf`
/// and `<stem>-partN.pdf` (a split). Those are results of his work, not handouts,
/// and a sweep leaves them out of the library.
#[must_use]
pub fn is_app_output(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with("-annotated.pdf") || lower.ends_with("-smaller.pdf") {
        return true;
    }
    if let Some((_, rest)) = lower.rsplit_once("-part") {
        if let Some(digits) = rest.strip_suffix(".pdf") {
            return !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit());
        }
    }
    false
}

/// A path in the one spelling used to compare two paths that name the same file.
///
/// Separators become `/`, repeated separators collapse, a trailing separator goes,
/// and on Windows the whole thing is lowercased because the filesystem is
/// case-insensitive. This is deliberately not [`std::fs::canonicalize`]: that
/// rewrites Windows paths to `\\?\C:\...` and would stop matching the paths the
/// file dialog hands the library.
#[must_use]
pub fn normalize_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut collapsed = String::with_capacity(text.len());
    let mut previous_was_separator = false;
    for ch in text.chars() {
        if ch == '/' {
            if previous_was_separator {
                continue;
            }
            previous_was_separator = true;
        } else {
            previous_was_separator = false;
        }
        collapsed.push(ch);
    }
    let trimmed = collapsed.trim_end_matches('/');
    let normalized = if trimmed.is_empty() { collapsed.as_str() } else { trimmed };
    if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized.to_owned()
    }
}

/// Seconds since the Unix epoch, when the clock can supply them.
fn unix_seconds(time: SystemTime) -> Option<i64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
}

/// Sweeps `folder` and adds every PDF the library does not have yet.
///
/// `page_count` is asked for each new file and returns `None` when the pages
/// cannot be read. `now` is only used when a file's modification time cannot be
/// read, so the caller supplies the clock and this module never reads one.
///
/// Nothing in `folder` is written: the sweep lists it, stats its entries and
/// reads page counts.
///
/// # Errors
///
/// Returns [`ScanError::Missing`] when nothing is at `folder`,
/// [`ScanError::NotAFolder`] when something is there but it is not a directory,
/// and [`ScanError::Unreadable`] when the directory or the library database
/// cannot be read.
pub fn scan_folder<F>(
    folder: &Path,
    store: &RecentStore,
    now: i64,
    mut page_count: F,
) -> Result<ScanReport, ScanError>
where
    F: FnMut(&Path) -> Option<usize>,
{
    let metadata = fs::metadata(folder).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => ScanError::Missing,
        _ => ScanError::Unreadable(err.to_string()),
    })?;
    if !metadata.is_dir() {
        return Err(ScanError::NotAFolder);
    }

    let mut entries: Vec<PathBuf> = Vec::new();
    let listing = fs::read_dir(folder).map_err(|err| ScanError::Unreadable(err.to_string()))?;
    for entry in listing {
        let entry = entry.map_err(|err| ScanError::Unreadable(err.to_string()))?;
        entries.push(entry.path());
    }
    // The order a directory lists in is not defined; sorting makes a sweep's
    // report and the order it writes rows in repeatable.
    entries.sort_by(|left, right| left.file_name().cmp(&right.file_name()));

    // Every path the library holds, including the files he removed: a sweep must
    // never bring a removed file back, and must not read it again either.
    let mut known: HashSet<String> = store
        .known_paths()
        .map_err(|err| ScanError::Unreadable(err.to_string()))?
        .into_iter()
        .map(|path| normalize_path(Path::new(&path)))
        .collect();

    let mut report = ScanReport {
        folder: folder.to_string_lossy().into_owned(),
        ..ScanReport::default()
    };

    for path in entries {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !is_pdf(&name) || is_app_output(&name) {
            report.skipped += 1;
            continue;
        }
        let Ok(entry_metadata) = fs::metadata(&path) else {
            report.skipped += 1;
            continue;
        };
        if !entry_metadata.is_file() {
            report.skipped += 1;
            continue;
        }
        let key = normalize_path(&path);
        if known.contains(&key) {
            report.known += 1;
            continue;
        }
        let Some(pages) = page_count(&path) else {
            report.unreadable += 1;
            continue;
        };
        let added_at = entry_metadata
            .modified()
            .ok()
            .and_then(unix_seconds)
            .unwrap_or(now);
        let row = RecentFile {
            path: path.to_string_lossy().into_owned(),
            display_name: display_name_for(&path),
            page_count: pages,
            last_page: 0,
            last_opened: 0,
            folder: None,
            folder_id: None,
            removed: false,
            added_at: Some(added_at),
        };
        match store.insert_if_absent(&row) {
            Ok(true) => {
                report.imported += 1;
                known.insert(key);
            }
            Ok(false) => {
                report.known += 1;
                known.insert(key);
            }
            Err(err) => return Err(ScanError::Unreadable(err.to_string())),
        }
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Result<Self, std::io::Error> {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!(
                "rustynotes_scan_test_{}_{label}_{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&path)?;
            Ok(Self { path })
        }

        fn folder(&self) -> PathBuf {
            let folder = self.path.join("handouts");
            fs::create_dir_all(&folder).expect("create handouts folder");
            folder
        }

        fn db_path(&self) -> PathBuf {
            self.path.join("recent.sqlite")
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn touch(folder: &Path, name: &str) -> PathBuf {
        let path = folder.join(name);
        fs::write(&path, b"%PDF-1.4\n").expect("write test file");
        path
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut listed: Vec<String> = fs::read_dir(folder)
            .expect("list folder")
            .map(|entry| entry.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        listed.sort();
        listed
    }

    #[test]
    fn a_sweep_adds_the_new_pdfs_and_reports_the_rest() -> TestResult {
        let dir = TestDir::new("adds")?;
        let folder = dir.folder();
        touch(&folder, "Lecture 1.pdf");
        touch(&folder, "Lecture 2.PDF");
        touch(&folder, "notes.txt");
        touch(&folder, "Lecture 1.notes.sqlite");
        touch(&folder, "Lecture 1-annotated.pdf");
        touch(&folder, "Lecture 1-part2.pdf");
        fs::create_dir_all(folder.join("subfolder.pdf"))?;

        let store = RecentStore::open(&dir.db_path())?;
        let report = scan_folder(&folder, &store, 1_700_000_000, |_| Some(9))?;

        assert_eq!(report.imported, 2, "both PDFs, whatever the case of the suffix");
        assert_eq!(report.known, 0);
        assert_eq!(report.skipped, 5, "txt, sidecar, export, split part, a directory");
        assert_eq!(report.unreadable, 0);

        let listed = store.list(10)?;
        assert_eq!(listed.len(), 2);
        for row in &listed {
            assert_eq!(row.page_count, 9);
            assert_eq!(row.last_page, 0);
            assert_eq!(row.last_opened, 0, "a sweep must not claim he opened it");
            assert!(row.added_at.is_some(), "it records when the file landed");
            assert!(row.folder.is_none());
        }
        Ok(())
    }

    #[test]
    fn a_second_sweep_adds_nothing_and_keeps_what_he_opened() -> TestResult {
        let dir = TestDir::new("again")?;
        let folder = dir.folder();
        let path = touch(&folder, "Handout.pdf");
        let store = RecentStore::open(&dir.db_path())?;

        assert_eq!(scan_folder(&folder, &store, 1_700_000_000, |_| Some(4))?.imported, 1);
        // He opens it: the row becomes an opened row with a folder of his choosing.
        let mut opened = store.get(&path.to_string_lossy())?.expect("row");
        opened.last_opened = 1_700_000_900;
        opened.last_page = 2;
        opened.folder = Some("Cardio".to_owned());
        store.add_or_update(&opened)?;

        let second = scan_folder(&folder, &store, 1_700_001_000, |_| Some(4))?;
        assert_eq!(second.imported, 0);
        assert_eq!(second.known, 1);

        let after = store.get(&path.to_string_lossy())?.expect("row");
        assert_eq!(after.last_opened, 1_700_000_900, "the sweep did not reopen it");
        assert_eq!(after.last_page, 2);
        assert_eq!(after.folder.as_deref(), Some("Cardio"));
        Ok(())
    }

    #[test]
    fn a_sweep_leaves_the_folder_exactly_as_it_was() -> TestResult {
        let dir = TestDir::new("read_only")?;
        let folder = dir.folder();
        touch(&folder, "One.pdf");
        touch(&folder, "Two.pdf");
        touch(&folder, "One.notes.sqlite");
        let before = names(&folder);
        let stamps: Vec<SystemTime> = before
            .iter()
            .map(|name| fs::metadata(folder.join(name)).expect("stat").modified().expect("mtime"))
            .collect();

        let store = RecentStore::open(&dir.db_path())?;
        scan_folder(&folder, &store, 1_700_000_000, |_| Some(1))?;

        assert_eq!(names(&folder), before, "a sweep must not add, rename or remove anything");
        for (name, stamp) in before.iter().zip(stamps) {
            let after = fs::metadata(folder.join(name)).expect("stat").modified().expect("mtime");
            assert_eq!(after, stamp, "{name} was rewritten by a sweep");
        }
        Ok(())
    }

    #[test]
    fn a_missing_folder_is_reported_and_the_library_keeps_its_rows() -> TestResult {
        let dir = TestDir::new("missing")?;
        let store = RecentStore::open(&dir.db_path())?;
        store.insert_if_absent(&RecentFile {
            path: "/lectures/old.pdf".to_owned(),
            display_name: "old.pdf".to_owned(),
            page_count: 3,
            last_page: 1,
            last_opened: 1_700_000_000,
            folder: None,
            folder_id: None,
            removed: false,
            added_at: None,
        })?;

        let missing = dir.path.join("no-such-folder");
        assert_eq!(
            scan_folder(&missing, &store, 0, |_| Some(1)),
            Err(ScanError::Missing)
        );
        assert_eq!(store.list(10)?.len(), 1, "the sweep never touches existing rows");
        Ok(())
    }

    #[test]
    fn a_file_where_the_folder_should_be_is_not_a_folder() -> TestResult {
        let dir = TestDir::new("not_a_folder")?;
        let store = RecentStore::open(&dir.db_path())?;
        let file = touch(&dir.path, "handouts.pdf");
        assert_eq!(
            scan_folder(&file, &store, 0, |_| Some(1)),
            Err(ScanError::NotAFolder)
        );
        Ok(())
    }

    #[test]
    fn a_pdf_whose_pages_cannot_be_read_is_left_out() -> TestResult {
        let dir = TestDir::new("unreadable")?;
        let folder = dir.folder();
        touch(&folder, "Broken.pdf");
        touch(&folder, "Fine.pdf");
        let store = RecentStore::open(&dir.db_path())?;

        let report = scan_folder(&folder, &store, 1_700_000_000, |path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            (name != "Broken.pdf").then_some(7)
        })?;

        assert_eq!(report.imported, 1);
        assert_eq!(report.unreadable, 1);
        let listed = store.list(10)?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].display_name, "Fine.pdf");
        Ok(())
    }

    #[test]
    fn a_path_is_compared_in_one_spelling() {
        assert_eq!(normalize_path(Path::new("/a/b/c.pdf")), "/a/b/c.pdf");
        assert_eq!(normalize_path(Path::new("/a//b/c.pdf")), "/a/b/c.pdf");
        assert_eq!(normalize_path(Path::new("/a/b/")), "/a/b");
        assert_eq!(normalize_path(Path::new("/a/b")), "/a/b");
        let windows = normalize_path(Path::new("C:\\Users\\you\\x.pdf"));
        if cfg!(windows) {
            assert_eq!(windows, "c:/users/you/x.pdf", "Windows compares without case");
        } else {
            assert_eq!(windows, "C:/Users/you/x.pdf", "other systems keep the case");
        }
    }

    #[test]
    fn app_output_and_sidecars_are_told_apart_from_handouts() {
        assert!(is_pdf("lecture.pdf"));
        assert!(is_pdf("LECTURE.PDF"));
        assert!(!is_pdf("lecture.txt"));
        assert!(!is_pdf("lecture.pdf.notes.sqlite"));
        assert!(!is_pdf("lecture"));

        assert!(is_app_output("lecture-annotated.pdf"));
        assert!(is_app_output("Lecture 3-ANNOTATED.pdf"));
        assert!(is_app_output("lecture-smaller.pdf"));
        assert!(is_app_output("lecture-part2.pdf"));
        assert!(is_app_output("lecture-part10.pdf"));
        assert!(!is_app_output("lecture-part2 extra.pdf"));
        assert!(!is_app_output("lecture.pdf"));
        assert!(!is_app_output("part2.pdf"));
    }
}
