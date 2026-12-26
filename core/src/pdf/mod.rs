//! PDF document loading and page rendering via `pdfium-render`.
//!
//! Word extraction lives in [`text`]. All paths are read into memory through
//! [`std::fs::read`] before being passed to `PDFium` so non-Latin paths (such as
//! Arabic filenames on Windows) work reliably.

pub mod arabic;
pub mod compress;
pub mod drawing_move;
pub mod edit;
pub mod object_edit;
pub mod ocr_layer;
pub mod pages;
pub mod pictures;
pub mod text;

use std::sync::Mutex;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use pdfium_render::prelude::{
    PdfBitmapFormat, PdfDocument, PdfPageIndex, PdfRenderConfig, Pdfium, PdfiumError,
    PdfiumInternalError,
};

const PDFIUM_DLL_ENV: &str = "PDFIUM_DLL";
const BYTES_PER_PIXEL: usize = 4;

// One leaked PDFium instance for the whole process. PDFium itself is not safe
// to initialise repeatedly from several threads, so binding is serialised here
// even though the app only calls this from the UI thread. Failing to bind does
// not populate the cell, so a subsequent attempt can retry.
static PDFIUM: Mutex<Option<&'static Pdfium>> = Mutex::new(None);

/// A rendered PDF page in tightly packed RGBA pixel format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPage {
    /// Width of the rendered bitmap in pixels.
    pub width_px: u32,
    /// Height of the rendered bitmap in pixels.
    pub height_px: u32,
    /// Tightly packed RGBA bytes (`width_px * height_px * 4` bytes, no row padding).
    pub rgba: Vec<u8>,
}

/// One region of a rendered page, in pixels of that render.
///
/// The frontend asks for a tile in the page's own pixels, because that is the grid the
/// page image it already shows is drawn on: a tile cut on those boundaries sits over
/// the page without a seam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileRect {
    /// Left edge of the tile, in pixels from the page's left edge.
    pub x: u32,
    /// Top edge of the tile, in pixels from the page's top edge.
    pub y: u32,
    /// How wide the tile is, in pixels.
    pub width: u32,
    /// How tall the tile is, in pixels.
    pub height: u32,
}

impl RenderedPage {
    /// The part of this render inside `tile`, clamped to the bitmap.
    ///
    /// The pixels are copied, never recomputed: a tile taken from a page render is the
    /// same bytes the full-page image carries at that place, which is what lets the
    /// frontend paint it over the page and leave everything around it untouched.
    /// Returns `None` when nothing of the tile falls inside the page.
    #[must_use]
    pub fn tile(&self, tile: TileRect) -> Option<Self> {
        let x0 = tile.x.min(self.width_px);
        let y0 = tile.y.min(self.height_px);
        let x1 = tile.x.saturating_add(tile.width).min(self.width_px);
        let y1 = tile.y.saturating_add(tile.height).min(self.height_px);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let width_px = x1 - x0;
        let height_px = y1 - y0;
        let stride = usize::try_from(self.width_px).ok()?.checked_mul(4)?;
        let row = usize::try_from(width_px).ok()?.checked_mul(4)?;
        let rows = usize::try_from(height_px).ok()?;
        let mut rgba = Vec::with_capacity(row.checked_mul(rows)?);
        for y in y0..y1 {
            let start = usize::try_from(y).ok()?.checked_mul(stride)?
                + usize::try_from(x0).ok()?.checked_mul(4)?;
            let end = start.checked_add(row)?;
            if end > self.rgba.len() {
                return None;
            }
            rgba.extend_from_slice(&self.rgba[start..end]);
        }
        Some(Self {
            width_px,
            height_px,
            rgba,
        })
    }
}

/// Errors produced when binding `PDFium`, opening a PDF, or rendering a page.
#[derive(Debug, thiserror::Error)]
pub enum PdfError {
    /// The `PDFium` dynamic library could not be located or loaded.
    #[error("pdfium library not found: {0}")]
    LibraryNotFound(String),
    /// Reading the PDF file from disk failed.
    #[error("could not read file: {0}")]
    Io(#[from] std::io::Error),
    /// `PDFium` returned an error while loading, inspecting, or rendering.
    #[error("pdfium error: {0}")]
    Pdfium(String),
    /// The document requires a password, or the supplied password was incorrect.
    #[error("document is password protected")]
    PasswordRequired,
    /// The requested page index is outside `0..page_count`.
    #[error("page index {0} out of range")]
    PageOutOfRange(usize),
    /// Rendering the requested page failed or produced an invalid bitmap.
    #[error("failed to render page {0}")]
    RenderFailed(usize),
}

/// An open PDF document backed by the process-wide `PDFium` instance.
pub struct Document {
    doc: PdfDocument<'static>,
    page_count: usize,
}

impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Document")
            .field("page_count", &self.page_count)
            .finish_non_exhaustive()
    }
}

impl Document {
    /// Opens the PDF at `path` by reading it through `std::fs::read`.
    ///
    /// # Errors
    ///
    /// Returns [`PdfError::LibraryNotFound`] if `PDFium` cannot be loaded,
    /// [`PdfError::Io`] if reading `path` fails, [`PdfError::PasswordRequired`]
    /// if the PDF is encrypted, or [`PdfError::Pdfium`] for other `PDFium` errors.
    pub fn open(path: &Path) -> Result<Self, PdfError> {
        open_internal(path, None)
    }

    /// Opens an encrypted PDF at `path` using `password`.
    ///
    /// # Errors
    ///
    /// Returns [`PdfError::LibraryNotFound`] if `PDFium` cannot be loaded,
    /// [`PdfError::Io`] if reading `path` fails, [`PdfError::PasswordRequired`]
    /// if `password` is rejected, or [`PdfError::Pdfium`] for other `PDFium` errors.
    pub fn open_with_password(path: &Path, password: &str) -> Result<Self, PdfError> {
        open_internal(path, Some(password))
    }

    /// Returns the total number of pages in the document.
    #[must_use]
    pub fn page_count(&self) -> usize {
        self.page_count
    }

    /// Returns `(width, height)` in PDF user-space points as displayed (rotation applied).
    ///
    /// `PDFium`'s `FPDF_GetPageWidthF` and `FPDF_GetPageHeightF` (called by
    /// `PdfPage::width` and `PdfPage::height`) already swap width and height for
    /// 90° and 270° page rotations, matching [`text`].
    ///
    /// # Errors
    ///
    /// Returns [`PdfError::PageOutOfRange`] if `page_index >= self.page_count()`,
    /// or [`PdfError::Pdfium`] if `PDFium` fails to load the page.
    pub fn page_size(&self, page_index: usize) -> Result<(f32, f32), PdfError> {
        let pdf_index = self.checked_page_index(page_index)?;
        let page = self
            .doc
            .pages()
            .get(pdf_index)
            .map_err(|err| PdfError::Pdfium(err.to_string()))?;
        Ok((page.width().value, page.height().value))
    }

    /// Renders `page_index` at `target_width_px` wide into tightly packed RGBA pixels.
    ///
    /// A `target_width_px` of `0` is clamped to `1`; larger widths are passed through
    /// unchanged. Both output dimensions are read directly from the rendered bitmap.
    ///
    /// # Errors
    ///
    /// Returns [`PdfError::PageOutOfRange`] if `page_index >= self.page_count()`,
    /// [`PdfError::Pdfium`] if loading or rendering returns a `PDFium` error, or
    /// [`PdfError::RenderFailed`] if the width overflows `i32` or the produced
    /// bitmap dimensions or buffer layout are invalid.
    pub fn render_page(
        &self,
        page_index: usize,
        target_width_px: u32,
    ) -> Result<RenderedPage, PdfError> {
        let pdf_index = self.checked_page_index(page_index)?;
        let target_width = i32::try_from(target_width_px.max(1))
            .map_err(|_| PdfError::RenderFailed(page_index))?;

        let page = self
            .doc
            .pages()
            .get(pdf_index)
            .map_err(|err| PdfError::Pdfium(err.to_string()))?;

        let config = PdfRenderConfig::new()
            .set_format(PdfBitmapFormat::BGRA)
            .set_reverse_byte_order(true)
            .set_target_width(target_width);

        let bitmap = page
            .render_with_config(&config)
            .map_err(|err| PdfError::Pdfium(err.to_string()))?;

        let width_px =
            u32::try_from(bitmap.width()).map_err(|_| PdfError::RenderFailed(page_index))?;
        let height_px =
            u32::try_from(bitmap.height()).map_err(|_| PdfError::RenderFailed(page_index))?;
        if width_px == 0 || height_px == 0 {
            return Err(PdfError::RenderFailed(page_index));
        }

        // `PdfBitmap::as_rgba_bytes()` returns raw bytes with stride padding intact when
        // byte order is reversed for BGRA, so strip each row using the real stride.
        let raw = bitmap.as_raw_bytes();
        let rgba =
            pack_rgba_rows(&raw, width_px, height_px).ok_or(PdfError::RenderFailed(page_index))?;

        Ok(RenderedPage {
            width_px,
            height_px,
            rgba,
        })
    }

    /// Exposes the underlying `pdfium-render` document handle for [`text`] extraction.
    #[must_use]
    pub fn pdfium_document(&self) -> &PdfDocument<'static> {
        &self.doc
    }

    fn checked_page_index(&self, page_index: usize) -> Result<PdfPageIndex, PdfError> {
        if page_index >= self.page_count {
            return Err(PdfError::PageOutOfRange(page_index));
        }
        PdfPageIndex::try_from(page_index).map_err(|_| PdfError::PageOutOfRange(page_index))
    }
}

fn open_internal(path: &Path, password: Option<&str>) -> Result<Document, PdfError> {
    let pdfium = get_or_init_pdfium()?;
    let bytes = fs::read(path)?;
    let doc = pdfium
        .load_pdf_from_byte_vec(bytes, password)
        .map_err(map_load_error)?;
    let page_count = usize::from(doc.pages().len());
    Ok(Document { doc, page_count })
}

fn map_load_error(err: PdfiumError) -> PdfError {
    match err {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
            PdfError::PasswordRequired
        }
        other => PdfError::Pdfium(other.to_string()),
    }
}

/// The process-wide `PDFium` instance, for tests and for callers that need the raw handle.
///
/// # Errors
///
/// Returns [`PdfError`] when the library cannot be loaded.
pub fn shared_pdfium() -> Result<&'static Pdfium, PdfError> {
    get_or_init_pdfium()
}

fn get_or_init_pdfium() -> Result<&'static Pdfium, PdfError> {
    let mut cell = PDFIUM
        .lock()
        .map_err(|_| PdfError::Pdfium("pdfium binding lock poisoned".to_string()))?;
    if let Some(pdfium) = *cell {
        return Ok(pdfium);
    }
    let pdfium = bind_pdfium_from_env()?;
    *cell = Some(pdfium);
    Ok(pdfium)
}

fn bind_pdfium_from_env() -> Result<&'static Pdfium, PdfError> {
    let lib_path = resolve_pdfium_library_path()?;
    bind_pdfium_at(&lib_path)
}

fn resolve_pdfium_library_path() -> Result<PathBuf, PdfError> {
    if let Some(custom_path) = env::var_os(PDFIUM_DLL_ENV) {
        if !custom_path.is_empty() {
            return Ok(PathBuf::from(custom_path));
        }
    }

    let exe_path = env::current_exe().map_err(|err| {
        PdfError::LibraryNotFound(format!("could not determine executable path: {err}"))
    })?;
    let exe_dir = exe_path.parent().ok_or_else(|| {
        PdfError::LibraryNotFound(format!(
            "executable path has no parent directory: {}",
            exe_path.display()
        ))
    })?;

    Ok(exe_dir.join(platform_pdfium_filename()))
}

fn platform_pdfium_filename() -> std::ffi::OsString {
    #[cfg(windows)]
    {
        std::ffi::OsString::from("pdfium.dll")
    }
    #[cfg(not(windows))]
    {
        Pdfium::pdfium_platform_library_name()
    }
}

fn bind_pdfium_at(lib_path: &Path) -> Result<&'static Pdfium, PdfError> {
    let bindings = Pdfium::bind_to_library(lib_path)
        .map_err(|err| PdfError::LibraryNotFound(format!("{} ({err})", lib_path.display())))?;
    let pdfium = Pdfium::new(bindings);
    // Intentionally leaked once per process so `PdfDocument<'static>` can be stored
    // without a self-referential wrapper crate.
    Ok(Box::leak(Box::new(pdfium)))
}

fn pack_rgba_rows(raw: &[u8], width_px: u32, height_px: u32) -> Option<Vec<u8>> {
    let width = usize::try_from(width_px).ok()?;
    let height = usize::try_from(height_px).ok()?;
    if width == 0 || height == 0 {
        return None;
    }

    let row_bytes = width.checked_mul(BYTES_PER_PIXEL)?;
    let total_bytes = row_bytes.checked_mul(height)?;

    let stride = raw.len() / height;
    if stride.checked_mul(height) != Some(raw.len()) || stride < row_bytes {
        return None;
    }

    if stride == row_bytes {
        return Some(raw.to_vec());
    }

    let mut rgba = Vec::with_capacity(total_bytes);
    for row_index in 0..height {
        let start = row_index.checked_mul(stride)?;
        let end = start.checked_add(row_bytes)?;
        let row = raw.get(start..end)?;
        rgba.extend_from_slice(row);
    }
    Some(rgba)
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::ffi::{OsStr, OsString};
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    use super::*;

    type TestResult = Result<(), Box<dyn Error>>;

    const _: () = {
        const fn assert_send_sync<T: Send + Sync + 'static>() {}
        assert_send_sync::<PdfError>();
    };

    // Guards mutations to process-global environment variables across parallel tests.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    // Every test that opens a document takes this lock: the missing-library
    // test mutates PDFIUM_DLL, and a parallel first open would read the bad
    // path and fail for the wrong reason.
    fn env_lock() -> Result<std::sync::MutexGuard<'static, ()>, Box<dyn Error>> {
        ENV_LOCK.lock().map_err(|_| "env lock poisoned".into())
    }

    struct EnvVarGuard {
        key: &'static str,
        previous: Option<OsString>,
    }

    impl EnvVarGuard {
        fn set(key: &'static str, value: &OsStr) -> Self {
            let previous = env::var_os(key);
            env::set_var(key, value);
            Self { key, previous }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => env::set_var(self.key, value),
                None => env::remove_var(self.key),
            }
        }
    }

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Result<Self, std::io::Error> {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = env::temp_dir().join(format!(
                "pdf_annotator_pdf_test_{}_{}_{}",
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

    /// Builds a valid two-page PDF fixture:
    /// - Page 0: `MediaBox` `[0 0 612 792]`, unrotated (612 × 792 pt).
    /// - Page 1: `MediaBox` `[0 0 612 792]`, `/Rotate 90` (displayed 792 × 612 pt).
    fn build_synthetic_two_page_pdf() -> Vec<u8> {
        let objects: [&[u8]; 5] = [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Rotate 90 /Contents 5 0 R >>",
            b"<< /Length 0 >>\nstream\n\nendstream",
        ];

        let mut buf = Vec::new();
        buf.extend_from_slice(b"%PDF-1.4\n");

        let mut offsets = Vec::with_capacity(objects.len());
        for (idx, body) in objects.iter().enumerate() {
            offsets.push(buf.len());
            let obj_num = idx + 1;
            let _ = writeln!(buf, "{obj_num} 0 obj");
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

    fn write_fixture(dir: &TestDir, filename: &str) -> Result<PathBuf, std::io::Error> {
        let path = dir.join(filename);
        fs::write(&path, build_synthetic_two_page_pdf())?;
        Ok(path)
    }

    #[test]
    fn missing_library_path_returns_library_not_found() -> TestResult {
        let _lock = env_lock()?;
        let missing = "/nonexistent_dir_for_pdf_annotator/definitely_missing_pdfium.dll";
        let _guard = EnvVarGuard::set(PDFIUM_DLL_ENV, OsStr::new(missing));

        let err = bind_pdfium_from_env();
        match err {
            Err(PdfError::LibraryNotFound(msg)) => {
                assert!(
                    msg.contains(missing),
                    "expected missing path in error message, got: {msg}"
                );
            }
            other => {
                return Err(format!("expected PdfError::LibraryNotFound, got {other:?}").into());
            }
        }
        Ok(())
    }

    #[test]
    fn pack_rgba_rows_strips_stride_padding() {
        // 2×2 image: 8 active bytes per row, 4 padding bytes per row (stride = 12).
        let raw = vec![
            1, 2, 3, 255, 4, 5, 6, 255, 99, 99, 99, 99, // row 0 + padding
            7, 8, 9, 255, 10, 11, 12, 255, 88, 88, 88, 88, // row 1 + padding
        ];
        let packed = pack_rgba_rows(&raw, 2, 2);
        assert_eq!(
            packed,
            Some(vec![
                1, 2, 3, 255, 4, 5, 6, 255, // row 0
                7, 8, 9, 255, 10, 11, 12, 255, // row 1
            ])
        );
        assert_eq!(pack_rgba_rows(&raw, 4, 2), None);
        assert_eq!(pack_rgba_rows(&[0; 10], 2, 2), None);
        assert_eq!(pack_rgba_rows(&[], 0, 2), None);
    }

    #[test]
    fn synthetic_fixture_has_two_pages() -> TestResult {
        let _lock = env_lock()?;
        let dir = TestDir::new("two_pages")?;
        let pdf_path = write_fixture(&dir, "synthetic.pdf")?;
        let doc = Document::open(&pdf_path)?;
        assert_eq!(doc.page_count(), 2);
        Ok(())
    }

    #[test]
    fn page_size_applies_rotation() -> TestResult {
        let _lock = env_lock()?;
        let dir = TestDir::new("page_size")?;
        let pdf_path = write_fixture(&dir, "synthetic.pdf")?;
        let doc = Document::open(&pdf_path)?;

        let (w0, h0) = doc.page_size(0)?;
        assert!((w0 - 612.0).abs() < 0.01, "expected width 612, got {w0}");
        assert!((h0 - 792.0).abs() < 0.01, "expected height 792, got {h0}");

        let (w1, h1) = doc.page_size(1)?;
        assert!(
            (w1 - 792.0).abs() < 0.01,
            "expected rotated width 792, got {w1}"
        );
        assert!(
            (h1 - 612.0).abs() < 0.01,
            "expected rotated height 612, got {h1}"
        );
        Ok(())
    }

    #[test]
    fn render_page_returns_tight_rgba_buffer() -> TestResult {
        let _lock = env_lock()?;
        let dir = TestDir::new("render")?;
        let pdf_path = write_fixture(&dir, "synthetic.pdf")?;
        let doc = Document::open(&pdf_path)?;

        let rendered = doc.render_page(0, 600)?;
        assert_eq!(rendered.width_px, 600);
        let expected_len =
            usize::try_from(rendered.width_px)? * usize::try_from(rendered.height_px)? * 4;
        assert_eq!(rendered.rgba.len(), expected_len);

        // Sample the center pixel of the blank white page.
        let sample_x = usize::try_from(rendered.width_px / 2)?;
        let sample_y = usize::try_from(rendered.height_px / 2)?;
        let offset = (sample_y * usize::try_from(rendered.width_px)? + sample_x) * 4;
        let pixel = rendered
            .rgba
            .get(offset..offset + 4)
            .ok_or("sample pixel out of bounds")?;
        assert!(
            pixel[0] >= 250 && pixel[1] >= 250 && pixel[2] >= 250 && pixel[3] == 255,
            "expected opaque near-white RGBA pixel, got {pixel:?}"
        );

        let min_width = doc.render_page(0, 0)?;
        assert_eq!(min_width.width_px, 1);
        Ok(())
    }

    #[test]
    fn out_of_range_page_index_returns_error() -> TestResult {
        let _lock = env_lock()?;
        let dir = TestDir::new("oob")?;
        let pdf_path = write_fixture(&dir, "synthetic.pdf")?;
        let doc = Document::open(&pdf_path)?;

        assert!(matches!(doc.page_size(2), Err(PdfError::PageOutOfRange(2))));
        assert!(matches!(
            doc.render_page(2, 100),
            Err(PdfError::PageOutOfRange(2))
        ));
        Ok(())
    }

    #[test]
    fn arabic_filename_with_space_opens() -> TestResult {
        let _lock = env_lock()?;
        let dir = TestDir::new("arabic")?;
        let pdf_path = write_fixture(&dir, "محاضرة تجريبية.pdf")?;
        let doc = Document::open(&pdf_path)?;
        assert_eq!(doc.page_count(), 2);
        Ok(())
    }

    #[test]
    fn real_handout_opens_and_renders() -> TestResult {
        let _lock = env_lock()?;
        let Some(handout_path) = env::var_os("PDF_TEXT_TEST_FILE") else {
            eprintln!("skipping real_handout_opens_and_renders: PDF_TEXT_TEST_FILE is unset");
            return Ok(());
        };
        let doc = Document::open(Path::new(&handout_path))?;
        assert!(doc.page_count() > 0, "expected at least one page");
        let rendered = doc.render_page(0, 600)?;
        assert_eq!(rendered.width_px, 600);
        assert_eq!(
            rendered.rgba.len(),
            usize::try_from(rendered.width_px)? * usize::try_from(rendered.height_px)? * 4
        );
        Ok(())
    }

    #[test]
    fn a_tile_is_the_same_pixels_the_full_page_has_there() -> TestResult {
        /* Four rows of four pixels, each pixel marked by its own bytes, so a tile that
           reads the wrong row or the wrong column is caught by its contents. */
        let mut rgba = Vec::new();
        for y in 0..4u32 {
            for x in 0..4u32 {
                rgba.extend_from_slice(&[
                    u8::try_from(y)?,
                    u8::try_from(x)?,
                    u8::try_from(y * 4 + x)?,
                    255,
                ]);
            }
        }
        let page = RenderedPage {
            width_px: 4,
            height_px: 4,
            rgba: rgba.clone(),
        };
        let cut = page.tile(TileRect {
            x: 1,
            y: 1,
            width: 2,
            height: 2,
        });
        let cut = cut.ok_or("a tile inside the page is always cut")?;
        assert_eq!((cut.width_px, cut.height_px), (2, 2));
        let expected: Vec<u8> = (1..3u32)
            .flat_map(|y| {
                (1..3u32).flat_map(move |x| {
                    [
                        u8::try_from(y).unwrap_or(0),
                        u8::try_from(x).unwrap_or(0),
                        u8::try_from(y * 4 + x).unwrap_or(0),
                        255,
                    ]
                })
            })
            .collect();
        assert_eq!(cut.rgba, expected);
        assert_eq!(cut.rgba.len(), usize::try_from(cut.width_px)? * usize::try_from(cut.height_px)? * 4);
        Ok(())
    }

    #[test]
    fn a_tile_past_the_edge_is_clamped_and_an_empty_one_is_refused() {
        let page = RenderedPage {
            width_px: 4,
            height_px: 4,
            rgba: vec![7; 4 * 4 * 4],
        };
        let cut = page
            .tile(TileRect {
                x: 2,
                y: 2,
                width: 9,
                height: 9,
            })
            .expect("a tile that starts inside the page is cut");
        assert_eq!((cut.width_px, cut.height_px), (2, 2));
        assert_eq!(cut.rgba.len(), 2 * 2 * 4);
        assert!(cut.rgba.iter().all(|byte| *byte == 7));
        assert!(page
            .tile(TileRect {
                x: 4,
                y: 0,
                width: 2,
                height: 2
            })
            .is_none());
        assert!(page
            .tile(TileRect {
                x: 0,
                y: 0,
                width: 0,
                height: 2
            })
            .is_none());
    }
}
