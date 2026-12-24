//! Thumbnails for a path the app has not opened.
//!
//! The library grid and the quick-look card need a real page image for a file that is
//! not the session document. [`render_file_thumbnail`] opens its own short-lived
//! [`Document`], renders one page and drops the handle before it returns. That is what
//! makes it safe to call for the file that is already open: it never touches the
//! session's handle, and a hundred calls while scrolling leave no document handles
//! behind.
//!
//! [`ThumbnailCache`] sits on top for the scrolling case. It keeps encoded PNGs, never
//! documents, under a fixed byte budget, and keys them by path, modification time, page
//! and width, so a file edited outside the app is re-rendered and an untouched one is
//! served from memory.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

use crate::doc::{self, DocError, THUMBNAIL_MAX_WIDTH_PX, THUMBNAIL_MIN_WIDTH_PX};
use crate::pdf::Document;

/// Default byte budget for a [`ThumbnailCache`]: 32 MiB of encoded PNGs, which is a
/// few thousand library-sized thumbnails.
pub const DEFAULT_CACHE_BUDGET_BYTES: usize = 32 * 1024 * 1024;

/// Renders `page_index` of the PDF at `path` as a PNG at most `max_width_px` wide.
///
/// The document handle this opens is dropped before the function returns, so the file
/// may be open in the session at the same time. `max_width_px` is clamped to
/// [`THUMBNAIL_MIN_WIDTH_PX`]..=[`THUMBNAIL_MAX_WIDTH_PX`], the same range the open
/// document's thumbnails use.
///
/// # Errors
///
/// Returns [`DocError::ThumbnailWidthZero`] for `max_width_px == 0`, [`DocError::Pdf`]
/// when the library is missing or the file cannot be parsed, [`DocError::PageOutOfRange`]
/// for a page past the end, and [`DocError::Png`] if the bitmap cannot be encoded.
pub fn render_file_thumbnail(
    path: &Path,
    page_index: usize,
    max_width_px: u32,
) -> Result<Vec<u8>, DocError> {
    if max_width_px == 0 {
        return Err(DocError::ThumbnailWidthZero);
    }
    let document = Document::open(path)?;
    let png = doc::render_thumbnail(&document, page_index, max_width_px);
    // `document` is dropped here, which closes the PDFium handle for this call.
    png
}

/// What a [`ThumbnailCache`] has done so far, for tests and for the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheStats {
    /// Thumbnails currently held.
    pub entries: usize,
    /// Bytes those thumbnails occupy.
    pub bytes: usize,
    /// Calls served from memory.
    pub hits: u64,
    /// Calls that had to render.
    pub misses: u64,
    /// Thumbnails dropped to stay inside the budget.
    pub evictions: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    path: PathBuf,
    /// Modification time as `(seconds, nanoseconds)`; part of the key so an edited file
    /// is a different entry.
    modified: (i64, u32),
    page: usize,
    width: u32,
}

#[derive(Debug)]
struct Entry {
    png: Arc<Vec<u8>>,
    last_used: u64,
}

#[derive(Debug, Default)]
struct Inner {
    entries: HashMap<CacheKey, Entry>,
    bytes: usize,
    tick: u64,
    hits: u64,
    misses: u64,
    evictions: u64,
}

/// A bounded, least-recently-used cache of rendered thumbnails.
///
/// Holds encoded PNGs only, so it never keeps a PDFium document open. Entries are keyed
/// by path, modification time, page and width; a file whose modification time cannot be
/// read is rendered but not cached, because there would be no way to tell later whether
/// it had changed.
#[derive(Debug)]
pub struct ThumbnailCache {
    budget_bytes: usize,
    inner: Mutex<Inner>,
}

impl Default for ThumbnailCache {
    fn default() -> Self {
        Self::new(DEFAULT_CACHE_BUDGET_BYTES)
    }
}

impl ThumbnailCache {
    /// A cache that holds at most `budget_bytes` of encoded PNGs.
    ///
    /// A budget of `0` caches nothing and renders every call.
    #[must_use]
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            budget_bytes,
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Returns the PNG for `page_index`, rendering it only when it is not already held.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`render_file_thumbnail`], plus
    /// [`DocError::CachePoisoned`] if the cache lock was lost.
    pub fn get_or_render(
        &self,
        path: &Path,
        page_index: usize,
        max_width_px: u32,
    ) -> Result<Arc<Vec<u8>>, DocError> {
        if max_width_px == 0 {
            return Err(DocError::ThumbnailWidthZero);
        }
        let width = max_width_px.clamp(THUMBNAIL_MIN_WIDTH_PX, THUMBNAIL_MAX_WIDTH_PX);
        let modified = modified_stamp(path);
        let key = modified.map(|modified| CacheKey {
            path: path.to_path_buf(),
            modified,
            page: page_index,
            width,
        });

        if let Some(key) = &key {
            if let Some(hit) = self.lookup(key)? {
                return Ok(hit);
            }
        }

        let png = Arc::new(render_file_thumbnail(path, page_index, width)?);
        if let Some(key) = key {
            self.insert(key, Arc::clone(&png))?;
        }
        Ok(png)
    }

    /// How many thumbnails are held, in bytes, and the hit and miss counts.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::CachePoisoned`] if the cache lock was lost.
    pub fn stats(&self) -> Result<CacheStats, DocError> {
        let inner = self.lock()?;
        Ok(CacheStats {
            entries: inner.entries.len(),
            bytes: inner.bytes,
            hits: inner.hits,
            misses: inner.misses,
            evictions: inner.evictions,
        })
    }

    /// Drops every held thumbnail.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::CachePoisoned`] if the cache lock was lost.
    pub fn clear(&self) -> Result<(), DocError> {
        let mut inner = self.lock()?;
        inner.entries.clear();
        inner.bytes = 0;
        Ok(())
    }

    fn lock(&self) -> Result<MutexGuard<'_, Inner>, DocError> {
        self.inner.lock().map_err(|_| DocError::CachePoisoned)
    }

    fn lookup(&self, key: &CacheKey) -> Result<Option<Arc<Vec<u8>>>, DocError> {
        let mut inner = self.lock()?;
        inner.tick += 1;
        let tick = inner.tick;
        let hit = inner
            .entries
            .get_mut(key)
            .map(|entry| {
                entry.last_used = tick;
                Arc::clone(&entry.png)
            });
        if hit.is_some() {
            inner.hits += 1;
        } else {
            inner.misses += 1;
        }
        Ok(hit)
    }

    fn insert(&self, key: CacheKey, png: Arc<Vec<u8>>) -> Result<(), DocError> {
        let size = png.len();
        let mut inner = self.lock()?;
        if size > self.budget_bytes {
            return Ok(());
        }
        if let Some(previous) = inner.entries.remove(&key) {
            inner.bytes = inner.bytes.saturating_sub(previous.png.len());
        }
        inner.tick += 1;
        let tick = inner.tick;
        inner.entries.insert(
            key,
            Entry {
                png,
                last_used: tick,
            },
        );
        inner.bytes += size;

        while inner.bytes > self.budget_bytes {
            let Some(victim) = inner
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(removed) = inner.entries.remove(&victim) {
                inner.bytes = inner.bytes.saturating_sub(removed.png.len());
                inner.evictions += 1;
            }
        }
        Ok(())
    }
}

/// The file's modification time as `(seconds, nanoseconds)` since the Unix epoch, or
/// `None` when it cannot be read.
fn modified_stamp(path: &Path) -> Option<(i64, u32)> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let since_epoch = modified.duration_since(UNIX_EPOCH).ok()?;
    Some((
        i64::try_from(since_epoch.as_secs()).unwrap_or(i64::MAX),
        since_epoch.subsec_nanos(),
    ))
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::fs;
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use super::*;

    type TestResult = Result<(), Box<dyn Error>>;

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Result<Self, std::io::Error> {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "rustynotes_thumb_test_{}_{}_{}",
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

    /// Builds a PDF whose pages differ in size and rotation, so a test can tell which
    /// page was rendered from the PNG's own dimensions:
    /// page 0 is 612 × 792 pt, page 1 is 792 × 612 pt (612 × 792 with `/Rotate 90`).
    fn build_pdf(page_count: usize) -> Vec<u8> {
        let mut objects: Vec<Vec<u8>> = Vec::new();
        objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
        let kids = (0..page_count)
            .map(|index| format!("{} 0 R", index + 3))
            .collect::<Vec<_>>()
            .join(" ");
        objects.push(format!("<< /Type /Pages /Kids [{kids}] /Count {page_count} >>").into_bytes());
        let contents_number = page_count + 3;
        for index in 0..page_count {
            let rotate = if index % 2 == 1 { " /Rotate 90" } else { "" };
            objects.push(
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792]{rotate} /Contents {contents_number} 0 R >>"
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

    fn png_size(png: &[u8]) -> Result<(u32, u32), Box<dyn Error>> {
        let decoder = png::Decoder::new(png);
        let reader = decoder.read_info()?;
        let info = reader.info();
        Ok((info.width, info.height))
    }

    #[test]
    fn renders_the_requested_page_of_a_file_that_is_not_open() -> TestResult {
        let dir = TestDir::new("render")?;
        let path = write_pdf(&dir, "two.pdf", 2)?;

        let first = render_file_thumbnail(&path, 0, 120)?;
        let second = render_file_thumbnail(&path, 1, 120)?;

        let (w0, h0) = png_size(&first)?;
        let (w1, h1) = png_size(&second)?;
        assert_eq!(w0, 120, "page 0 should be rendered at the requested width");
        assert!(h0 > w0, "page 0 is portrait, got {w0}x{h0}");
        assert!(w1 > h1, "page 1 is rotated to landscape, got {w1}x{h1}");
        Ok(())
    }

    #[test]
    fn zero_width_is_refused_before_pdfium() {
        let dir = TestDir::new("zero_width").expect("temp dir");
        let path = dir.join("missing.pdf");
        assert!(matches!(
            render_file_thumbnail(&path, 0, 0),
            Err(DocError::ThumbnailWidthZero)
        ));
    }

    #[test]
    fn missing_file_reports_a_pdf_error() {
        let dir = TestDir::new("missing").expect("temp dir");
        let err = render_file_thumbnail(&dir.join("nope.pdf"), 0, 120);
        assert!(matches!(err, Err(DocError::Pdf(_))), "got {err:?}");
    }

    #[test]
    fn page_past_the_end_is_out_of_range() -> TestResult {
        let dir = TestDir::new("oob")?;
        let path = write_pdf(&dir, "one.pdf", 1)?;
        assert!(matches!(
            render_file_thumbnail(&path, 1, 120),
            Err(DocError::PageOutOfRange(1))
        ));
        Ok(())
    }

    #[test]
    fn works_on_a_document_that_is_already_open() -> TestResult {
        let dir = TestDir::new("already_open")?;
        let path = write_pdf(&dir, "open.pdf", 2)?;

        // Stand in for the session's document: it stays open for the whole test.
        let open = Document::open(&path)?;
        assert_eq!(open.page_count(), 2);

        for page in 0..2 {
            let png = render_file_thumbnail(&path, page, 100)?;
            assert!(!png.is_empty(), "page {page} rendered nothing");
        }
        // The open document is untouched and still renders its own pages.
        let own = open.render_page(0, 60)?;
        assert_eq!(own.width_px, 60);
        assert_eq!(open.page_count(), 2);
        Ok(())
    }

    #[test]
    fn cache_serves_repeats_from_memory() -> TestResult {
        let dir = TestDir::new("cache_hit")?;
        let path = write_pdf(&dir, "cached.pdf", 2)?;
        let cache = ThumbnailCache::new(DEFAULT_CACHE_BUDGET_BYTES);

        let first = cache.get_or_render(&path, 0, 120)?;
        let second = cache.get_or_render(&path, 0, 120)?;
        assert!(Arc::ptr_eq(&first, &second), "second call should be a hit");

        let stats = cache.stats()?;
        assert_eq!(stats.entries, 1);
        assert_eq!(stats.hits, 1);
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.bytes, first.len());
        Ok(())
    }

    #[test]
    fn cache_stays_inside_its_byte_budget() -> TestResult {
        let dir = TestDir::new("budget")?;
        let path = write_pdf(&dir, "many.pdf", 4)?;
        // One thumbnail at this width is a few hundred bytes, so this budget holds
        // roughly one of them.
        let cache = ThumbnailCache::new(1500);

        for page in 0..4 {
            let _ = cache.get_or_render(&path, page, 200)?;
        }

        let stats = cache.stats()?;
        assert!(
            stats.bytes <= 1500,
            "cache holds {} bytes, over its 1500 budget",
            stats.bytes
        );
        assert!(stats.entries <= 1, "expected at most one entry, got {}", stats.entries);
        assert!(stats.evictions > 0, "expected evictions, got none");
        Ok(())
    }

    #[test]
    fn zero_budget_caches_nothing() -> TestResult {
        let dir = TestDir::new("zero_budget")?;
        let path = write_pdf(&dir, "uncached.pdf", 1)?;
        let cache = ThumbnailCache::new(0);

        let _ = cache.get_or_render(&path, 0, 100)?;
        let _ = cache.get_or_render(&path, 0, 100)?;

        let stats = cache.stats()?;
        assert_eq!(stats.entries, 0);
        assert_eq!(stats.bytes, 0);
        assert_eq!(stats.hits, 0);
        assert_eq!(stats.misses, 2);
        Ok(())
    }

    #[test]
    fn an_edited_file_is_rendered_again() -> TestResult {
        let dir = TestDir::new("edited")?;
        let path = write_pdf(&dir, "edited.pdf", 1)?;
        let cache = ThumbnailCache::new(DEFAULT_CACHE_BUDGET_BYTES);

        let before = cache.get_or_render(&path, 0, 120)?;
        let (w_before, h_before) = png_size(&before)?;
        assert!(h_before > w_before, "first version is portrait");

        // Replace the file with a version whose page 0 is rotated. The modification
        // time has to move for the cache to notice, and filesystem timestamps are not
        // guaranteed to be finer than a second.
        std::thread::sleep(Duration::from_millis(1100));
        let mut rotated = build_pdf(1);
        let needle = b"/MediaBox [0 0 612 792] /Contents";
        let replacement = b"/MediaBox [0 0 612 792] /Rotate 90 /Contents";
        let mut patched = Vec::new();
        let mut rest = rotated.as_slice();
        while let Some(position) = rest
            .windows(needle.len())
            .position(|window| window == needle)
        {
            patched.extend_from_slice(&rest[..position]);
            patched.extend_from_slice(replacement);
            rest = &rest[position + needle.len()..];
        }
        patched.extend_from_slice(rest);
        rotated = patched;
        fs::write(&path, &rotated)?;

        let after = cache.get_or_render(&path, 0, 120)?;
        let (w_after, h_after) = png_size(&after)?;
        assert!(
            w_after > h_after,
            "the edited file should be re-rendered landscape, got {w_after}x{h_after}"
        );
        assert_eq!(cache.stats()?.entries, 2, "both versions are held separately");
        Ok(())
    }

    /// A hundred calls while scrolling must not leave document handles behind. On Linux
    /// every open PDFium document holds at least one file descriptor for the mapped
    /// file, so the descriptor count is the direct evidence.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_hundred_renders_leak_no_handles() -> TestResult {
        let dir = TestDir::new("leaks")?;
        let path = write_pdf(&dir, "scroll.pdf", 4)?;
        // No cache, so every call opens and closes its own document.
        let cache = ThumbnailCache::new(0);

        let before = open_descriptors()?;
        for index in 0..100 {
            let page = index % 4;
            let _ = cache.get_or_render(&path, page, 96)?;
        }
        let after = open_descriptors()?;

        assert!(
            after <= before + 2,
            "descriptor count grew from {before} to {after} over 100 renders"
        );
        assert_eq!(cache.stats()?.entries, 0, "nothing should be cached");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn open_descriptors() -> Result<usize, std::io::Error> {
        Ok(fs::read_dir("/proc/self/fd")?.count())
    }
}
