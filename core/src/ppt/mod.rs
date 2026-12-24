//! A presentation opened as pages.
//!
//! A `.pptx` is not a PDF, so it is converted once by a headless LibreOffice and the
//! PDF that comes out is what the reader shows. The converter is not in the installer:
//! it is a package the app offers the first time a deck is opened ([`fetch`]), and
//! after that it works offline.
//!
//! Three rules hold everywhere in this module:
//!
//! * the source file is only ever read. Marks, notes, versions and the recent list are
//!   keyed to it, and [`crate::app::Session`] refuses every write path once a document
//!   came through here;
//! * the PDF is cached by the source path, its length and its modification time, so a
//!   second open is a file read and a changed deck is converted again;
//! * a conversion counts as done only when the bytes start with `%PDF-`. LibreOffice
//!   exits 0 when it cannot load the file at all, so the exit code proves nothing.

pub mod engine;
pub mod fetch;
mod pack;
mod zip;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub use engine::Engine;
pub use fetch::{InstallError, InstallPhase, InstallProgress, Installer};
pub use pack::{PACKAGE, Package};

/// Extensions that go through the converter.
///
/// `.ppt` and `.odp` are in because LibreOffice reads them the same way and the cost
/// of leaving them out is a file the app cannot open for no reason. `.ppsx` is a slide
/// show, which converts to the same pages.
pub const PRESENTATION_EXTENSIONS: &[&str] = &["pptx", "ppsx", "ppt", "odp"];

/// True when `path` names a presentation by its extension.
pub fn is_presentation(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            PRESENTATION_EXTENSIONS
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
        .unwrap_or(false)
}

/// Everything that can go wrong between a deck and its pages.
#[derive(Debug, thiserror::Error)]
pub enum PptError {
    #[error("the PowerPoint converter is not installed")]
    NotInstalled,
    #[error("the converter could not be started: {0}")]
    Start(String),
    #[error("the conversion was still running after {0} seconds and was stopped")]
    Timeout(u64),
    #[error("the converter exited with {0}")]
    Failed(String),
    #[error("the conversion produced no PDF")]
    NoOutput,
    #[error("the conversion wrote a file that is not a PDF")]
    NotPdf,
    #[error("the file could not be read or written: {0}")]
    Io(#[from] std::io::Error),
}

/// A deck's pages, as a PDF on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// The file the reader opened. Never written.
    pub source: PathBuf,
    /// The PDF the pages are read from.
    pub pdf: PathBuf,
    /// True when the PDF was already there and nothing was converted.
    pub from_cache: bool,
}

/// Converts `source` unless a current conversion is already cached, and returns the PDF.
///
/// The cache key covers the source path, its length and its modification time, plus the
/// package version: replacing a deck's bytes, saving over it from PowerPoint, or
/// updating the converter all produce a new key, and the stale entry is left to the
/// sweep rather than being served.
pub fn prepare(engine: &Engine, cache_dir: &Path, source: &Path) -> Result<Prepared, PptError> {
    let key = cache_key(source)?;
    let pdf = cache_dir.join(format!("{key}.pdf"));
    if is_pdf(&pdf) {
        return Ok(Prepared {
            source: source.to_path_buf(),
            pdf,
            from_cache: true,
        });
    }

    fs::create_dir_all(cache_dir)?;
    let work = cache_dir.join(format!("work-{key}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;

    let produced = match engine.convert(source, &work, engine::DEFAULT_TIMEOUT) {
        Ok(path) => path,
        Err(err) => {
            let _ = fs::remove_dir_all(&work);
            return Err(err);
        }
    };

    /* Land the result in one step. A copy that is interrupted leaves a `.part` file,
       which no reader will mistake for a conversion, instead of a half-written PDF
       under the name the next open would trust. */
    let part = cache_dir.join(format!("{key}.part"));
    let _ = fs::remove_file(&part);
    fs::copy(&produced, &part)?;
    fs::rename(&part, &pdf)?;
    let _ = fs::remove_dir_all(&work);

    Ok(Prepared {
        source: source.to_path_buf(),
        pdf,
        from_cache: false,
    })
}

/// The cache name for one version of one deck.
pub fn cache_key(source: &Path) -> Result<String, PptError> {
    let meta = fs::metadata(source)?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| since.as_nanos())
        .unwrap_or(0);

    let mut hasher = Sha256::new();
    hasher.update(source.to_string_lossy().as_bytes());
    hasher.update([0u8]);
    hasher.update(meta.len().to_le_bytes());
    hasher.update(modified.to_le_bytes());
    hasher.update(PACKAGE.version.as_bytes());
    let digest = hasher.finalize();

    let mut key = String::with_capacity(32);
    for byte in digest.iter().take(16) {
        use std::fmt::Write as _;
        let _ = write!(key, "{byte:02x}");
    }
    Ok(key)
}

/// True when the file begins with `%PDF-`.
pub fn is_pdf(path: &Path) -> bool {
    let mut header = [0u8; 5];
    match fs::File::open(path).and_then(|mut file| file.read_exact(&mut header)) {
        Ok(()) => header == *b"%PDF-",
        Err(_) => false,
    }
}

/// Drops cached conversions until they fit `keep_bytes`, oldest first.
///
/// A cache is a convenience, never the only copy of anything, so it is allowed to
/// disappear. `keep_bytes` of 0 empties it.
pub fn sweep(cache_dir: &Path, keep_bytes: u64) -> Result<(), PptError> {
    let entries = match fs::read_dir(cache_dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(PptError::Io(err)),
    };

    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let meta = match entry.metadata() {
            Ok(meta) if meta.is_file() => meta,
            _ => continue,
        };
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        files.push((modified, meta.len(), path));
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));

    let mut total: u64 = files.iter().map(|(_, bytes, _)| *bytes).sum();
    for (_, bytes, path) in files {
        if total <= keep_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(bytes);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "rustynotes_ppt_{label}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&path).expect("scratch dir");
        path
    }

    #[test]
    fn presentations_are_recognised_by_extension_whatever_the_case() {
        assert!(is_presentation(Path::new("C:/slides/lecture.PPTX")));
        assert!(is_presentation(Path::new("deck.ppsx")));
        assert!(is_presentation(Path::new("deck.odp")));
        assert!(!is_presentation(Path::new("handout.pdf")));
        assert!(!is_presentation(Path::new("notes.txt")));
        assert!(!is_presentation(Path::new("no-extension")));
    }

    #[test]
    fn a_cache_key_changes_with_the_file_and_its_modification_time() {
        let dir = scratch("key");
        let deck = dir.join("deck.pptx");
        fs::write(&deck, b"first").expect("write");
        let first = cache_key(&deck).expect("key");

        fs::write(&deck, b"second").expect("write");
        let longer = cache_key(&deck).expect("key");
        assert_ne!(first, longer, "a longer file is a different version");

        let same_length = dir.join("other.pptx");
        fs::write(&same_length, b"first").expect("write");
        assert_ne!(
            cache_key(&same_length).expect("key"),
            first,
            "a different path is a different deck"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pdf_is_recognised_by_its_header_not_by_its_name() {
        let dir = scratch("header");
        let good = dir.join("good.pdf");
        fs::write(&good, b"%PDF-1.7\nrest").expect("write");
        let empty = dir.join("empty.pdf");
        fs::write(&empty, b"").expect("write");
        let text = dir.join("text.pdf");
        fs::write(&text, b"not a pdf at all").expect("write");
        let missing = dir.join("missing.pdf");

        assert!(is_pdf(&good));
        assert!(!is_pdf(&empty));
        assert!(!is_pdf(&text));
        assert!(!is_pdf(&missing));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cached_conversion_is_returned_without_converting_again() {
        let dir = scratch("cached");
        let deck = dir.join("deck.pptx");
        fs::write(&deck, b"pptx bytes").expect("write");
        let cache = dir.join("cache");
        fs::create_dir_all(&cache).expect("cache");
        let key = cache_key(&deck).expect("key");
        fs::write(cache.join(format!("{key}.pdf")), b"%PDF-1.4\n").expect("cached pdf");

        /* The engine points at a directory that holds a file, not a program: if the
           cache were missed the converter would fail to start, so a hit proves the
           cache answered first. */
        let engine_root = dir.join("engine");
        fs::create_dir_all(engine_root.join("program")).expect("engine dir");
        fs::write(engine_root.join("program").join(engine::EXECUTABLE_NAME), b"").expect("stub");
        let engine = Engine::at(&engine_root).expect("engine at the stub");

        let prepared = prepare(&engine, &cache, &deck).expect("cache hit");
        assert!(prepared.from_cache, "nothing should have been converted");
        assert_eq!(prepared.pdf, cache.join(format!("{key}.pdf")));
        assert_eq!(prepared.source, deck);
        let _ = fs::remove_dir_all(&dir);
    }
}
