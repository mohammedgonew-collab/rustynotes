//! The OCR engine: tesseract, loaded at runtime from beside the executable.
//!
//! Nothing is linked at build time. `tesseract.dll` (and its `leptonica` and
//! `libgcc`/`libstdc++` companions) plus a `tessdata` folder sit next to
//! `rustynotes.exe` in the installer, and this module loads them with
//! [`libloading`]. That keeps the build free of a C++ toolchain, lets the same
//! code run on a developer machine against the system `libtesseract`, and makes
//! the failure mode explicit: no engine or no language file is an error the UI
//! can show, not a crash.
//!
//! One `TessBaseAPI` is created per recognition and destroyed afterwards.
//! Tesseract's API is not safe to share between threads, and initialising per
//! call (a few milliseconds against hundreds for the recognition itself) means
//! the caller can recognise pages from any thread without a lock.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use libloading::Library;

/// Environment variable naming an explicit engine library to load.
pub const LIB_ENV: &str = "RN_TESSERACT_LIB";
/// Environment variable naming an explicit `tessdata` folder.
pub const DATA_ENV: &str = "RN_TESSDATA";

const PAGE_SEG_AUTO: c_int = 3;

type Handle = *mut c_void;
type CreateFn = unsafe extern "C" fn() -> Handle;
type Init3Fn = unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int;
type SetImageFn = unsafe extern "C" fn(Handle, *const u8, c_int, c_int, c_int, c_int);
type SetSourceResolutionFn = unsafe extern "C" fn(Handle, c_int);
type SetPageSegModeFn = unsafe extern "C" fn(Handle, c_int);
type GetHocrTextFn = unsafe extern "C" fn(Handle, c_int) -> *mut c_char;
type DeleteTextFn = unsafe extern "C" fn(*mut c_char);
type DeleteFn = unsafe extern "C" fn(Handle);

/// A rendered page handed to the engine: tightly packed RGBA, y down.
pub struct Image<'a> {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes of RGBA.
    pub rgba: &'a [u8],
}

/// Why OCR could not run. Every variant is something the UI can explain.
#[derive(Debug, thiserror::Error)]
pub enum OcrError {
    /// The engine library is not beside the executable and not on the system.
    #[error("OCR engine not found. {0}. Reinstall RustyNotes so the OCR files sit beside the app.")]
    LibraryMissing(String),
    /// The library loaded but does not export the API this build expects.
    #[error("OCR engine is unusable: {0}")]
    Symbol(String),
    /// `TessBaseAPIInit3` refused the language list or the data folder.
    #[error("OCR engine could not start for {languages} (data folder {data_dir}): code {code}. The language files are probably missing.")]
    Init {
        /// The requested language list.
        languages: String,
        /// Folder passed to tesseract, or `(system)` when none was given.
        data_dir: String,
        /// tesseract's own return code.
        code: i32,
    },
    /// A language file the caller asked for is not in the data folder.
    #[error("OCR language file {file} is missing from {dir}")]
    DataMissing {
        /// File name, e.g. `ara.traineddata`.
        file: String,
        /// Folder that was searched.
        dir: String,
    },
    /// The page produced no usable pixels.
    #[error("nothing to recognise: the page rendered as {0}x{1} pixels")]
    EmptyImage(u32, u32),
    /// The bitmap dimensions do not fit tesseract's `int` arguments.
    #[error("page is too large for the OCR engine: {0}x{1} pixels")]
    ImageTooLarge(u32, u32),
}

/// The loaded engine plus the C entry points it exports.
pub struct Engine {
    _library: Arc<Library>,
    create: CreateFn,
    init3: Init3Fn,
    set_image: SetImageFn,
    set_source_resolution: SetSourceResolutionFn,
    set_page_seg_mode: SetPageSegModeFn,
    get_hocr_text: GetHocrTextFn,
    delete_text: DeleteTextFn,
    delete: DeleteFn,
    data_dir: Option<PathBuf>,
    library_path: PathBuf,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("data_dir", &self.data_dir)
            .field("library_path", &self.library_path)
            .finish_non_exhaustive()
    }
}

impl Engine {
    /// Loads the engine, looking for the `tessdata` folder next to the executable.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError::LibraryMissing`] when no engine library can be loaded
    /// or [`OcrError::Symbol`] when one loads without the expected exports.
    pub fn open_default() -> Result<Self, OcrError> {
        Self::open(None)
    }

    /// Loads the engine with an explicit `tessdata` folder.
    ///
    /// # Errors
    ///
    /// As [`Engine::open_default`].
    pub fn open(data_dir: Option<PathBuf>) -> Result<Self, OcrError> {
        let (library, library_path) = load_library()?;
        let library = Arc::new(library);
        // SAFETY: each symbol is looked up once and only called with the argument
        // shapes tesseract's C API declares. The library outlives every call
        // because the engine holds the `Arc`.
        unsafe {
            let create = *symbol(&library, b"TessBaseAPICreate\0")?;
            let init3 = *symbol(&library, b"TessBaseAPIInit3\0")?;
            let set_image = *symbol(&library, b"TessBaseAPISetImage\0")?;
            let set_source_resolution = *symbol(&library, b"TessBaseAPISetSourceResolution\0")?;
            let set_page_seg_mode = *symbol(&library, b"TessBaseAPISetPageSegMode\0")?;
            let get_hocr_text = *symbol(&library, b"TessBaseAPIGetHOCRText\0")?;
            let delete_text = *symbol(&library, b"TessDeleteText\0")?;
            let delete = *symbol(&library, b"TessBaseAPIDelete\0")?;
            Ok(Self {
                _library: library,
                create,
                init3,
                set_image,
                set_source_resolution,
                set_page_seg_mode,
                get_hocr_text,
                delete_text,
                delete,
                data_dir: data_dir.or_else(default_data_dir),
                library_path,
            })
        }
    }

    /// The engine library this process actually loaded.
    #[must_use]
    pub fn library_path(&self) -> &Path {
        &self.library_path
    }

    /// The `tessdata` folder this engine will pass to tesseract.
    #[must_use]
    pub fn data_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref()
    }

    /// Reports which of `languages` (`eng+ara`) has no file in the data folder.
    ///
    /// An engine with no data folder is reported as complete: tesseract then
    /// looks in its own compiled-in location, and only it can say.
    #[must_use]
    pub fn missing_language_files(&self, languages: &str) -> Vec<String> {
        let Some(dir) = &self.data_dir else {
            return Vec::new();
        };
        languages
            .split('+')
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .map(|code| format!("{code}.traineddata"))
            .filter(|file| !dir.join(file).is_file())
            .collect()
    }

    /// Recognises one rendered page and returns tesseract's hOCR for it.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError::DataMissing`] before touching the engine when a
    /// requested language file is absent, [`OcrError::Init`] when tesseract
    /// refuses to start, and the image variants for an unusable bitmap.
    pub fn recognise(&self, image: &Image<'_>, languages: &str, dpi: u32) -> Result<String, OcrError> {
        if image.width == 0 || image.height == 0 {
            return Err(OcrError::EmptyImage(image.width, image.height));
        }
        let expected = image.width as usize * image.height as usize * 4;
        if image.rgba.len() < expected {
            return Err(OcrError::EmptyImage(image.width, image.height));
        }
        let Ok(width) = c_int::try_from(image.width) else {
            return Err(OcrError::ImageTooLarge(image.width, image.height));
        };
        let Ok(height) = c_int::try_from(image.height) else {
            return Err(OcrError::ImageTooLarge(image.width, image.height));
        };
        let Ok(stride) = c_int::try_from(image.width as usize * 4) else {
            return Err(OcrError::ImageTooLarge(image.width, image.height));
        };

        if let Some(file) = self.missing_language_files(languages).into_iter().next() {
            return Err(OcrError::DataMissing {
                file,
                dir: self
                    .data_dir
                    .as_ref()
                    .map(|dir| dir.display().to_string())
                    .unwrap_or_default(),
            });
        }

        let languages_c = CString::new(languages).map_err(|_| OcrError::Symbol("bad language list".into()))?;
        let data_c = match &self.data_dir {
            Some(dir) => Some(
                CString::new(dir.to_string_lossy().as_bytes())
                    .map_err(|_| OcrError::Symbol("bad data path".into()))?,
            ),
            None => None,
        };
        let data_ptr = data_c.as_ref().map_or(std::ptr::null(), |value| value.as_ptr());

        // SAFETY: the handle comes from `TessBaseAPICreate` and every call below
        // passes it back unmodified; the guard deletes it exactly once.
        unsafe {
            let api = (self.create)();
            if api.is_null() {
                return Err(OcrError::Symbol("TessBaseAPICreate returned null".into()));
            }
            let guard = ApiGuard { api, delete: self.delete };

            let code = (self.init3)(guard.api, data_ptr, languages_c.as_ptr());
            if code != 0 {
                return Err(OcrError::Init {
                    languages: languages.to_string(),
                    data_dir: self
                        .data_dir
                        .as_ref()
                        .map(|dir| dir.display().to_string())
                        .unwrap_or_else(|| "(system)".to_string()),
                    code,
                });
            }
            (self.set_image)(
                guard.api,
                image.rgba.as_ptr(),
                width,
                height,
                4,
                stride,
            );
            (self.set_source_resolution)(guard.api, c_int::try_from(dpi).unwrap_or(300));
            (self.set_page_seg_mode)(guard.api, PAGE_SEG_AUTO);

            let raw = (self.get_hocr_text)(guard.api, 0);
            if raw.is_null() {
                return Err(OcrError::Symbol("tesseract returned no hOCR".into()));
            }
            let text = CStr::from_ptr(raw).to_string_lossy().into_owned();
            (self.delete_text)(raw);
            Ok(text)
        }
    }
}

struct ApiGuard {
    api: Handle,
    delete: DeleteFn,
}

impl Drop for ApiGuard {
    fn drop(&mut self) {
        if !self.api.is_null() {
            // SAFETY: created by `TessBaseAPICreate` and dropped exactly once.
            unsafe { (self.delete)(self.api) };
        }
    }
}

unsafe fn symbol<'a, T>(library: &'a Library, name: &[u8]) -> Result<libloading::Symbol<'a, T>, OcrError> {
    library.get::<T>(name).map_err(|err| {
        let readable = String::from_utf8_lossy(&name[..name.len().saturating_sub(1)]).to_string();
        OcrError::Symbol(format!("{readable}: {err}"))
    })
}

fn load_library() -> Result<(Library, PathBuf), OcrError> {
    let mut tried: Vec<String> = Vec::new();
    let mut loaded: Option<(Library, PathBuf)> = None;
    for candidate in library_candidates() {
        match load_one(&candidate) {
            Ok(library) => {
                loaded = Some((library, PathBuf::from(&candidate)));
                break;
            }
            Err(err) => tried.push(format!("{candidate} ({err})")),
        }
    }
    match loaded {
        Some(found) => Ok(found),
        None => Err(OcrError::LibraryMissing(describe_search(&tried))),
    }
}

/// Names the file names tried, the folder searched and the errors, so a missing
/// engine reads as a fact rather than "something went wrong".
fn describe_search(tried: &[String]) -> String {
    let folder = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .map(|dir| dir.display().to_string())
        .unwrap_or_else(|| "(unknown application folder)".to_string());
    let names: Vec<&str> = if cfg!(windows) {
        vec!["tesseract55.dll", "libtesseract-5.dll", "tesseract.dll", "tesseract5.dll", "libtesseract.dll", "any tesseract*.dll"]
    } else {
        vec!["libtesseract.so.5", "libtesseract.so.4", "libtesseract.so", "any libtesseract*.so"]
    };
    format!(
        "Looked in {} for {} and on the system library path. Attempts: {}",
        folder,
        names.join(", "),
        tried.join("; ")
    )
}

/// Loads one library, making sure it can find its own dependencies.
///
/// The Windows build of tesseract is a MinGW build: leptonica, the image codecs
/// and the MinGW runtime all sit in the same folder as the engine. Windows does
/// not search a library's own folder for its dependencies, so a plain load fails
/// with "the specified module could not be found" on a path that plainly exists.
/// `LOAD_WITH_ALTERED_SEARCH_PATH` tells the loader to search the library's
/// folder, which is the fix on a user's machine as much as in CI. The PATH
/// fallback stays for a loader that refuses the flag.
fn load_one(candidate: &str) -> Result<Library, String> {
    #[cfg(windows)]
    {
        use std::ffi::OsStr;

        use libloading::os::windows::{Library as PlatformLibrary, LOAD_WITH_ALTERED_SEARCH_PATH};

        // SAFETY: loading a shared library runs its initialisers; the path is one
        // this module resolved itself (beside the executable or a platform name).
        match unsafe {
            PlatformLibrary::load_with_flags(OsStr::new(candidate), LOAD_WITH_ALTERED_SEARCH_PATH)
        } {
            Ok(platform) => Ok(Library::from(platform)),
            Err(flag_error) => {
                let folder = Path::new(candidate)
                    .parent()
                    .filter(|folder| !folder.as_os_str().is_empty());
                let Some(folder) = folder else {
                    return Err(flag_error.to_string());
                };
                if !prepend_to_path(folder) {
                    return Err(flag_error.to_string());
                }
                // SAFETY: as above.
                match unsafe { Library::new(candidate) } {
                    Ok(library) => Ok(library),
                    Err(path_error) => Err(format!(
                        "{flag_error}; with {} on PATH: {path_error}",
                        folder.display()
                    )),
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        // SAFETY: as above.
        unsafe { Library::new(candidate) }.map_err(|err| err.to_string())
    }
}

/// Puts `folder` at the front of the process `PATH`, so a plain load can find the
/// library's dependencies. Returns false when `PATH` cannot be changed.
#[cfg(windows)]
fn prepend_to_path(folder: &Path) -> bool {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut entries: Vec<std::path::PathBuf> = vec![folder.to_path_buf()];
    entries.extend(std::env::split_paths(&current));
    match std::env::join_paths(entries) {
        Ok(joined) => {
            std::env::set_var("PATH", joined);
            true
        }
        Err(_) => false,
    }
}

fn library_candidates() -> Vec<String> {
    let mut out = Vec::new();
    if let Some(explicit) = std::env::var_os(LIB_ENV) {
        if !explicit.is_empty() {
            out.push(explicit.to_string_lossy().into_owned());
        }
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));

    // The Windows build shipped by the pinned UB Mannheim installer calls the
    // engine `libtesseract-5.dll`; older and other builds use the other names.
    // The directory scan below covers a build that renames it again.
    let names: &[&str] = if cfg!(windows) {
        &[
            "tesseract55.dll",
            "libtesseract-5.dll",
            "tesseract.dll",
            "tesseract5.dll",
            "libtesseract.dll",
        ]
    } else {
        &["libtesseract.so.5", "libtesseract.so.4", "libtesseract.so"]
    };
    if let Some(dir) = exe_dir {
        for name in names {
            out.push(dir.join(name).to_string_lossy().into_owned());
        }
        // Where a development build and a loose resource folder put them.
        for sub in ["tesseract", "resources/tesseract", "resources"] {
            for name in names {
                out.push(dir.join(sub).join(name).to_string_lossy().into_owned());
            }
        }
        // Last resort: whatever the folder actually holds. A future build that
        // renames the engine again still loads, as long as the name says
        // tesseract. Sorted so the choice is stable between runs.
        for sub in ["", "tesseract", "resources/tesseract", "resources"] {
            let folder = if sub.is_empty() { dir.clone() } else { dir.join(sub) };
            out.extend(engine_libraries_in(&folder));
        }
    }
    for name in names {
        out.push((*name).to_string());
    }
    out
}

/// Engine libraries found in `folder`, by name pattern, sorted.
fn engine_libraries_in(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().map(|kind| kind.is_file()).unwrap_or(false))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            let lower = name.to_ascii_lowercase();
            let looks_like_engine = lower.starts_with("libtesseract") || lower.starts_with("tesseract");
            let right_kind = if cfg!(windows) {
                lower.ends_with(".dll")
            } else {
                lower.contains(".so")
            };
            looks_like_engine && right_kind
        })
        .map(|name| folder.join(name).to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

fn default_data_dir() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os(DATA_ENV) {
        if !explicit.is_empty() {
            return Some(PathBuf::from(explicit));
        }
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))?;
    for candidate in [exe_dir.join("tessdata"), exe_dir.join("resources").join("tessdata")] {
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_language_files_are_named() {
        let dir = std::env::temp_dir().join(format!("rn_ocr_engine_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        std::fs::write(dir.join("eng.traineddata"), b"x").expect("write");
        let engine = Engine::open(Some(dir.clone())).expect("engine");
        assert!(engine.missing_language_files("eng").is_empty());
        assert_eq!(engine.missing_language_files("eng+ara"), vec!["ara.traineddata"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_libraries_are_found_by_pattern_not_by_fixed_name() {
        let dir = std::env::temp_dir().join(format!("rn_ocr_scan_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let engine = if cfg!(windows) {
            dir.join("libtesseract-9.dll")
        } else {
            dir.join("libtesseract-9.so")
        };
        std::fs::write(&engine, b"x").expect("write engine");
        std::fs::write(dir.join("notes.txt"), b"x").expect("write decoy");
        std::fs::write(dir.join("INetC.dll"), b"x").expect("write plugin decoy");

        let found = engine_libraries_in(&dir);
        assert_eq!(found.len(), 1, "only the engine library should match: {found:?}");
        assert!(found[0].contains("libtesseract-9"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_loaded_engine_reports_its_own_library_path() {
        let engine = Engine::open(None).expect("engine");
        let name = engine
            .library_path()
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        assert!(name.contains("tesseract"), "unexpected library path: {name}");
    }

    #[test]
    fn empty_image_is_refused_before_the_engine_runs() {
        let engine = Engine::open(None).expect("engine");
        let image = Image { width: 0, height: 0, rgba: &[] };
        assert!(matches!(engine.recognise(&image, "eng", 300), Err(OcrError::EmptyImage(0, 0))));
    }
}
