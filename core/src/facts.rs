//! Per-file facts for the library: page count, note count and last opened.
//!
//! Page count is the expensive one: answering it means parsing the PDF, so a library of
//! handouts would re-read every file on every listing. [`FactsCache`] remembers it
//! against the file's path, size and modification time, so a file the app has already
//! seen is answered without reading it, and a file edited outside the app is read again.
//!
//! The API is in two tiers on purpose. [`FactsCache::page_facts`] answers "how many
//! pages" and touches nothing but the PDF: no hash, no note store, no library database.
//! That is the call a library listing makes. [`FactsCache::note_count`] is its own call
//! and is the only thing that hashes a file, and only when the file has a note store to
//! count. [`FactsCache::facts`] is the two together plus last opened, for the quick-look
//! card.
//!
//! Note count and last opened are never cached with the PDF: adding a note or opening a
//! file changes them without touching the file, so a copy keyed by the PDF's modification
//! time would go stale exactly when the user is watching the library.

use std::collections::HashMap;
use std::fs;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::app::AppError;
use crate::doc::RecentStore;
use crate::model::FileHash;
use crate::pdf::Document;
use crate::store;

/// How many files a [`FactsCache`] remembers by default. Each entry is a few hundred
/// bytes, so this is generous for a personal library.
pub const DEFAULT_MAX_ENTRIES: usize = 4096;

/// What a library row needs to know about a file without opening it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageFacts {
    /// The path as the caller spelled it; also the cache key.
    pub path: String,
    /// Pages in the file, read from the PDF itself.
    pub page_count: usize,
    pub size_bytes: u64,
    /// Unix seconds, UTC, of the file's modification time.
    pub modified: i64,
    /// Whether the page count came from the cache instead of from parsing the file.
    pub from_cache: bool,
}

/// Everything the library shows about one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileFacts {
    /// The path as the caller spelled it; also the cache key.
    pub path: String,
    /// Pages in the file, read from the PDF itself.
    pub page_count: usize,
    /// Notes recorded for this exact version of the file, or `None` when the file has no
    /// sidecar store yet.
    pub note_count: Option<usize>,
    /// Unix seconds, UTC, of the last time the app opened it; `None` if it never has.
    pub last_opened: Option<i64>,
    pub size_bytes: u64,
    /// Unix seconds, UTC, of the file's modification time.
    pub modified: i64,
    /// Whether the page count came from the cache instead of from parsing the file.
    pub from_cache: bool,
}

/// A file's size and modification time, as `(seconds, nanoseconds)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size_bytes: u64,
    modified: (i64, u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedFile {
    stamp: Stamp,
    page_count: usize,
    /// SHA-256 of the bytes that produced `page_count`, used to count the notes that
    /// belong to this version of the file. `None` until something asks for a note count.
    file_hash: Option<FileHash>,
    /// Insertion order, so the oldest entry is the one dropped at the entry cap.
    sequence: u64,
}

#[derive(Debug, Default)]
struct Inner {
    files: HashMap<PathBuf, CachedFile>,
    sequence: u64,
}

/// What a [`FactsCache`] is holding, for tests and for the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheStats {
    /// Files remembered.
    pub entries: usize,
    /// Files whose contents have been hashed. Stays `0` while only page counts are
    /// asked for, which is the point of the two-tier API.
    pub hashed: usize,
}

/// Page counts remembered by path, size and modification time.
#[derive(Debug)]
pub struct FactsCache {
    max_entries: usize,
    inner: Mutex<Inner>,
}

impl Default for FactsCache {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_ENTRIES)
    }
}

impl FactsCache {
    /// A cache that remembers at most `max_entries` files.
    ///
    /// A cap of `0` caches nothing and parses every call.
    #[must_use]
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries,
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Returns a file's page count and size, without hashing it or reading its notes.
    ///
    /// This is the call a library listing makes: it parses the PDF once and never reads
    /// the bytes a second time for a digest.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::Io`] when the file's metadata cannot be read, [`AppError::Pdf`]
    /// when the PDF cannot be parsed, and [`AppError::Doc`] if the cache lock was lost.
    pub fn page_facts(&self, path: &Path) -> Result<PageFacts, AppError> {
        let stamp = stamp(path)?;
        let (page_count, from_cache) = match self.cached_page_count(path, stamp)? {
            Some(page_count) => (page_count, true),
            None => {
                let page_count = Document::open(path)?.page_count();
                self.remember(path, stamp, page_count)?;
                (page_count, false)
            }
        };
        Ok(PageFacts {
            path: path.to_string_lossy().into_owned(),
            page_count,
            size_bytes: stamp.size_bytes,
            modified: stamp.modified.0,
            from_cache,
        })
    }

    /// Returns page facts for many files, in the order given.
    ///
    /// A file that cannot be read becomes an `Err` in its own slot, so one missing or
    /// corrupt handout never blanks the rest of the library.
    pub fn page_facts_many(&self, paths: &[PathBuf]) -> Vec<Result<PageFacts, AppError>> {
        paths.iter().map(|path| self.page_facts(path)).collect()
    }

    /// Counts the notes recorded for this version of the file.
    ///
    /// Returns `Ok(None)` when the file has no sidecar store. This is the only call that
    /// hashes a file, and it hashes only files that have notes to count; the digest is
    /// remembered with the page count so it is computed once per version.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::Io`] when the file cannot be read, [`AppError::Pdf`] when the
    /// PDF cannot be parsed, [`AppError::Store`] when the sidecar exists but cannot be
    /// counted, and [`AppError::Doc`] if the cache lock was lost.
    pub fn note_count(&self, path: &Path) -> Result<Option<usize>, AppError> {
        if !store::has_sidecar(path) {
            return Ok(None);
        }
        // The page facts are cheap and make sure the entry the hash lives in exists.
        let facts = self.page_facts(path)?;
        let stamp = Stamp {
            size_bytes: facts.size_bytes,
            modified: stamp(path)?.modified,
        };

        let file_hash = match self.cached_hash(path, stamp)? {
            Some(file_hash) => file_hash,
            None => {
                let file_hash = sha256_hex(&fs::read(path)?);
                self.remember_hash(path, file_hash.clone())?;
                file_hash
            }
        };

        Ok(store::count_notes_for_pdf(path, &file_hash)?)
    }

    /// Page count, note count and last opened for one file.
    ///
    /// `recent` supplies the last-opened time; without it that field is `None`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`FactsCache::page_facts`] and [`FactsCache::note_count`],
    /// and [`AppError::Doc`] when the library database fails.
    pub fn facts(&self, path: &Path, recent: Option<&RecentStore>) -> Result<FileFacts, AppError> {
        let page = self.page_facts(path)?;
        let note_count = self.note_count(path)?;
        let last_opened = match recent {
            Some(store) => store
                .get(&path.to_string_lossy())?
                .map(|entry| entry.last_opened)
                // A handout a folder sweep found is in the library but has never
                // been opened; 0 is not a time, so it reports as never opened.
                .filter(|opened| *opened > 0),
            None => None,
        };

        Ok(FileFacts {
            path: page.path,
            page_count: page.page_count,
            note_count,
            last_opened,
            size_bytes: page.size_bytes,
            modified: page.modified,
            from_cache: page.from_cache,
        })
    }

    /// How many files the cache is holding, and how many of them have been hashed.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::Doc`] if the cache lock was lost.
    pub fn stats(&self) -> Result<CacheStats, AppError> {
        let inner = self.lock()?;
        Ok(CacheStats {
            entries: inner.files.len(),
            hashed: inner
                .files
                .values()
                .filter(|cached| cached.file_hash.is_some())
                .count(),
        })
    }

    /// How many files the cache is holding.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::Doc`] if the cache lock was lost.
    pub fn len(&self) -> Result<usize, AppError> {
        Ok(self.lock()?.files.len())
    }

    /// Whether the cache is holding nothing.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::Doc`] if the cache lock was lost.
    pub fn is_empty(&self) -> Result<bool, AppError> {
        Ok(self.lock()?.files.is_empty())
    }

    /// Drops every remembered file.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::Doc`] if the cache lock was lost.
    pub fn clear(&self) -> Result<(), AppError> {
        self.lock()?.files.clear();
        Ok(())
    }

    fn lock(&self) -> Result<MutexGuard<'_, Inner>, AppError> {
        self.inner
            .lock()
            .map_err(|_| AppError::Doc(crate::doc::DocError::CachePoisoned))
    }

    /// The remembered page count, when the entry still describes this exact file.
    fn cached_page_count(&self, path: &Path, stamp: Stamp) -> Result<Option<usize>, AppError> {
        let inner = self.lock()?;
        Ok(inner
            .files
            .get(path)
            .filter(|cached| cached.stamp == stamp)
            .map(|cached| cached.page_count))
    }

    /// The remembered hash, when the entry still describes this exact file.
    fn cached_hash(&self, path: &Path, stamp: Stamp) -> Result<Option<FileHash>, AppError> {
        let inner = self.lock()?;
        Ok(inner
            .files
            .get(path)
            .filter(|cached| cached.stamp == stamp)
            .and_then(|cached| cached.file_hash.clone()))
    }

    fn remember(&self, path: &Path, stamp: Stamp, page_count: usize) -> Result<(), AppError> {
        let mut inner = self.lock()?;
        inner.sequence += 1;
        let sequence = inner.sequence;
        // A re-read of a file that changed must not carry the old version's hash.
        let file_hash = inner
            .files
            .get(path)
            .filter(|cached| cached.stamp == stamp)
            .and_then(|cached| cached.file_hash.clone());
        inner.files.insert(
            path.to_path_buf(),
            CachedFile {
                stamp,
                page_count,
                file_hash,
                sequence,
            },
        );
        while inner.files.len() > self.max_entries {
            let Some(oldest) = inner
                .files
                .iter()
                .min_by_key(|(_, cached)| cached.sequence)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            inner.files.remove(&oldest);
        }
        Ok(())
    }

    fn remember_hash(&self, path: &Path, file_hash: FileHash) -> Result<(), AppError> {
        let mut inner = self.lock()?;
        if let Some(cached) = inner.files.get_mut(path) {
            cached.file_hash = Some(file_hash);
        }
        Ok(())
    }
}

/// The file's size and modification time as `(seconds, nanoseconds)` since the Unix
/// epoch.
fn stamp(path: &Path) -> Result<Stamp, AppError> {
    let metadata = fs::metadata(path)?;
    let modified = metadata.modified()?;
    let since_epoch = modified
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| AppError::Io(std::io::Error::other("modification time is before 1970")))?;
    Ok(Stamp {
        size_bytes: metadata.len(),
        modified: (
            i64::try_from(since_epoch.as_secs()).unwrap_or(i64::MAX),
            since_epoch.subsec_nanos(),
        ),
    })
}

/// Lowercase hex SHA-256, the same form [`crate::model::FileHash`] uses everywhere.
fn sha256_hex(bytes: &[u8]) -> FileHash {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use super::*;
    use crate::model::{Anchor, BBox, Note, NoteKind};

    type TestResult = Result<(), Box<dyn Error>>;

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Result<Self, std::io::Error> {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "rustynotes_facts_test_{}_{}_{}",
                std::process::id(),
                label,
                seq
            ));
            fs::create_dir_all(&dir)?;
            Ok(Self { path: dir })
        }

        fn join(&self, name: &str) -> PathBuf {
            self.path.join(name)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn build_pdf(page_count: usize) -> Vec<u8> {
        let mut objects: Vec<Vec<u8>> = Vec::new();
        objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
        let kids = (0..page_count)
            .map(|index| format!("{} 0 R", index + 3))
            .collect::<Vec<_>>()
            .join(" ");
        objects.push(
            format!("<< /Type /Pages /Kids [{kids}] /Count {page_count} >>").into_bytes(),
        );
        let contents_number = page_count + 3;
        for _ in 0..page_count {
            objects.push(
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {contents_number} 0 R >>"
                )
                .into_bytes(),
            );
        }
        objects.push(b"<< /Length 0 >>\nstream\n\nendstream".to_vec());

        let mut buf = Vec::new();
        buf.extend_from_slice(b"%PDF-1.4\n");
        let mut offsets = Vec::with_capacity(objects.len());
        for (index, body) in objects.iter().enumerate() {
            offsets.push(buf.len());
            let _ = writeln!(buf, "{} 0 obj", index + 1);
            buf.extend_from_slice(body);
            buf.extend_from_slice(b"\nendobj\n");
        }
        let xref_offset = buf.len();
        let _ = writeln!(buf, "xref\n0 {}", objects.len() + 1);
        buf.extend_from_slice(b"0000000000 65535 f \n");
        for offset in offsets {
            let _ = writeln!(buf, "{offset:010} 00000 n ");
        }
        let _ = write!(
            buf,
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
            objects.len() + 1
        );
        buf
    }

    fn write_pdf(dir: &TestDir, name: &str, page_count: usize) -> Result<PathBuf, Box<dyn Error>> {
        let path = dir.join(name);
        fs::write(&path, build_pdf(page_count))?;
        Ok(path)
    }

    fn sample_note(file_hash: &str, page_index: usize) -> Note {
        Note {
            id: 0,
            kind: NoteKind::Note,
            tag: None,
            body: "read this again".to_owned(),
            anchor: Anchor {
                file_hash: file_hash.to_owned(),
                page_index,
                word_index: 3,
                line_index: 1,
                bbox: BBox {
                    x0: 10.0,
                    y0: 20.0,
                    x1: 40.0,
                    y1: 32.0,
                },
                word_text: "appendicitis".to_owned(),
                context_before: "acute".to_owned(),
                context_after: "is".to_owned(),
            },
            created_at: 1_700_000_000,
            updated_at: 1_700_000_000,
        }
    }

    #[test]
    fn counts_pages_once_then_serves_the_cache() -> TestResult {
        let dir = TestDir::new("pages")?;
        let path = write_pdf(&dir, "handout.pdf", 3)?;
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);

        let first = cache.page_facts(&path)?;
        assert_eq!(first.page_count, 3);
        assert!(!first.from_cache);

        let second = cache.page_facts(&path)?;
        assert_eq!(second.page_count, 3);
        assert!(second.from_cache, "second call should not parse the file");
        assert_eq!(cache.len()?, 1);
        Ok(())
    }

    #[test]
    fn the_page_path_never_hashes_a_file_with_notes() -> TestResult {
        // The whole point of the two-tier API: a library listing that asks only for page
        // counts must not read a file's bytes for a digest, even when it has notes.
        let dir = TestDir::new("no_hash")?;
        let path = write_pdf(&dir, "noted.pdf", 2)?;
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);

        let file_hash = sha256_hex(&fs::read(&path)?);
        let (mut store, _) = crate::store::Store::open_for_pdf(&path, &file_hash)?;
        store.insert(&sample_note(&file_hash, 0))?;
        drop(store);

        let page = cache.page_facts(&path)?;
        assert_eq!(page.page_count, 2);
        assert_eq!(cache.stats()?.entries, 1);
        assert_eq!(cache.stats()?.hashed, 0, "page facts must not hash");

        // Asking for the note count is what hashes, and only then.
        assert_eq!(cache.note_count(&path)?, Some(1));
        assert_eq!(cache.stats()?.hashed, 1);
        assert_eq!(cache.stats()?.entries, 1, "still one entry for the file");
        Ok(())
    }

    #[test]
    fn the_hash_is_computed_once_per_version() -> TestResult {
        let dir = TestDir::new("hash_once")?;
        let path = write_pdf(&dir, "once.pdf", 1)?;
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);
        let file_hash = sha256_hex(&fs::read(&path)?);
        let (mut store, _) = crate::store::Store::open_for_pdf(&path, &file_hash)?;
        store.insert(&sample_note(&file_hash, 0))?;
        drop(store);

        assert_eq!(cache.note_count(&path)?, Some(1));
        let after_first = cache.stats()?.hashed;
        assert_eq!(after_first, 1);

        // A second count reuses the remembered digest.
        assert_eq!(cache.note_count(&path)?, Some(1));
        assert_eq!(cache.stats()?.hashed, 1);
        Ok(())
    }

    #[test]
    fn an_edited_file_is_read_again() -> TestResult {
        let dir = TestDir::new("edited")?;
        let path = write_pdf(&dir, "edited.pdf", 2)?;
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);
        assert_eq!(cache.page_facts(&path)?.page_count, 2);

        std::thread::sleep(Duration::from_millis(1100));
        fs::write(&path, build_pdf(5))?;

        let after = cache.page_facts(&path)?;
        assert_eq!(after.page_count, 5);
        assert!(!after.from_cache, "a changed file must be re-read");
        Ok(())
    }

    /// The one case the cache cannot catch: a file replaced with different content of
    /// exactly the same length, with its modification time put back. Recorded as a test
    /// so the limit stays a known, measured one rather than a surprise.
    #[test]
    fn a_same_size_edit_with_a_restored_timestamp_is_not_detected() -> TestResult {
        let dir = TestDir::new("same_stamp")?;
        let path = dir.join("same.pdf");
        fs::write(&path, build_pdf_padded(2, 4000)?)?;
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);
        let first = cache.page_facts(&path)?;
        assert_eq!(first.page_count, 2);

        let metadata = fs::metadata(&path)?;
        fs::write(&path, build_pdf_padded(3, 4000)?)?;
        set_times(&path, &metadata)?;

        let second = cache.page_facts(&path)?;
        assert_eq!(second.size_bytes, first.size_bytes, "the sizes must match");
        assert_eq!(second.modified, first.modified, "the stamps must match");
        assert!(second.from_cache, "the cache cannot tell this apart");
        assert_eq!(
            second.page_count, 2,
            "the stale page count is what the user would see"
        );
        Ok(())
    }

    /// Pads a fixture with a trailing comment so two different page counts can occupy
    /// exactly the same number of bytes.
    fn build_pdf_padded(page_count: usize, total_len: usize) -> Result<Vec<u8>, Box<dyn Error>> {
        let mut bytes = build_pdf(page_count);
        if bytes.len() < total_len {
            bytes.push(b'%');
            bytes.resize(total_len, b'0');
            bytes.push(b'\n');
        }
        Ok(bytes)
    }

    /// Restores `atime`/`mtime` from `original` without a filetime dependency.
    fn set_times(path: &Path, original: &fs::Metadata) -> Result<(), Box<dyn Error>> {
        let file = fs::File::options().write(true).open(path)?;
        let mut times = fs::FileTimes::new();
        if let Ok(modified) = original.modified() {
            times = times.set_modified(modified);
        }
        if let Ok(accessed) = original.accessed() {
            times = times.set_accessed(accessed);
        }
        file.set_times(times)?;
        Ok(())
    }

    #[test]
    fn a_missing_file_is_an_error_not_a_zero() {
        let dir = TestDir::new("missing").expect("temp dir");
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);
        assert!(cache.page_facts(&dir.join("nope.pdf")).is_err());
        assert_eq!(cache.len().expect("len"), 0, "a failure must not be cached");
    }

    #[test]
    fn a_corrupt_file_is_an_error_and_is_not_cached() -> TestResult {
        let dir = TestDir::new("corrupt")?;
        let path = dir.join("broken.pdf");
        fs::write(&path, b"this is not a pdf at all")?;
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);

        assert!(cache.page_facts(&path).is_err());
        assert_eq!(cache.len()?, 0);
        Ok(())
    }

    #[test]
    fn counting_notes_never_creates_a_sidecar() -> TestResult {
        let dir = TestDir::new("no_sidecar")?;
        let path = write_pdf(&dir, "clean.pdf", 2)?;
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);

        assert_eq!(cache.note_count(&path)?, None);
        let facts = cache.facts(&path, None)?;
        assert_eq!(facts.note_count, None, "no sidecar means no note count");
        assert_eq!(facts.last_opened, None);
        assert!(
            !dir.join("clean.notes.sqlite").exists(),
            "listing the library must not create a database next to the handout"
        );
        assert_eq!(cache.stats()?.hashed, 0, "a file with no notes is never hashed");
        Ok(())
    }

    #[test]
    fn counts_the_notes_in_the_sidecar() -> TestResult {
        let dir = TestDir::new("notes")?;
        let path = write_pdf(&dir, "noted.pdf", 2)?;
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);

        let file_hash = sha256_hex(&fs::read(&path)?);
        let (mut store, warning) = crate::store::Store::open_for_pdf(&path, &file_hash)?;
        assert!(warning.is_none(), "a fresh sidecar records its hash");
        for page in 0..2 {
            store.insert(&sample_note(&file_hash, page))?;
        }
        store.insert(&sample_note(&file_hash, 1))?;

        assert_eq!(cache.note_count(&path)?, Some(3), "three notes across two pages");
        assert_eq!(cache.facts(&path, None)?.note_count, Some(3));
        Ok(())
    }

    #[test]
    fn notes_for_another_version_of_the_file_are_not_counted() -> TestResult {
        let dir = TestDir::new("stale_notes")?;
        let path = write_pdf(&dir, "stale.pdf", 1)?;
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);

        // Notes recorded against a hash that is not this file's.
        let other_hash = "0".repeat(64);
        let (mut store, _) = crate::store::Store::open_for_pdf(&path, &other_hash)?;
        store.insert(&sample_note(&other_hash, 0))?;
        drop(store);

        assert_eq!(
            cache.note_count(&path)?,
            Some(0),
            "notes for a different version of the file do not belong to it"
        );
        Ok(())
    }

    #[test]
    fn last_opened_comes_from_the_library_database() -> TestResult {
        let dir = TestDir::new("last_opened")?;
        let path = write_pdf(&dir, "opened.pdf", 1)?;
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);
        let recent = RecentStore::open(&dir.join("recent.sqlite"))?;

        let path_string = path.to_string_lossy().into_owned();
        recent.add_or_update(&crate::doc::RecentFile {
            path: path_string,
            display_name: crate::doc::display_name_for(&path),
            page_count: 1,
            last_page: 0,
            last_opened: 1_700_000_000,
            folder: None,
            folder_id: None,
            removed: false,
            added_at: None,
        })?;

        let facts = cache.facts(&path, Some(&recent))?;
        assert_eq!(facts.last_opened, Some(1_700_000_000));

        let unknown = write_pdf(&dir, "unopened.pdf", 1)?;
        assert_eq!(cache.facts(&unknown, Some(&recent))?.last_opened, None);
        Ok(())
    }

    #[test]
    fn last_opened_is_read_live_rather_than_cached_with_the_pdf() -> TestResult {
        let dir = TestDir::new("live_last_opened")?;
        let path = write_pdf(&dir, "live.pdf", 1)?;
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);
        let recent = RecentStore::open(&dir.join("recent.sqlite"))?;
        let path_string = path.to_string_lossy().into_owned();

        assert_eq!(cache.facts(&path, Some(&recent))?.last_opened, None);
        recent.add_or_update(&crate::doc::RecentFile {
            path: path_string,
            display_name: crate::doc::display_name_for(&path),
            page_count: 1,
            last_page: 0,
            last_opened: 1_700_000_500,
            folder: None,
            folder_id: None,
            removed: false,
            added_at: None,
        })?;

        let facts = cache.facts(&path, Some(&recent))?;
        assert_eq!(facts.last_opened, Some(1_700_000_500));
        assert!(facts.from_cache, "the PDF itself did not change");
        Ok(())
    }

    #[test]
    fn page_facts_many_keeps_order_and_reports_each_failure() -> TestResult {
        let dir = TestDir::new("many")?;
        let good = write_pdf(&dir, "good.pdf", 2)?;
        let missing = dir.join("missing.pdf");
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);

        let results = cache.page_facts_many(&[good.clone(), missing, good.clone()]);
        assert_eq!(results.len(), 3);
        let first = results[0].as_ref().map_err(|err| err.to_string())?;
        assert_eq!(first.page_count, 2);
        assert!(results[1].is_err(), "the missing file reports its own error");
        let repeat = results[2].as_ref().map_err(|err| err.to_string())?;
        assert!(repeat.from_cache, "the repeat is a cache hit");
        Ok(())
    }

    #[test]
    fn the_entry_cap_drops_the_oldest_file() -> TestResult {
        let dir = TestDir::new("cap")?;
        let cache = FactsCache::new(1);
        let first = write_pdf(&dir, "first.pdf", 1)?;
        let second = write_pdf(&dir, "second.pdf", 1)?;

        assert!(!cache.page_facts(&first)?.from_cache);
        assert!(!cache.page_facts(&second)?.from_cache);
        assert_eq!(cache.len()?, 1, "only one entry fits");
        assert!(!cache.page_facts(&first)?.from_cache, "the oldest was dropped");
        Ok(())
    }

    #[test]
    fn clearing_forgets_every_file() -> TestResult {
        let dir = TestDir::new("clear")?;
        let path = write_pdf(&dir, "clear.pdf", 1)?;
        let cache = FactsCache::new(DEFAULT_MAX_ENTRIES);
        assert!(!cache.page_facts(&path)?.from_cache);

        cache.clear()?;
        assert!(cache.is_empty()?);
        assert!(!cache.page_facts(&path)?.from_cache);
        Ok(())
    }

    #[test]
    fn the_hash_matches_the_one_the_session_computes() -> TestResult {
        let dir = TestDir::new("hash")?;
        let path = write_pdf(&dir, "hash.pdf", 1)?;
        let bytes = fs::read(&path)?;
        let expected = sha256_hex(&bytes);
        assert_eq!(expected.len(), 64);
        assert!(expected.chars().all(|c| c.is_ascii_hexdigit()));
        // The same file opened as a session must agree, or notes would not line up.
        let (session, _) = crate::app::Session::open(&path)?;
        assert_eq!(session.file_hash(), expected);
        Ok(())
    }

    const _: () = {
        const fn assert_send_sync<T: Send + Sync + 'static>() {}
        assert_send_sync::<FactsCache>();
        assert_send_sync::<FileFacts>();
        assert_send_sync::<PageFacts>();
    };
}
