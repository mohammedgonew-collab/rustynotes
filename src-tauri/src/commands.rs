//! Thin Tauri layer: argument marshalling and the page-image protocol.
//! All real work lives in `rustynotes_core::app::Session`.

use std::path::{Path, PathBuf};

use rustynotes_core::app::{
    count_pdf_pages, NoteDraft, NotesPlacement, NotesTextReport, OcrDocumentReport, OcrPageReport,
    OcrStatus, PageSize, PageWords, PlanStep, RangeExportReport, Session, StepReport,
};
use rustynotes_core::facts::{FileFacts, PageFacts};
use rustynotes_core::pdf::compress::{self, CompressOptions, CompressOutcome, CompressReport};
use rustynotes_core::pdf::edit::{DeleteReport, EditReport, EditStyle};
use rustynotes_core::pdf::pages::{self, PageOpReport, SplitReport};
use rustynotes_core::pdf::TileRect;
use rustynotes_core::pdf::pictures::{self, MoveTarget, PictureRef, PictureReport, RemovalMethod};
use rustynotes_core::pdf::object_edit::PageObject;
use rustynotes_core::assemble::{Assembly, PagePlan};
use rustynotes_core::search::{Hit, LibraryOptions, LibraryReport, SearchReport};
use rustynotes_core::doc::{CloudRow, FolderNode, RecentFile, RecentStore};
use rustynotes_core::marks::{ImageMark, InkStroke, MarkId, RectMark, StrokeKind, TextBox};
use rustynotes_core::model::{BBox, PdfPoint};
use rustynotes_core::ppt;
use rustynotes_core::model::{Note, NoteId};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::http::{Response, StatusCode, Uri};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::AppState;

#[derive(Serialize)]
pub struct HashWarningDto {
    pub stored: String,
    pub current: String,
}

#[derive(Serialize)]
pub struct OpenResult {
    pub path: String,
    /// The PDF the pages are read from. The same as `path` unless the file is a
    /// presentation, whose pages come from a converted copy in the app's cache.
    pub render_path: String,
    pub file_hash: String,
    pub page_count: usize,
    pub pages: Vec<PageSize>,
    pub hash_warning: Option<HashWarningDto>,
}

#[derive(Serialize)]
pub struct ExportResult {
    pub annotations_written: usize,
    pub pages_touched: usize,
}

const NO_DOCUMENT: &str = "no document is open";

/* ----------------------------------------------------------- presentations */

/// The interface shows this when a deck needs the converter, and offers it there.
pub const PPT_NEEDS_ENGINE: &str = "ppt-needs-engine";
/// A deck that could not be converted: the rest of the sentence follows.
pub const PPT_FAILED: &str = "ppt-conversion-failed|";

/// One install, as the interface starts and stops it.
pub struct PptInstall {
    /// True while a download runs, so a second press does nothing.
    pub running: AtomicBool,
    /// Set by `ppt_cancel`; the download checks it between chunks.
    pub cancel: Arc<AtomicBool>,
}

impl Default for PptInstall {
    fn default() -> Self {
        Self {
            running: AtomicBool::new(false),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// What the interface needs to offer the converter and to show it working.
#[derive(Serialize, Clone)]
pub struct PptStatus {
    /// False when this build carries no pinned package: nothing is offered.
    pub pinned: bool,
    pub installed: bool,
    pub version: String,
    pub licence: String,
    pub source_url: String,
    /// Size of the one-time download, and what it takes on disk.
    pub compressed_bytes: u64,
    pub unpacked_bytes: u64,
    /// Bytes already downloaded, so a resumed offer can say so.
    pub partial_bytes: u64,
    pub running: bool,
    pub engine_version: Option<String>,
}

/// One progress report from an install.
#[derive(Serialize, Clone)]
pub struct PptInstallEvent {
    pub phase: String,
    pub received: u64,
    pub total: u64,
    pub error: Option<String>,
}

/// The converter's folder inside the app's data directory.
pub fn ppt_root(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|dir| dir.join("ppt"))
        .map_err(|err| err.to_string())
}

/// What the converter's state is right now.
pub fn ppt_report(app: &AppHandle, running: bool) -> Result<PptStatus, String> {
    let root = ppt_root(app)?;
    let installer = ppt::Installer::new(&root);
    let installed = installer.installed();
    let engine_version = installed.as_ref().and_then(|engine| engine.version());
    Ok(PptStatus {
        pinned: ppt::PACKAGE.is_pinned(),
        installed: installed.is_some(),
        version: ppt::PACKAGE.version.to_owned(),
        licence: ppt::PACKAGE.licence.to_owned(),
        source_url: ppt::PACKAGE.source_url.to_owned(),
        compressed_bytes: ppt::PACKAGE.compressed_bytes,
        unpacked_bytes: ppt::PACKAGE.unpacked_bytes,
        partial_bytes: installer.partial_bytes(&ppt::PACKAGE),
        running,
        engine_version,
    })
}

/// Where a file's pages come from.
enum Renderable {
    /// A PDF: the file itself.
    Plain(PathBuf),
    /// A presentation: the deck, and the PDF converted from it.
    Converted { source: PathBuf, pdf: PathBuf },
}

/// Resolves a path the reader picked into the PDF its pages are read from.
///
/// A presentation that has not been converted yet is converted here, which is the only
/// slow step in opening a document; everything after it is the ordinary PDF path.
fn renderable(app: &AppHandle, path: &str) -> Result<Renderable, String> {
    let source = PathBuf::from(path);
    if !ppt::is_presentation(&source) {
        return Ok(Renderable::Plain(source));
    }
    let root = ppt_root(app)?;
    let installer = ppt::Installer::new(&root);
    let engine = installer
        .installed()
        .ok_or_else(|| PPT_NEEDS_ENGINE.to_owned())?;
    let prepared = ppt::prepare(&engine, &root.join("cache"), &source)
        .map_err(|err| format!("{PPT_FAILED}{err}"))?;
    Ok(Renderable::Converted {
        source: prepared.source,
        pdf: prepared.pdf,
    })
}

/// Refuses a write to a document whose pages are a conversion.
fn writable(session: &Session) -> Result<(), String> {
    if session.is_converted() {
        Err("this is a converted presentation: its pages can be marked, searched and exported, but the deck itself is never changed".to_owned())
    } else {
        Ok(())
    }
}

/// Opens the session for a path, converting a deck first when it is one.
fn open_session(app: &AppHandle, path: &str) -> Result<(Session, Option<HashWarningDto>), String> {
    let (session, warning) = match renderable(app, path)? {
        Renderable::Plain(pdf) => Session::open(&pdf).map_err(|err| err.to_string())?,
        Renderable::Converted { source, pdf } => {
            Session::open_converted(&source, &pdf).map_err(|err| err.to_string())?
        }
    };
    Ok((
        session,
        warning.map(|w| HashWarningDto {
            stored: w.stored,
            current: w.current,
        }),
    ))
}

/// Opens a document the reader picked: a PDF as it is, a presentation through the
/// converter. Returns the same result as `open_pdf`.
#[tauri::command]
pub async fn open_document(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<OpenResult, String> {
    /* The conversion runs off the main thread: a 43-slide deck takes seconds, and the
       window must not freeze while it does. */
    let worker = app.clone();
    let target = path.clone();
    let opened = tauri::async_runtime::spawn_blocking(move || open_session(&worker, &target))
        .await
        .map_err(|err| err.to_string())??;

    let (mut session, warning) = opened;
    if let Ok(store) = library_store(&app, &state) {
        session.attach_recent_store(store);
    }
    let pages = session.page_sizes().to_vec();
    let render_path = session.render_path().to_string_lossy().into_owned();
    let file_hash = session.file_hash().to_string();
    let page_count = session.page_count();
    let result = OpenResult {
        path: path.clone(),
        render_path,
        file_hash,
        page_count,
        pages,
        hash_warning: warning,
    };
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    *guard = Some(session);
    Ok(result)
}

/// The converter's state, for the sheet that offers it.
#[tauri::command]
pub fn ppt_status(app: AppHandle, state: State<'_, AppState>) -> Result<PptStatus, String> {
    let running = state.ppt.running.load(Ordering::SeqCst);
    ppt_report(&app, running)
}

/// Starts the one-time download and unpack, reporting progress as events.
///
/// Returns at once: the window keeps working while the download runs, and a deck opened
/// meanwhile simply asks again and finds the converter still missing.
#[tauri::command]
pub fn ppt_install(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if state.ppt.running.swap(true, Ordering::SeqCst) {
        return Err("the converter is already being downloaded".to_owned());
    }
    state.ppt.cancel.store(false, Ordering::SeqCst);

    let root = ppt_root(&app)?;
    let handle = app.clone();
    let cancel = Arc::clone(&state.ppt.cancel);
    std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let installer = ppt::Installer::new(&root);
        let emitter = handle.clone();
        let outcome = installer.install(
            &ppt::PACKAGE,
            &mut |progress| {
                let _ = emitter.emit(
                    "ppt://install",
                    PptInstallEvent {
                        phase: progress.phase.as_str().to_owned(),
                        received: progress.received,
                        total: progress.total,
                        error: None,
                    },
                );
            },
            &cancel,
        );
        let event = match outcome {
            Ok(_) => PptInstallEvent {
                phase: "done".to_owned(),
                received: ppt::PACKAGE.compressed_bytes,
                total: ppt::PACKAGE.compressed_bytes,
                error: None,
            },
            Err(err) => PptInstallEvent {
                phase: "failed".to_owned(),
                received: 0,
                total: 0,
                error: Some(err.to_string()),
            },
        };
        let _ = handle.emit("ppt://install", event);
        state.ppt.running.store(false, Ordering::SeqCst);
    });
    Ok(())
}

/// Stops a running download. The bytes already fetched are kept for the next attempt.
#[tauri::command]
pub fn ppt_cancel(state: State<'_, AppState>) -> Result<(), String> {
    state.ppt.cancel.store(true, Ordering::SeqCst);
    Ok(())
}

/// Removes the converter and every conversion it made.
#[tauri::command]
pub fn ppt_remove(app: AppHandle) -> Result<(), String> {
    let root = ppt_root(&app)?;
    ppt::Installer::new(&root)
        .remove()
        .map_err(|err| err.to_string())?;
    let _ = ppt::sweep(&root.join("cache"), 0);
    Ok(())
}

const POISONED: &str = "document state is unavailable";

#[tauri::command]
pub fn open_pdf(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<OpenResult, String> {
    /* A fresh read of a file replaces whatever was kept warm for it. The kept
       copy is the file as it stood when the tab was left, and the file may have
       been restored or replaced since, so it is let go rather than trusted. */
    if let Ok(mut parked) = state.parked.lock() {
        parked.retain(|entry| entry.path != path);
    }
    let (mut session, warning) = open_session(&app, &path)?;
    if let Ok(store) = library_store(&app, &state) {
        session.attach_recent_store(store);
    }
    let pages = session.page_sizes().to_vec();
    let render_path = session.render_path().to_string_lossy().into_owned();
    let result = OpenResult {
        path: path.clone(),
        render_path,
        file_hash: session.file_hash().to_string(),
        page_count: session.page_count(),
        pages,
        hash_warning: warning.map(|w| HashWarningDto {
            stored: w.stored,
            current: w.current,
        }),
    };
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    *guard = Some(session);
    Ok(result)
}

#[tauri::command]
pub fn close_pdf(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    *guard = None;
    Ok(())
}

/// What accepting the hash warning did.
#[derive(Serialize)]
pub struct HashAcceptResult {
    /// Notes, strokes, boxes, covers and pictures that moved to the current hash.
    pub moved: usize,
    /// The hashes they came from.
    pub from: Vec<String>,
    /// Marks that were already filed under the current hash, which the moved ones join.
    pub already_here: usize,
    /// The hash the marks are filed under now.
    pub file_hash: String,
}

/// Accepts the warning that the open file changed outside the app.
///
/// The marks are re-keyed to the hash the file has now, so they come back into view in
/// the same session, and the recorded hash is written, so the warning does not come back
/// on every open.
#[tauri::command]
pub fn hash_accept(state: State<'_, AppState>) -> Result<HashAcceptResult, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_owned())?;
    let report = session.accept_hash_change().map_err(|err| err.to_string())?;
    Ok(HashAcceptResult {
        moved: report.moved,
        from: report.from,
        already_here: report.already_here,
        file_hash: report.file_hash,
    })
}

/* ------------------------------------------------------------- tab sessions */

/// How many files the instant mode may keep warm at once. The byte budget is
/// the real limit; this is only a backstop against a pile of small files.
const MAX_PARKED: usize = 8;

/// A session kept warm for a tab the reader switched away from, with what it
/// costs, so the budget can be kept without asking the allocator.
pub struct ParkedSession {
    path: String,
    bytes: u64,
    session: Session,
}

#[derive(Serialize)]
pub struct ParkedReport {
    pub kept: usize,
    pub bytes: u64,
}

#[derive(Serialize)]
pub struct TabSwap {
    pub path: String,
    pub file_hash: String,
    pub page_count: usize,
    pub pages: Vec<PageSize>,
    pub hash_warning: Option<HashWarningDto>,
    /// True when the file came back from the kept set: nothing was re-read.
    pub reused: bool,
    /// Sessions kept warm after this call, and what they hold together.
    pub kept: usize,
    pub bytes: u64,
    /// True when the tab we left could not be kept inside the budget, so it
    /// will have to be read again the next time it is picked.
    pub refused: bool,
}

/// What a kept session costs: the file it read, plus an allowance for the
/// parsed page structures and the text index built from it. The allocator is
/// never asked, so this is an estimate, not a measurement.
fn session_bytes(path: &Path, pages: usize) -> u64 {
    let file = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    file + (pages as u64) * 256 * 1024
}

fn parked_bytes(parked: &[ParkedSession]) -> u64 {
    parked.iter().map(|entry| entry.bytes).sum()
}

/// Switch the open document to `path`, keeping the one we leave behind when
/// `keep` is set. A file already kept warm comes back without being read or
/// indexed again; the budget decides what may be kept, never the tab count.
#[tauri::command]
pub fn activate_pdf(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    keep: bool,
    budget_bytes: u64,
) -> Result<TabSwap, String> {
    let budget = budget_bytes.max(64 * 1024 * 1024);

    /* Off the kept set, if it is there: the whole point of the setting is that
       this file is not read again. */
    let warm = {
        let mut parked = state.parked.lock().map_err(|_| POISONED.to_string())?;
        match parked.iter().position(|entry| entry.path == path) {
            Some(index) => Some(parked.remove(index)),
            None => None,
        }
    };

    let (session, warning, reused) = match warm {
        Some(entry) => (entry.session, None, true),
        None => {
            let (mut opened, warning) = open_session(&app, &path)?;
            if let Ok(store) = library_store(&app, &state) {
                opened.attach_recent_store(store);
            }
            (opened, warning, false)
        }
    };

    let page_count = session.page_count();
    let file_hash = session.file_hash().to_string();
    let pages = session.page_sizes().to_vec();
    let hash_warning = warning.map(|w| HashWarningDto {
        stored: w.stored,
        current: w.current,
    });

    /* Park what we are leaving. The oldest goes first when the budget is full,
       and a file that will not fit at all is let go instead of kept: an
       unbounded cache is the crash this setting must not cause. */
    let (kept, bytes, refused) = {
        let mut parked = state.parked.lock().map_err(|_| POISONED.to_string())?;
        let mut current = state.session.lock().map_err(|_| POISONED.to_string())?;
        let mut refused = false;
        if let Some(leaving) = current.take() {
            if keep {
                let leaving_path = leaving.path().to_string_lossy().into_owned();
                let cost = session_bytes(leaving.path(), leaving.page_count());
                parked.retain(|entry| entry.path != leaving_path);
                while !parked.is_empty()
                    && (parked.len() >= MAX_PARKED || parked_bytes(&parked) + cost > budget)
                {
                    parked.remove(0);
                }
                if parked_bytes(&parked) + cost <= budget {
                    parked.push(ParkedSession {
                        path: leaving_path,
                        bytes: cost,
                        session: leaving,
                    });
                } else {
                    refused = true;
                }
            }
        }
        *current = Some(session);
        (parked.len(), parked_bytes(&parked), refused)
    };

    Ok(TabSwap {
        path,
        file_hash,
        page_count,
        pages,
        hash_warning,
        reused,
        kept,
        bytes,
        refused,
    })
}

/// Let go of the sessions kept for tabs: all of them, or just one.
#[tauri::command]
pub fn drop_parked(
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<ParkedReport, String> {
    let mut parked = state.parked.lock().map_err(|_| POISONED.to_string())?;
    match path {
        Some(one) => parked.retain(|entry| entry.path != one),
        None => parked.clear(),
    }
    Ok(ParkedReport {
        kept: parked.len(),
        bytes: parked_bytes(&parked),
    })
}

/// The URL the webview should load for a rendered page. Rust decides the
/// platform shape so the frontend never guesses.
///
/// The URL carries the write the open document describes. A page image is keyed by
/// its URL, so without that number the webview answers a request for a re-render
/// with the picture it already has, and an edit lands in the file but never on the
/// page in front of the reader.
#[tauri::command]
pub fn page_url(state: State<'_, AppState>, page: usize, width: u32) -> String {
    let version = state
        .session
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|session| session.render_generation()))
        .unwrap_or(0);
    if cfg!(windows) {
        format!("http://rnpage.localhost/page/{page}?w={width}&v={version}")
    } else {
        format!("rnpage://localhost/page/{page}?w={width}&v={version}")
    }
}

/// The URL for one box of a rendered page.
///
/// The box is in the pixels of the page render at `width`, the grid the page image the
/// webview already holds is drawn on, so the answer can be laid over that image. It
/// carries the same write number as the page itself: a tile is only ever the picture of
/// the page as it is at that write, never of an older one.
#[tauri::command]
pub fn page_tile_url(
    state: State<'_, AppState>,
    page: usize,
    width: u32,
    x: u32,
    y: u32,
    tile_width: u32,
    tile_height: u32,
) -> String {
    let version = state
        .session
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|session| session.render_generation()))
        .unwrap_or(0);
    let query = format!("w={width}&x={x}&y={y}&tw={tile_width}&th={tile_height}&v={version}");
    if cfg!(windows) {
        format!("http://rnpage.localhost/tile/{page}?{query}")
    } else {
        format!("rnpage://localhost/tile/{page}?{query}")
    }
}

#[tauri::command]
pub fn suppressed_tile_url(
    state: State<'_, AppState>,
    page: usize,
    start: usize,
    end: usize,
    width: u32,
    x: u32,
    y: u32,
    tile_width: u32,
    tile_height: u32,
) -> String {
    let version = state
        .session
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|session| session.render_generation()))
        .unwrap_or(0);
    let query = format!(
        "start={start}&end={end}&w={width}&x={x}&y={y}&tw={tile_width}&th={tile_height}&v={version}"
    );
    if cfg!(windows) {
        format!("http://rnpage.localhost/suppressed/{page}?{query}")
    } else {
        format!("rnpage://localhost/suppressed/{page}?{query}")
    }
}

#[tauri::command]
pub fn page_words(state: State<'_, AppState>, page: usize) -> Result<PageWords, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.page_words(page).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn notes_for_page(state: State<'_, AppState>, page: usize) -> Result<Vec<Note>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.notes_for_page(page).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn all_notes(state: State<'_, AppState>) -> Result<Vec<Note>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.all_notes().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn insert_note(
    state: State<'_, AppState>,
    draft: NoteDraft,
    now: i64,
) -> Result<Note, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.insert_note(draft, now).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_note(
    state: State<'_, AppState>,
    id: NoteId,
    body: String,
    tag: Option<String>,
    now: i64,
) -> Result<Note, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .update_note(id, body, tag, now)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_note(state: State<'_, AppState>, id: NoteId) -> Result<bool, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.delete_note(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn export_pdf(state: State<'_, AppState>, output: String) -> Result<ExportResult, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    let report = session
        .export(Path::new(&output))
        .map_err(|e| e.to_string())?;
    Ok(ExportResult {
        annotations_written: report.annotations_written,
        pages_touched: report.pages_touched,
    })
}



/// Counts the pages of a PDF on disk, without opening it as the session document.
#[tauri::command]
pub fn pdf_page_count(path: String) -> Result<usize, String> {
    count_pdf_pages(Path::new(&path)).map_err(|e| e.to_string())
}

/// One output page in a plan the frontend sends.
#[derive(Deserialize)]
pub struct PlanEntry {
    /// Which input document: 0 is the open document, 1.. are the merged files.
    pub source: usize,
    /// Page in that source, or a value the backend reads as "insert a blank page".
    pub page_index: usize,
    /// Degrees to add to the page's own rotation: 0, 90, 180 or 270.
    pub rotation: i32,
}

#[derive(Serialize)]
pub struct PlanExportResult {
    pub pages_written: usize,
    pub annotations_written: usize,
    pub pages_touched: usize,
    pub skipped_notes: usize,
    pub skipped_strokes: usize,
    pub skipped_boxes: usize,
    pub skipped_rects: usize,
    pub skipped_images: usize,
    pub image_failures: usize,
    /// Output page index of every image that could not be placed.
    pub image_failure_pages: Vec<usize>,
}

/// Exports the open document with a page plan: reorder, rotate, drop, insert and merge.
#[tauri::command]
pub fn export_pdf_with_plan(
    state: State<'_, AppState>,
    output: String,
    pages: Vec<PlanEntry>,
    merged: Vec<String>,
    blank_size: Option<(f32, f32)>,
) -> Result<PlanExportResult, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    let assembly = Assembly {
        pages: pages
            .into_iter()
            .map(|entry| PagePlan {
                source: entry.source,
                page_index: entry.page_index,
                rotation: entry.rotation,
            })
            .collect(),
        blank_size,
    };
    let merged: Vec<std::path::PathBuf> = merged.into_iter().map(std::path::PathBuf::from).collect();
    let report = session
        .export_with_plan(Path::new(&output), &assembly, &merged)
        .map_err(|e| e.to_string())?;
    Ok(PlanExportResult {
        pages_written: assembly.pages.len(),
        annotations_written: report.annotations.annotations_written,
        pages_touched: report.annotations.pages_touched,
        skipped_notes: report.annotations.skipped_notes,
        skipped_strokes: report.annotations.skipped_strokes,
        skipped_boxes: report.annotations.skipped_boxes,
        skipped_rects: report.annotations.skipped_rects,
        skipped_images: report.annotations.skipped_images,
        image_failures: report.image_failures.len(),
        image_failure_pages: report
            .image_failures
            .iter()
            .map(|failure| failure.page_index)
            .collect(),
    })
}

#[tauri::command]
pub fn strokes_for_page(state: State<'_, AppState>, page: usize) -> Result<Vec<InkStroke>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.strokes_for_page(page).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_stroke(
    state: State<'_, AppState>,
    page: usize,
    points: Vec<PdfPoint>,
    color: [u8; 3],
    width: f32,
    kind: Option<String>,
    alpha: Option<f32>,
    now: i64,
) -> Result<InkStroke, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    let kind = match kind.as_deref() {
        None | Some("pen") => StrokeKind::Pen,
        Some("highlighter") => StrokeKind::Highlighter,
        Some(other) => return Err(format!("unknown stroke kind {other}")),
    };
    let alpha = alpha.unwrap_or(1.0);
    session
        .add_stroke(page, points, color, width, kind, alpha, now)
        .map_err(|e| e.to_string())
}

/// Changes a stroke's colour, width and opacity without moving it.
#[tauri::command]
pub fn restyle_stroke(
    state: State<'_, AppState>,
    id: MarkId,
    color: [u8; 3],
    width: f32,
    alpha: f32,
    now: i64,
) -> Result<InkStroke, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .restyle_stroke(id, color, width, alpha, now)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_stroke(state: State<'_, AppState>, id: MarkId) -> Result<bool, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.delete_stroke(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn boxes_for_page(state: State<'_, AppState>, page: usize) -> Result<Vec<TextBox>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.boxes_for_page(page).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_box(
    state: State<'_, AppState>,
    page: usize,
    bbox: BBox,
    text: String,
    color: [u8; 3],
    font_size: f32,
    now: i64,
) -> Result<TextBox, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .add_box(page, bbox, text, color, font_size, now)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_box(
    state: State<'_, AppState>,
    id: MarkId,
    bbox: Option<BBox>,
    text: Option<String>,
    now: i64,
) -> Result<TextBox, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .update_box(id, bbox, text, now)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn move_box(
    state: State<'_, AppState>,
    id: MarkId,
    page_index: usize,
    bbox: BBox,
    now: i64,
) -> Result<TextBox, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .move_box_mark(id, page_index, bbox, now)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_box(state: State<'_, AppState>, id: MarkId) -> Result<bool, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.delete_box(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn search(state: State<'_, AppState>, query: String, limit: usize) -> Result<Vec<Hit>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.search(&query, limit).map_err(|e| e.to_string())
}

/// Searches the open document, text and notes together, with a full report.
#[tauri::command]
pub fn search_report(
    state: State<'_, AppState>,
    query: String,
    limit: usize,
    case_sensitive: bool,
) -> Result<SearchReport, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .search_report(&query, limit, case_sensitive)
        .map_err(|err| err.to_string())
}

/// Searches every PDF in a folder, returning each file's matches.
#[tauri::command]
pub fn search_library(
    folder: String,
    query: String,
    recursive: bool,
    max_files: usize,
    case_sensitive: bool,
    hit_limit: usize,
    request_id: String,
) -> Result<LibraryReport, String> {
    rustynotes_core::search::search_folder(
        Path::new(&folder),
        &query,
        &LibraryOptions {
            case_sensitive,
            recursive,
            max_files,
            hit_limit,
            request_id,
        },
    )
    .map_err(|err| err.to_string())
}

#[tauri::command]
pub fn page_thumbnail(state: State<'_, AppState>, page: usize, max_width_px: u32) -> Result<Vec<u8>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.page_thumbnail(page, max_width_px).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn record_recent(state: State<'_, AppState>, last_page: usize, now: i64) -> Result<(), String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.record_recent(last_page, now).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn recent_files(state: State<'_, AppState>, limit: usize) -> Result<Vec<RecentFile>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.recent_files(limit).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_recent(state: State<'_, AppState>, path: String) -> Result<bool, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.remove_recent(&path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn clear_recent(state: State<'_, AppState>) -> Result<(), String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.clear_recent().map_err(|e| e.to_string())
}

/// Opens the library database on first use, so the shell can list the library and
/// its folders before any document is open.
fn library_store(
    app: &AppHandle,
    state: &State<'_, AppState>,
) -> Result<RecentStore, String> {
    let mut guard = state.recent.lock().map_err(|_| POISONED.to_string())?;
    if let Some(store) = guard.as_ref() {
        return Ok(store.clone());
    }
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let store = RecentStore::open(&dir.join("recent.sqlite")).map_err(|e| e.to_string())?;
    *guard = Some(store.clone());
    Ok(store)
}

/// The library, newest first, with each file's folder.
#[tauri::command]
pub fn library_files(
    app: AppHandle,
    state: State<'_, AppState>,
    limit: usize,
) -> Result<Vec<RecentFile>, String> {
    library_store(&app, &state)?
        .list(limit)
        .map_err(|e| e.to_string())
}

/* ------------------------------------------------------------ library folder */

/// The folder the library refreshes from, or `null` when none is set.
#[tauri::command]
pub fn library_folder_get(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<String>, String> {
    let store = library_store(&app, &state)?;
    let folder = store.library_folder().map_err(|e| e.to_string())?;
    Ok(folder.map(|path| path.to_string_lossy().into_owned()))
}

/// Stores the folder the library refreshes from. An empty string clears it.
///
/// The path is kept as he gave it and is not required to exist yet: a Drive folder
/// can be signed out or still syncing, and the refresh reports that rather than the
/// choice being thrown away.
#[tauri::command]
pub fn library_folder_set(
    app: AppHandle,
    state: State<'_, AppState>,
    folder: String,
) -> Result<Option<String>, String> {
    let store = library_store(&app, &state)?;
    let trimmed = folder.trim();
    if trimmed.is_empty() {
        store.clear_library_folder().map_err(|e| e.to_string())?;
        return Ok(None);
    }
    let path = Path::new(trimmed);
    store.set_library_folder(path).map_err(|e| e.to_string())?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// What one library refresh did, in the shape the shell shows.
#[derive(Serialize)]
pub struct LibraryRefresh {
    /// The folder swept, or `null` when none is set.
    pub folder: Option<String>,
    /// `unset`, `ok`, `missing`, `not_a_folder` or `unreadable`.
    pub status: &'static str,
    /// PDFs this sweep added.
    pub imported: usize,
    /// PDFs the library already had.
    pub known: usize,
    /// Entries passed over: not a PDF, or a file the app wrote itself.
    pub skipped: usize,
    /// PDFs whose page count could not be read; they are left out.
    pub unreadable: usize,
    /// One line for the library when the sweep could not happen at all.
    pub message: Option<String>,
}

impl LibraryRefresh {
    fn unset() -> Self {
        Self {
            folder: None,
            status: "unset",
            imported: 0,
            known: 0,
            skipped: 0,
            unreadable: 0,
            message: None,
        }
    }

    fn failed(folder: String, status: &'static str, message: String) -> Self {
        Self {
            folder: Some(folder),
            status,
            imported: 0,
            known: 0,
            skipped: 0,
            unreadable: 0,
            message: Some(message),
        }
    }
}

/// Sweeps the stored folder and adds the PDFs the library does not have yet.
///
/// Read-only towards the folder: it lists it, reads page counts and writes nothing
/// inside it. A folder that is missing or unreadable is reported in one line and the
/// library keeps working with the handouts it already has.
#[tauri::command]
pub fn library_refresh(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<LibraryRefresh, String> {
    refresh_from_folder(&app, &state)
}

/// The refresh itself, shared by the command and the launch in `lib.rs`.
pub(crate) fn refresh_from_folder(
    app: &AppHandle,
    state: &State<'_, AppState>,
) -> Result<LibraryRefresh, String> {
    let store = library_store(app, state)?;
    let Some(folder) = store.library_folder().map_err(|e| e.to_string())? else {
        return Ok(LibraryRefresh::unset());
    };
    let folder_text = folder.to_string_lossy().into_owned();
    let facts = &state.facts;
    let swept = rustynotes_core::scan::scan_folder(&folder, &store, unix_now(), |path| {
        facts.page_facts(path).ok().map(|found| found.page_count)
    });
    match swept {
        Ok(report) => Ok(LibraryRefresh {
            folder: Some(report.folder),
            status: "ok",
            imported: report.imported,
            known: report.known,
            skipped: report.skipped,
            unreadable: report.unreadable,
            message: None,
        }),
        Err(rustynotes_core::scan::ScanError::Missing) => Ok(LibraryRefresh::failed(
            folder_text.clone(),
            "missing",
            format!(
                "The library folder is not there: {folder_text}. The library still shows the handouts it knows."
            ),
        )),
        Err(rustynotes_core::scan::ScanError::NotAFolder) => Ok(LibraryRefresh::failed(
            folder_text.clone(),
            "not_a_folder",
            format!(
                "The library folder is not a folder: {folder_text}. The library still shows the handouts it knows."
            ),
        )),
        Err(rustynotes_core::scan::ScanError::Unreadable(reason)) => Ok(LibraryRefresh::failed(
            folder_text.clone(),
            "unreadable",
            format!(
                "The library folder could not be read: {folder_text} ({reason}). The library still shows the handouts it knows."
            ),
        )),
    }
}

/* ------------------------------------------------- the folder in the cloud */

/// The key this app talks to Drive with.
///
/// The one saved in Settings first, then `RUSTYNOTES_DRIVE_API_KEY` from the
/// environment. No key is compiled into this source, so a fresh install has no
/// Drive access until one is supplied. The key is never sent back to the
/// interface and never printed.
fn drive_key(store: &RecentStore) -> String {
    if let Ok(Some(saved)) = store.drive_api_key() {
        let trimmed = saved.trim().to_owned();
        if !trimmed.is_empty() {
            return trimmed;
        }
    }
    std::env::var("RUSTYNOTES_DRIVE_API_KEY")
        .ok()
        .map(|key| key.trim().to_owned())
        .filter(|key| !key.is_empty())
        .unwrap_or_default()
}

/// The folder downloaded copies live in: the app's own data folder, never the
/// handouts folder and never the Drive folder.
fn drive_cache_root(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let root = dir.join("drive");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    Ok(root)
}

/// Bytes the cache is holding for one folder.
///
/// Measured from the folder on disk rather than from the rows: a copy outlives
/// the row when the folder is unlinked, and a cap that only counted rows would
/// let the next link run past it.
fn folder_kept_bytes(app: &AppHandle, folder_id: &str) -> u64 {
    let Ok(root) = drive_cache_root(app) else {
        return 0;
    };
    let dir = rustynotes_core::drive::cache_dir(&root, folder_id);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.metadata().ok())
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
        .sum()
}

/// One cloud row as the library shows it.
#[derive(Serialize)]
pub struct CloudFileView {
    pub id: String,
    pub name: String,
    pub mime_type: Option<String>,
    pub size: Option<u64>,
    pub modified: Option<String>,
    /// Whether the row is a handout at all. A row that is not is listed and
    /// never opened, fetched or opened by the app.
    pub is_pdf: bool,
    pub downloaded: bool,
    pub local_path: Option<String>,
    pub fetched_at: Option<i64>,
    /// Whether the copy on disk is older than the file the folder has now. The copy is
    /// kept; this is what lets the library offer the new version instead of calling a
    /// stale copy "offline".
    pub needs_update: bool,
}

impl CloudFileView {
    fn of(row: &CloudRow) -> Self {
        Self {
            id: row.file_id.clone(),
            name: row.name.clone(),
            mime_type: row.mime_type.clone(),
            size: row.size,
            modified: row.modified.clone(),
            is_pdf: row.is_pdf,
            downloaded: row.is_downloaded(),
            local_path: row.local_path.clone(),
            fetched_at: row.fetched_at,
            needs_update: row.needs_update(),
        }
    }
}

/// Everything the shell needs to draw the cloud side of the library.
#[derive(Serialize)]
pub struct CloudState {
    pub folder_id: Option<String>,
    pub auto_download: bool,
    pub files: Vec<CloudFileView>,
    /// Bytes this folder is keeping in the cache.
    pub kept_bytes: u64,
    /// Whether this build has a key at all, so the interface can say so once
    /// instead of failing on every click.
    pub key_set: bool,
}

fn cloud_state(app: &AppHandle, state: &State<'_, AppState>) -> Result<CloudState, String> {
    let store = library_store(app, state)?;
    let folder_id = store.drive_folder().map_err(|e| e.to_string())?;
    let auto_download = store.drive_auto_download().map_err(|e| e.to_string())?;
    let rows = match &folder_id {
        Some(folder) => store.cloud_files(folder).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };
    let kept_bytes = folder_id
        .as_deref()
        .map(|folder| folder_kept_bytes(app, folder))
        .unwrap_or(0);
    let key_set = !drive_key(&store).is_empty();
    Ok(CloudState {
        folder_id,
        auto_download,
        files: rows.iter().map(CloudFileView::of).collect(),
        kept_bytes,
        key_set,
    })
}

/// What one cloud refresh did, with the state it left behind.
#[derive(Serialize)]
pub struct CloudRefresh {
    /// `unset`, `ok`, `no_key` or `error`.
    pub status: &'static str,
    pub listed: usize,
    /// Whether the listing stopped at the row cap.
    pub truncated: bool,
    pub message: Option<String>,
    pub state: CloudState,
}

/// What one "download all" run did.
#[derive(Serialize)]
pub struct CloudBulk {
    pub downloaded: usize,
    pub not_pdf: usize,
    pub already: usize,
    pub over_count: usize,
    pub over_size: usize,
    pub failed: usize,
    pub bytes: u64,
    /// One line for the library when something was left out or went wrong.
    pub message: Option<String>,
    pub state: CloudState,
}

/// The cloud side of the library as it stands, with no network call.
#[tauri::command]
pub fn drive_state(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<CloudState, String> {
    cloud_state(&app, &state)
}

/// Points the library at a Drive folder, from the link he pasted.
///
/// A new folder starts with auto-download off and with no rows: the setting
/// belongs to the folder, and the folder's own rows arrive with the listing.
#[tauri::command]
pub fn drive_connect(
    app: AppHandle,
    state: State<'_, AppState>,
    link: String,
) -> Result<CloudState, String> {
    let folder_id = rustynotes_core::drive::folder_id_from_link(&link)
        .map_err(|err| err.to_string())?;
    let store = library_store(&app, &state)?;
    let previous = store.drive_folder().map_err(|e| e.to_string())?;
    if previous.as_deref() != Some(folder_id.as_str()) {
        // The old folder's rows go; the copies he already downloaded stay where
        // they are. Nothing the app saved is deleted because he pointed the
        // library somewhere else.
        if let Some(old) = previous {
            store.clear_cloud_folder(&old).map_err(|e| e.to_string())?;
        }
        store.set_drive_auto_download(false).map_err(|e| e.to_string())?;
    }
    store.set_drive_folder(&folder_id).map_err(|e| e.to_string())?;
    cloud_state(&app, &state)
}

/// Forgets the folder: its rows, its setting and its downloaded copies.
#[tauri::command]
pub fn drive_disconnect(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<CloudState, String> {
    let store = library_store(&app, &state)?;
    if let Some(folder) = store.drive_folder().map_err(|e| e.to_string())? {
        // Unlinking forgets the folder, not his downloads: the rows go and the
        // copies stay in the app's cache until he removes one himself.
        store.clear_cloud_folder(&folder).map_err(|e| e.to_string())?;
    }
    store.clear_drive_folder().map_err(|e| e.to_string())?;
    store.set_drive_auto_download(false).map_err(|e| e.to_string())?;
    cloud_state(&app, &state)
}

/// Turns auto-download on or off for the linked folder.
#[tauri::command]
pub fn drive_auto_set(
    app: AppHandle,
    state: State<'_, AppState>,
    on: bool,
) -> Result<CloudState, String> {
    let store = library_store(&app, &state)?;
    store.set_drive_auto_download(on).map_err(|e| e.to_string())?;
    cloud_state(&app, &state)
}

/// Lists the linked folder and keeps the rows. Nothing is downloaded here.
#[tauri::command]
pub async fn drive_list(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<CloudRefresh, String> {
    refresh_cloud(&app, &state)
}

/// The listing, shared by the command and the launch.
pub(crate) fn refresh_cloud(
    app: &AppHandle,
    state: &State<'_, AppState>,
) -> Result<CloudRefresh, String> {
    let store = library_store(app, state)?;
    let Some(folder_id) = store.drive_folder().map_err(|e| e.to_string())? else {
        return Ok(CloudRefresh {
            status: "unset",
            listed: 0,
            truncated: false,
            message: None,
            state: cloud_state(app, state)?,
        });
    };
    let key = drive_key(&store);
    if key.is_empty() {
        return Ok(CloudRefresh {
            status: "no_key",
            listed: 0,
            truncated: false,
            message: Some(
                "This build has no Drive API key, so the folder cannot be read.".to_owned(),
            ),
            state: cloud_state(app, state)?,
        });
    }
    let fetch = rustynotes_core::drive::UreqFetch;
    match rustynotes_core::drive::list_folder(&fetch, &folder_id, &key) {
        Ok(listing) => {
            store
                .upsert_cloud_files(&folder_id, &listing.files)
                .map_err(|e| e.to_string())?;
            adopt_cached_copies(app, &store, &folder_id);
            Ok(CloudRefresh {
                status: "ok",
                listed: listing.files.len(),
                truncated: listing.truncated,
                message: listing.truncated.then(|| {
                    format!(
                        "The folder has more than {} files; only the first {} are shown.",
                        rustynotes_core::drive::MAX_LISTED_FILES,
                        rustynotes_core::drive::MAX_LISTED_FILES
                    )
                }),
                state: cloud_state(app, state)?,
            })
        }
        Err(err) => Ok(CloudRefresh {
            status: "error",
            listed: 0,
            truncated: false,
            message: Some(cloud_error_line(&err)),
            state: cloud_state(app, state)?,
        }),
    }
}

/// Marks a row as downloaded when its copy is already in the cache.
///
/// Unlinking a folder forgets its rows but keeps its copies, so a folder linked
/// again would otherwise offer to fetch files it already has. The bytes are
/// checked again here: a file that is not a PDF is never adopted.
fn adopt_cached_copies(app: &AppHandle, store: &RecentStore, folder_id: &str) {
    let Ok(root) = drive_cache_root(app) else {
        return;
    };
    let dir = rustynotes_core::drive::cache_dir(&root, folder_id);
    let Ok(rows) = store.cloud_files(folder_id) else {
        return;
    };
    for row in rows.iter().filter(|row| !row.is_downloaded() && row.is_pdf) {
        let path = dir.join(rustynotes_core::drive::cache_file_name(&row.file_id));
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if !rustynotes_core::drive::header_is_pdf(&bytes) {
            continue;
        }
        let _ = store.set_cloud_local(folder_id, &row.file_id, &path, unix_now());
    }
}

/// One sentence for a Drive failure, in words the library can show.
fn cloud_error_line(err: &rustynotes_core::drive::DriveError) -> String {
    use rustynotes_core::drive::DriveError;
    match err {
        DriveError::Api { code, message } => match code {
            403 | 404 => format!(
                "The folder could not be read ({code}). Check that it is shared by link, then try again. Drive said: {message}"
            ),
            _ => format!("Drive answered {code}: {message}"),
        },
        other => other.to_string(),
    }
}

/// Saves the Drive API key he pasted, and answers with the state it unlocks.
#[tauri::command]
pub fn drive_key_set(
    app: AppHandle,
    state: State<'_, AppState>,
    key: String,
) -> Result<CloudState, String> {
    let store = library_store(&app, &state)?;
    store
        .set_drive_api_key(&key)
        .map_err(|e| e.to_string())?;
    cloud_state(&app, &state)
}

/// Forgets the saved key. The launch variable and the build's own key, if any,
/// still apply.
#[tauri::command]
pub fn drive_key_clear(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<CloudState, String> {
    let store = library_store(&app, &state)?;
    store.clear_drive_api_key().map_err(|e| e.to_string())?;
    cloud_state(&app, &state)
}

/// Downloads one file into the cache, after checking what it really is.
#[tauri::command]
pub async fn drive_download(
    app: AppHandle,
    state: State<'_, AppState>,
    file_id: String,
) -> Result<CloudFileView, String> {
    let store = library_store(&app, &state)?;
    let Some(folder_id) = store.drive_folder().map_err(|e| e.to_string())? else {
        return Err("no Drive folder is linked".to_owned());
    };
    let rows = store.cloud_files(&folder_id).map_err(|e| e.to_string())?;
    let row = rows
        .iter()
        .find(|row| row.file_id == file_id)
        .cloned()
        .ok_or_else(|| "that file is not in the linked folder".to_owned())?;
    /* The fetch and the write run off the IPC thread: a handout can take seconds
       to come down, and every other invoke waits while it does. */
    let done = tauri::async_runtime::spawn_blocking(move || {
        download_one(&app, &store, &folder_id, &row)
    })
    .await
    .map_err(|err| err.to_string())??;
    Ok(CloudFileView::of(&done))
}

/// Downloads every PDF the folder has that is not here yet, within the caps.
#[tauri::command]
pub async fn drive_download_all(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<CloudBulk, String> {
    let store = library_store(&app, &state)?;
    let Some(folder_id) = store.drive_folder().map_err(|e| e.to_string())? else {
        return Ok(CloudBulk {
            downloaded: 0,
            not_pdf: 0,
            already: 0,
            over_count: 0,
            over_size: 0,
            failed: 0,
            bytes: 0,
            message: Some("No Drive folder is linked.".to_owned()),
            state: cloud_state(&app, &state)?,
        });
    };
    // A bulk run starts from a fresh listing, so "download all" means the folder
    // as it is now and not as it was the last time the library was opened.
    let _ = refresh_cloud(&app, &state);
    let rows = store.cloud_files(&folder_id).map_err(|e| e.to_string())?;
    let files: Vec<rustynotes_core::drive::CloudFile> = rows
        .iter()
        .map(|row| rustynotes_core::drive::CloudFile {
            id: row.file_id.clone(),
            name: row.name.clone(),
            mime_type: row.mime_type.clone(),
            size: row.size,
            modified: row.modified.clone(),
            is_pdf: row.is_pdf,
        })
        .collect();
    let already: std::collections::HashSet<String> = rows
        .iter()
        .filter(|row| row.is_downloaded())
        .map(|row| row.file_id.clone())
        .collect();
    let kept = folder_kept_bytes(&app, &folder_id);
    let plan = rustynotes_core::drive::plan_download(&files, &already, kept);

    let report = CloudBulk {
        downloaded: 0,
        not_pdf: plan.not_pdf,
        already: plan.already,
        over_count: plan.over_count,
        over_size: plan.over_size,
        failed: 0,
        bytes: 0,
        message: None,
        state: CloudState {
            folder_id: None,
            auto_download: false,
            files: Vec::new(),
            kept_bytes: 0,
            key_set: true,
        },
    };
    let over = plan.over_count + plan.over_size;
    /* Every download runs off the IPC thread. A folder of handouts is minutes of
       network and disk, and the window has to keep answering while it happens. */
    let worker = app.clone();
    let mut report = tauri::async_runtime::spawn_blocking(move || {
        let mut report = report;
        for file in &plan.fetch {
            let Some(row) = rows.iter().find(|row| row.file_id == file.id) else {
                continue;
            };
            match download_one(&worker, &store, &folder_id, row) {
                Ok(done) => {
                    report.downloaded += 1;
                    report.bytes += done.size.unwrap_or(0);
                }
                Err(err) => {
                    report.failed += 1;
                    report.message.get_or_insert(err);
                }
            }
        }
        report
    })
    .await
    .map_err(|err| err.to_string())?;
    if report.message.is_none() && over > 0 {
        report.message = Some(format!(
            "Stopped at the app's limits: {over} file(s) are left for a later run."
        ));
    }
    report.state = cloud_state(&app, &state)?;
    Ok(report)
}

/// Downloads one row and records where its copy sits.
fn download_one(
    app: &AppHandle,
    store: &RecentStore,
    folder_id: &str,
    row: &CloudRow,
) -> Result<CloudRow, String> {
    use rustynotes_core::drive::{DriveError, MAX_FILE_BYTES, MAX_FOLDER_BYTES};
    if !row.is_pdf {
        return Err("That file is not a PDF, so the app will not download it.".to_owned());
    }
    let size = row.size.unwrap_or(0);
    if size > MAX_FILE_BYTES {
        return Err(format!(
            "That file is larger than the {} MB the app will fetch.",
            MAX_FILE_BYTES / (1024 * 1024)
        ));
    }
    // What the cache holds now, less this file's own copy if it is being
    // fetched again: the cap is about the disk, not about the rows.
    let own_copy = rustynotes_core::drive::cache_dir(&drive_cache_root(app)?, folder_id)
        .join(rustynotes_core::drive::cache_file_name(&row.file_id));
    let own_bytes = std::fs::metadata(&own_copy).map(|meta| meta.len()).unwrap_or(0);
    let kept = folder_kept_bytes(app, folder_id).saturating_sub(own_bytes);
    if kept.saturating_add(size) > MAX_FOLDER_BYTES {
        return Err(format!(
            "The folder is already keeping {} MB of {} MB. Clear a downloaded file first.",
            kept / (1024 * 1024),
            MAX_FOLDER_BYTES / (1024 * 1024)
        ));
    }
    let key = drive_key(store);
    if key.is_empty() {
        return Err("No Drive API key is saved. Paste one in Settings under Drive folder.".to_owned());
    }
    let fetch = rustynotes_core::drive::UreqFetch;
    let bytes = rustynotes_core::drive::fetch_pdf(&fetch, &row.file_id, &key).map_err(|err| {
        match err {
            DriveError::NotAPdf => {
                "The download was not a PDF, so nothing was saved. The folder may have been changed."
                    .to_owned()
            }
            other => other.to_string(),
        }
    })?;
    let dir = rustynotes_core::drive::cache_dir(&drive_cache_root(app)?, folder_id);
    let path = rustynotes_core::drive::save_download(&dir, &row.file_id, &bytes)
        .map_err(|err| err.to_string())?;
    store
        .set_cloud_local(folder_id, &row.file_id, &path, unix_now())
        .map_err(|e| e.to_string())?;
    let mut done = row.clone();
    done.local_path = Some(path.to_string_lossy().into_owned());
    done.fetched_at = Some(unix_now());
    Ok(done)
}

/// Deletes one downloaded copy and leaves the row in the cloud.
#[tauri::command]
pub fn drive_forget(
    app: AppHandle,
    state: State<'_, AppState>,
    file_id: String,
) -> Result<CloudState, String> {
    let store = library_store(&app, &state)?;
    let Some(folder_id) = store.drive_folder().map_err(|e| e.to_string())? else {
        return Err("no Drive folder is linked".to_owned());
    };
    let rows = store.cloud_files(&folder_id).map_err(|e| e.to_string())?;
    if let Some(row) = rows.iter().find(|row| row.file_id == file_id) {
        if let Some(path) = row.local_path.as_ref() {
            let _ = std::fs::remove_file(path);
        }
        store
            .clear_cloud_local(&folder_id, &file_id)
            .map_err(|e| e.to_string())?;
    }
    cloud_state(&app, &state)
}

/// Brings down new PDFs at launch, for a folder he marked to keep offline.
///
/// Called on its own thread: the window opens while this runs, and a slow or
/// unreachable Drive never holds up the app.
pub(crate) fn auto_download_at_launch(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(store) = library_store(app, &state) else {
        return;
    };
    let Ok(Some(_)) = store.drive_folder() else {
        return;
    };
    let Ok(true) = store.drive_auto_download() else {
        return;
    };
    match refresh_cloud(app, &state) {
        Ok(refresh) if refresh.status == "ok" => {
            let _ = download_all_quietly(app, &state);
        }
        Ok(refresh) => {
            if let Some(message) = refresh.message {
                eprintln!("drive refresh skipped: {message}");
            }
        }
        Err(err) => eprintln!("drive refresh skipped: {err}"),
    }
}

/// The bulk run without the command wrapper, for the launch.
fn download_all_quietly(
    app: &AppHandle,
    state: &State<'_, AppState>,
) -> Result<(), String> {
    let store = library_store(app, state)?;
    let Some(folder_id) = store.drive_folder().map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let rows = store.cloud_files(&folder_id).map_err(|e| e.to_string())?;
    let files: Vec<rustynotes_core::drive::CloudFile> = rows
        .iter()
        .map(|row| rustynotes_core::drive::CloudFile {
            id: row.file_id.clone(),
            name: row.name.clone(),
            mime_type: row.mime_type.clone(),
            size: row.size,
            modified: row.modified.clone(),
            is_pdf: row.is_pdf,
        })
        .collect();
    let already: std::collections::HashSet<String> = rows
        .iter()
        .filter(|row| row.is_downloaded())
        .map(|row| row.file_id.clone())
        .collect();
    let kept = folder_kept_bytes(app, &folder_id);
    let plan = rustynotes_core::drive::plan_download(&files, &already, kept);
    for file in &plan.fetch {
        if let Some(row) = rows.iter().find(|row| row.file_id == file.id) {
            if let Err(err) = download_one(app, &store, &folder_id, row) {
                eprintln!("drive download skipped: {err}");
            }
        }
    }
    Ok(())
}

/// Seconds since the Unix epoch, for the one place the backend needs a clock.
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(0))
        .unwrap_or(0)
}

/// The whole library in one call: the folder tree and the files it holds.
///
/// The sidebar draws from this alone. The folders carry their parent and their
/// counts, and the files carry the folder they are filed under, so the tree is
/// built without a call per folder.
#[derive(Serialize)]
pub struct LibraryTree {
    pub folders: Vec<FolderNode>,
    pub files: Vec<RecentFile>,
}

#[tauri::command]
pub fn library_tree(
    app: AppHandle,
    state: State<'_, AppState>,
    limit: usize,
) -> Result<LibraryTree, String> {
    let store = library_store(&app, &state)?;
    let folders = store.folder_tree().map_err(|e| e.to_string())?;
    let files = store.list(limit).map_err(|e| e.to_string())?;
    Ok(LibraryTree { folders, files })
}

/// Creates a folder under `parent_id`, or at the top level, and returns its id.
#[tauri::command]
pub fn folder_add(
    app: AppHandle,
    state: State<'_, AppState>,
    parent_id: Option<i64>,
    name: String,
    now: i64,
) -> Result<i64, String> {
    library_store(&app, &state)?
        .create_folder_in(parent_id, &name, now)
        .map_err(|e| e.to_string())
}

/// Renames a folder. Its children and its files follow it.
#[tauri::command]
pub fn folder_rename_id(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    name: String,
) -> Result<(), String> {
    library_store(&app, &state)?
        .rename_folder_by_id(id, &name)
        .map_err(|e| e.to_string())
}

/// Sets a folder's look. `null` leaves a part as it is; an empty string clears it.
#[tauri::command]
pub fn folder_set_style(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    colour: Option<String>,
    shape: Option<String>,
) -> Result<(), String> {
    library_store(&app, &state)?
        .set_folder_style(id, colour.as_deref(), shape.as_deref())
        .map_err(|e| e.to_string())
}

/// Marks a folder as a favourite, or takes the mark off.
#[tauri::command]
pub fn folder_set_favourite(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    favourite: bool,
) -> Result<(), String> {
    library_store(&app, &state)?
        .set_folder_favourite(id, favourite)
        .map_err(|e| e.to_string())
}

/// Deletes a folder. Its files become unfiled and its subfolders move up; nothing
/// leaves the library and nothing on disk is touched.
#[tauri::command]
pub fn folder_delete_id(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
) -> Result<bool, String> {
    library_store(&app, &state)?
        .delete_folder_by_id(id)
        .map_err(|e| e.to_string())
}

/// Moves a folder under another folder, or to the top level with `parent_id: null`,
/// optionally to a place among its new siblings.
#[tauri::command]
pub fn folder_move(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    parent_id: Option<i64>,
    position: Option<i64>,
) -> Result<(), String> {
    library_store(&app, &state)?
        .move_folder(id, parent_id, position)
        .map_err(|e| e.to_string())
}

/// Moves a folder to a place among its own siblings.
#[tauri::command]
pub fn folder_set_position(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    position: i64,
) -> Result<(), String> {
    library_store(&app, &state)?
        .set_folder_position(id, position)
        .map_err(|e| e.to_string())
}

/// Files a handout under a folder, or unfiles it with `folder_id: null`. This is a
/// place in the library, never a move on disk.
#[tauri::command]
pub fn file_set_folder_id(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    folder_id: Option<i64>,
) -> Result<bool, String> {
    library_store(&app, &state)?
        .set_file_folder_id(&path, folder_id)
        .map_err(|e| e.to_string())
}

/// The files he took out of the library, newest first, so they can be put back.
#[tauri::command]
pub fn library_removed(
    app: AppHandle,
    state: State<'_, AppState>,
    limit: usize,
) -> Result<Vec<RecentFile>, String> {
    library_store(&app, &state)?
        .list_removed(limit)
        .map_err(|e| e.to_string())
}

/// Takes one file out of the library listing, or puts it back with `removed: false`.
///
/// This changes one flag on the library record and nothing else: the file is not
/// opened, renamed, moved, written to or deleted, and its path stays valid. Reports
/// whether the library had such a file.
#[tauri::command]
pub fn file_set_removed(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    removed: bool,
) -> Result<bool, String> {
    library_store(&app, &state)?
        .set_file_removed(&path, removed)
        .map_err(|e| e.to_string())
}

/* ------------------------------------------- legacy, name-based folder commands */

/// The names of the top-level folders. Superseded by `library_tree`.
#[tauri::command]
pub fn folders_list(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<String>, String> {
    library_store(&app, &state)?
        .folders()
        .map_err(|e| e.to_string())
}

/// Creates a top-level folder. Superseded by `folder_add`.
#[tauri::command]
pub fn folder_create(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    now: i64,
) -> Result<(), String> {
    library_store(&app, &state)?
        .create_folder(&name, now)
        .map_err(|e| e.to_string())
}

/// Renames a top-level folder by name. Superseded by `folder_rename_id`.
#[tauri::command]
pub fn folder_rename(
    app: AppHandle,
    state: State<'_, AppState>,
    from: String,
    to: String,
) -> Result<(), String> {
    library_store(&app, &state)?
        .rename_folder(&from, &to)
        .map_err(|e| e.to_string())
}

/// Deletes a top-level folder by name. Superseded by `folder_delete_id`.
#[tauri::command]
pub fn folder_delete(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<bool, String> {
    library_store(&app, &state)?
        .delete_folder(&name)
        .map_err(|e| e.to_string())
}

/// Files a handout under a top-level folder by name. Superseded by
/// `file_set_folder_id`.
#[tauri::command]
pub fn file_set_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    folder: Option<String>,
) -> Result<bool, String> {
    library_store(&app, &state)?
        .set_file_folder(&path, folder.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn rects_for_page(state: State<'_, AppState>, page: usize) -> Result<Vec<RectMark>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.rects_for_page(page).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_rect(
    state: State<'_, AppState>,
    page: usize,
    bbox: BBox,
    color: [u8; 3],
    now: i64,
) -> Result<RectMark, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.add_rect(page, bbox, color, now).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_rect(state: State<'_, AppState>, id: MarkId) -> Result<bool, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.delete_rect(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn images_for_page(state: State<'_, AppState>, page: usize) -> Result<Vec<ImageMark>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.images_for_page(page).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_image(
    state: State<'_, AppState>,
    page: usize,
    bbox: BBox,
    path: String,
    now: i64,
) -> Result<ImageMark, String> {
    let data = std::fs::read(&path).map_err(|e| format!("could not read {path}: {e}"))?;
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .add_image(page, bbox, data, now)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn image_data(state: State<'_, AppState>, id: MarkId) -> Result<Vec<u8>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    let mut page = 0usize;
    while page < session.page_count() {
        if let Ok(images) = session.images_for_page(page) {
            if let Some(found) = images.into_iter().find(|image| image.id == id) {
                return Ok(found.data);
            }
        }
        page += 1;
    }
    Err(format!("image {id} not found"))
}

#[tauri::command]
pub fn move_image(
    state: State<'_, AppState>,
    id: MarkId,
    page_index: usize,
    bbox: BBox,
    now: i64,
) -> Result<ImageMark, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .move_image_mark(id, page_index, bbox, now)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_image(state: State<'_, AppState>, id: MarkId) -> Result<bool, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.delete_image(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn replace_page_picture(
    state: State<'_, AppState>,
    page: usize,
    object_number: Option<u32>,
    object_generation: Option<u16>,
    draw: usize,
    path: String,
) -> Result<PictureReportDto, String> {
    let image = std::fs::read(&path).map_err(|e| format!("could not read {path}: {e}"))?;
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    let target = PictureRef {
        page_index: page,
        object: object_number.zip(object_generation),
        draw,
    };
    writable(session)?;
    let report = pictures::replace_picture_in_file(session.render_path(), target, &image)
        .map_err(|e| e.to_string())?;
    session.refresh_after_write().map_err(|e| e.to_string())?;
    Ok(report.into())
}

/// Watches the handouts folder, so a file that appears or changes there reaches the
/// reader without a refresh button.
///
/// One watch at a time: setting a folder replaces the watch that was running, and no
/// folder stops it. The watcher debounces the churn a download or a Drive sync makes
/// and answers once with the files that are part of the library, as `library://changed`.
///
/// # Errors
///
/// Returns the platform watcher's message when the folder cannot be watched.
#[tauri::command]
pub fn library_watch(
    app: AppHandle,
    state: State<'_, AppState>,
    folder: Option<String>,
) -> Result<(), String> {
    let mut guard = state.library_watch.lock().map_err(|_| POISONED.to_string())?;
    *guard = None;
    let Some(folder) = folder.filter(|path| !path.trim().is_empty()) else {
        return Ok(());
    };
    let emitter = app.clone();
    let watch = rustynotes_core::watch::watch_folder(
        std::path::Path::new(&folder),
        rustynotes_core::watch::QUIET,
        move |paths| {
            let changed: Vec<String> = paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            let _ = emitter.emit("library://changed", changed);
        },
    )
    .map_err(|err| err.to_string())?;
    *guard = Some(watch);
    Ok(())
}

/// Serves `rnpage://localhost/page/<index>?w=<width_px>` as image/png.
pub fn page_response(app: &AppHandle, uri: &Uri) -> Response<Vec<u8>> {
    let not_found = |status: StatusCode, msg: &str| {
        Response::builder()
            .status(status)
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(msg.as_bytes().to_vec())
            .unwrap_or_else(|_| Response::new(Vec::new()))
    };

    let page = match parse_page_index(uri.path()) {
        Some(p) => p,
        None => return not_found(StatusCode::BAD_REQUEST, "bad page path"),
    };
    let width = parse_width(uri.query()).unwrap_or(1200);
    let tile = if uri.path().starts_with("/tile/") || uri.path().starts_with("/suppressed/") {
        let query = uri.query();
        match (
            parse_query_u32(query, "x"),
            parse_query_u32(query, "y"),
            parse_query_u32(query, "tw"),
            parse_query_u32(query, "th"),
        ) {
            (Some(x), Some(y), Some(tile_width), Some(tile_height)) => Some(TileRect {
                x,
                y,
                width: tile_width,
                height: tile_height,
            }),
            _ => return not_found(StatusCode::BAD_REQUEST, "bad tile box"),
        }
    } else {
        None
    };

    /* The strip the editor draws behind the line it is editing: the page rendered with
       that line's own characters cut out of a scratch copy, so the page's glyphs cannot
       show through the box whatever colour its paper is. */
    let suppressed = if uri.path().starts_with("/suppressed/") {
        match (
            parse_query_u32(uri.query(), "start"),
            parse_query_u32(uri.query(), "end"),
        ) {
            (Some(start), Some(end)) if end > start => Some((start as usize, end as usize)),
            _ => return not_found(StatusCode::BAD_REQUEST, "bad suppressed range"),
        }
    } else {
        None
    };

    let state = app.state::<AppState>();
    let guard = match state.session.lock() {
        Ok(g) => g,
        Err(_) => return not_found(StatusCode::INTERNAL_SERVER_ERROR, POISONED),
    };
    let session = match guard.as_ref() {
        Some(s) => s,
        None => return not_found(StatusCode::SERVICE_UNAVAILABLE, NO_DOCUMENT),
    };

    let answer = match (suppressed, tile) {
        (Some((start, end)), Some(tile)) => session
            .suppressed_tile_png(page, width, start, end, tile)
            .map(|tile| tile.png),
        (Some(_), None) => session.page_png(page, width),
        (None, Some(tile)) => session
            .page_tile_png(page, width, tile)
            .map(|tile| tile.png),
        (None, None) => session.page_png(page, width),
    };
    match answer {
        Ok(bytes) => Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "image/png")
            // The URL carries the write the page was rendered from, so a cached
            // answer can only ever be the right picture for that URL. Answering
            // "no-store" made the webview fetch the same page twice: once for the
            // image the view pre-decodes and once for the element that shows it,
            // which is a second full render of the page after every edit.
            .header("Cache-Control", "private, max-age=300, immutable")
            .body(bytes)
            .unwrap_or_else(|_| Response::new(Vec::new())),
        Err(e) => not_found(StatusCode::NOT_FOUND, &e.to_string()),
    }
}

fn parse_page_index(path: &str) -> Option<usize> {
    let tail = path.rsplit('/').next()?;
    tail.parse::<usize>().ok()
}

/// One number out of a query string, by its key.
fn parse_query_u32(query: Option<&str>, key: &str) -> Option<u32> {
    let query = query?;
    let prefix = format!("{key}=");
    for pair in query.split('&') {
        if let Some(value) = pair.strip_prefix(&prefix) {
            return value.parse::<u32>().ok();
        }
    }
    None
}

fn parse_width(query: Option<&str>) -> Option<u32> {
    let query = query?;
    for pair in query.split('&') {
        if let Some(value) = pair.strip_prefix("w=") {
            return value.parse::<u32>().ok();
        }
    }
    None
}

/// One character of the page's text layer, so the frontend can turn a click into
/// the character range `edit_page_text` expects.
#[derive(Serialize)]
pub struct PageCharDto {
    pub index: usize,
    pub text: String,
    /// `[x0, y0, x1, y1]` in unrotated page space.
    pub bbox: [f32; 4],
    /// The run's own font, size and fill colour, so the caret types in the page's face.
    pub font: String,
    pub font_size: f32,
    pub color: [u8; 4],
}

/// What an edit did, in the frontend's terms.
#[derive(Serialize)]
pub struct EditReportDto {
    pub page: usize,
    pub font: String,
    pub font_size: f32,
    pub old_text: String,
    pub new_text: String,
    pub used_fallback: bool,
    pub missing_char: Option<String>,
    pub width_old: f32,
    pub width_new: f32,
    /// Box the old text occupied, unrotated page space.
    pub rect_old: [f32; 4],
    /// Box the new text occupies, unrotated page space.
    pub rect_new: [f32; 4],
    /// True when the point size was changed.
    pub resized: bool,
    /// True when the run was moved.
    pub moved: bool,
    /// Quarter turns clockwise; rotate both rects by this before drawing them.
    pub rotation: u8,
}

impl From<EditReport> for EditReportDto {
    fn from(r: EditReport) -> Self {
        Self {
            page: r.page_index,
            font: r.font,
            font_size: r.font_size,
            old_text: r.old_text,
            new_text: r.new_text,
            used_fallback: r.used_fallback,
            missing_char: r.missing_char.map(|c| c.to_string()),
            width_old: r.width_old,
            width_new: r.width_new,
            rect_old: r.rect,
            rect_new: r.rect_new,
            resized: r.resized,
            moved: r.moved,
            rotation: r.rotation,
        }
    }
}

/// Lists the characters of a page with their boxes.
#[tauri::command]
pub fn page_chars(state: State<'_, AppState>, page: usize) -> Result<Vec<PageCharDto>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    let chars = session.page_chars(page).map_err(|e| e.to_string())?;
    Ok(chars
        .into_iter()
        .map(|c| PageCharDto {
            index: c.index,
            text: c.text,
            bbox: c.bbox,
            font: c.font,
            font_size: c.font_size,
            color: c.color,
        })
        .collect())
}

/// Rewrites one run of the page's own text.
///
/// On a refusal the document is not touched and the error string is the reason in
/// plain words, ready to show as-is.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn edit_page_text(
    state: State<'_, AppState>,
    page: usize,
    start: usize,
    end: usize,
    new_text: String,
    color_hex: Option<String>,
    font_size: Option<f32>,
    move_dx: Option<f32>,
    move_dy: Option<f32>,
) -> Result<EditReportDto, String> {
    let style = EditStyle {
        color: color_hex.as_deref().and_then(parse_color),
        font_size,
        move_by: match (move_dx, move_dy) {
            (Some(dx), Some(dy)) => Some([dx, dy]),
            _ => None,
        },
        // The app's edit path has no same-text re-emit yet: an edit that asks for
        // the words a run already draws writes nothing, which is what it did before
        // the field existed.
        reemit: false,
    };
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .edit_page_text_styled(page, start, end, &new_text, style)
        .map(EditReportDto::from)
        .map_err(|e| e.to_string())
}

/// One range in a batch edit.
#[derive(Deserialize)]
pub struct EditRange {
    pub start: usize,
    pub end: usize,
    pub new_text: String,
}

/// Rewrites several runs of one page in one pass: all or nothing.
///
/// Every range is resolved against the page as it is now, so the character
/// indices all refer to the same text. If any range is refused nothing is written
/// and the refusal names that range, as "range 2: there is already text there".
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn edit_page_text_batch(
    state: State<'_, AppState>,
    page: usize,
    edits: Vec<EditRange>,
    color_hex: Option<String>,
    font_size: Option<f32>,
    move_dx: Option<f32>,
    move_dy: Option<f32>,
) -> Result<Vec<EditReportDto>, String> {
    let style = EditStyle {
        color: color_hex.as_deref().and_then(parse_color),
        font_size,
        move_by: match (move_dx, move_dy) {
            (Some(dx), Some(dy)) => Some([dx, dy]),
            _ => None,
        },
        // The app's edit path has no same-text re-emit yet: an edit that asks for
        // the words a run already draws writes nothing, which is what it did before
        // the field existed.
        reemit: false,
    };
    let ranges: Vec<(usize, usize, String)> = edits
        .into_iter()
        .map(|e| (e.start, e.end, e.new_text))
        .collect();
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .edit_page_text_batch(page, &ranges, style)
        .map(|reports| reports.into_iter().map(EditReportDto::from).collect())
        .map_err(|e| e.to_string())
}

/// One step of a plan, as the front end sends it.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PlanStepDto {
    Delete {
        ranges: Vec<PlanRange>,
        #[serde(default)]
        close_gap: bool,
    },
    Edit {
        ranges: Vec<EditRange>,
    },
}

/// A character range with no text of its own, for a delete step.
#[derive(Deserialize)]
pub struct PlanRange {
    pub start: usize,
    pub end: usize,
}

/// What one step of a plan did.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum StepReportDto {
    Deleted { reports: Vec<DeleteReportDto> },
    Edited { reports: Vec<EditReportDto> },
}

/// Applies a delete and a write as one action: all of it, or none of it.
///
/// The steps run against a scratch copy of the document and the file itself is
/// replaced once, at the end. A step that is refused writes nothing and the refusal
/// is returned with the same message a single edit's refusal carries, so the editor
/// shows it where it shows every other refusal.
#[tauri::command]
pub fn apply_plan(
    state: State<'_, AppState>,
    page: usize,
    steps: Vec<PlanStepDto>,
) -> Result<Vec<StepReportDto>, String> {
    let steps: Vec<PlanStep> = steps
        .into_iter()
        .map(|step| match step {
            PlanStepDto::Delete { ranges, close_gap } => PlanStep::Delete {
                ranges: ranges.into_iter().map(|r| (r.start, r.end)).collect(),
                close_gap,
            },
            PlanStepDto::Edit { ranges } => PlanStep::Edit {
                ranges: ranges.into_iter().map(|e| (e.start, e.end, e.new_text)).collect(),
                style: EditStyle::default(),
            },
        })
        .collect();
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .apply_plan(page, &steps)
        .map(|reports| {
            reports
                .into_iter()
                .map(|report| match report {
                    StepReport::Deleted(reports) => StepReportDto::Deleted {
                        reports: reports.into_iter().map(DeleteReportDto::from).collect(),
                    },
                    StepReport::Edited(reports) => StepReportDto::Edited {
                        reports: reports.into_iter().map(EditReportDto::from).collect(),
                    },
                })
                .collect()
        })
        .map_err(|e| e.to_string())
}

/// One line the engine wrote below a run, in the frontend's terms.
#[derive(Serialize)]
pub struct AddedLineDto {
    pub text: String,
    pub font: String,
    /// Every font resource the line draws from, in drawing order.
    pub fonts: Vec<String>,
    pub font_size: f32,
    pub baseline: f32,
    pub rect: [f32; 4],
    pub used_fallback: bool,
    /// The first character the page font could not draw, when it could not draw the line.
    pub missing_char: Option<char>,
}

/// What a wrap that wrote extra lines did.
#[derive(Serialize)]
pub struct WrapLinesDto {
    pub report: EditReportDto,
    pub added: Vec<AddedLineDto>,
}

/// Rewrites one run into the lines a box wraps into: all or nothing.
///
/// The run keeps the first line, and every further line is written as its own text
/// object below it. A line that would land on text already on the page is refused and
/// nothing is written.
#[tauri::command]
pub fn wrap_page_lines(
    state: State<'_, AppState>,
    page: usize,
    start: usize,
    end: usize,
    lines: Vec<String>,
    sources: Vec<Vec<(usize, usize)>>,
) -> Result<WrapLinesDto, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .wrap_page_lines(page, start, end, &lines, &sources)
        .map(|(report, added)| WrapLinesDto {
            report: EditReportDto::from(report),
            added: added
                .into_iter()
                .map(|line| AddedLineDto {
                    text: line.text,
                    font: line.font,
                    fonts: line.fonts,
                    font_size: line.font_size,
                    baseline: line.baseline,
                    rect: line.rect,
                    used_fallback: line.used_fallback,
                    missing_char: line.missing_char,
                })
                .collect(),
        })
        .map_err(|e| e.to_string())
}

/// What a delete did, in the frontend's terms.
#[derive(Serialize)]
pub struct DeleteReportDto {
    pub page: usize,
    pub old_text: String,
    /// Box the removed text occupied, unrotated page space.
    pub rect: [f32; 4],
    /// Quarter turns clockwise; rotate the rect by this before drawing it.
    pub rotation: u8,
    /// True when the run could not be cut out of the content stream and was painted
    /// over instead: the glyphs are gone, but the string may still copy.
    pub covered: bool,
    /// How far the text below moved up, in points, so the frontend can animate the
    /// same distance. Zero when the space stayed empty.
    pub shift: f32,
    /// How many text blocks below were moved.
    pub lines_shifted: usize,
    /// Why the run had to be painted over instead of cut out, in plain words.
    pub reason: Option<String>,
}

impl From<DeleteReport> for DeleteReportDto {
    fn from(r: DeleteReport) -> Self {
        Self {
            page: r.page_index,
            old_text: r.old_text,
            rect: r.rect,
            rotation: r.rotation,
            covered: r.covered,
            shift: r.shift,
            lines_shifted: r.lines_shifted,
            reason: r.reason,
        }
    }
}

/// One range to delete.
#[derive(Deserialize)]
pub struct DeleteRange {
    pub start: usize,
    pub end: usize,
}

/// Removes one or more runs of the page's own text.
///
/// `close_gap` false is plain Delete: the text goes and the space stays empty.
/// `close_gap` true is Shift+Delete: everything below moves up to close the gap,
/// and the report says how far it moved so the frontend can animate the same
/// distance. Nothing is written if the ranges overlap or span more than one page.
#[tauri::command]
pub fn delete_page_text(
    state: State<'_, AppState>,
    page: usize,
    ranges: Vec<DeleteRange>,
    close_gap: Option<bool>,
) -> Result<Vec<DeleteReportDto>, String> {
    let spans: Vec<(usize, usize)> = ranges.into_iter().map(|r| (r.start, r.end)).collect();
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .delete_page_text(page, &spans, close_gap.unwrap_or(false))
        .map(|reports| reports.into_iter().map(DeleteReportDto::from).collect())
        .map_err(|e| e.to_string())
}

/// The objects one page is drawn from, in painting order.
#[tauri::command]
pub fn page_objects(state: State<'_, AppState>, page: usize) -> Result<Vec<PageObject>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.page_objects(page).map_err(|e| e.to_string())
}

/// Moves one page object by a delta in page points.
///
/// `anchor_x` / `anchor_y` are the point he clicked, in page points: the object
/// at `index` has to still cover it, or the move is refused rather than landing
/// on a neighbour whose index shifted under it.
#[tauri::command]
pub fn move_page_object(
    state: State<'_, AppState>,
    page: usize,
    index: usize,
    anchor_x: f32,
    anchor_y: f32,
    dx: f32,
    dy: f32,
    keep_frame: Option<bool>,
) -> Result<Vec<PageObject>, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .move_page_object(page, index, (anchor_x, anchor_y), dx, dy, keep_frame.unwrap_or(false))
        .map_err(|e| e.to_string())
}

/// Moves the text the ranges name, and nothing else, by a delta in page points.
///
/// The ranges are the character ranges of the selection, exactly as `page_chars`
/// reports them; the unit that moves is the text block under them.
#[tauri::command]
pub fn nudge_text(
    state: State<'_, AppState>,
    page: usize,
    ranges: Vec<(usize, usize)>,
    dx: f32,
    dy: f32,
) -> Result<rustynotes_core::pdf::edit::NudgeReport, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.nudge_text(page, &ranges, dx, dy).map_err(|e| e.to_string())
}

/// Moves one ink stroke by a delta in page points.
///
/// Every point travels, so a pen mark stays on the words it was drawn over.
#[tauri::command]
pub fn move_stroke(
    state: State<'_, AppState>,
    id: i64,
    page: usize,
    dx: f32,
    dy: f32,
    now: i64,
) -> Result<InkStroke, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.move_stroke_mark(id, page, dx, dy, now).map_err(|e| e.to_string())
}

/// Removes one page object.
#[tauri::command]
pub fn delete_page_object(
    state: State<'_, AppState>,
    page: usize,
    index: usize,
    anchor_x: f32,
    anchor_y: f32,
) -> Result<Vec<PageObject>, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .delete_page_object(page, index, (anchor_x, anchor_y))
        .map_err(|e| e.to_string())
}

/// Copies one page object and moves the copy.
#[tauri::command]
pub fn duplicate_page_object(
    state: State<'_, AppState>,
    page: usize,
    index: usize,
    anchor_x: f32,
    anchor_y: f32,
    dx: f32,
    dy: f32,
) -> Result<Vec<PageObject>, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .duplicate_page_object(page, index, (anchor_x, anchor_y), dx, dy)
        .map_err(|e| e.to_string())
}

/// Adds a filled rectangle to a page. `color` is `#rrggbb` or `rrggbb`.
#[tauri::command]
pub fn add_page_rect(
    state: State<'_, AppState>,
    page: usize,
    bbox: BBox,
    color: String,
) -> Result<Vec<PageObject>, String> {
    let rgb = parse_color(&color).ok_or_else(|| format!("{color} is not a colour"))?;
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.add_page_rect(page, bbox, rgb).map_err(|e| e.to_string())
}

/// `#rrggbb` or `rrggbb`.
fn parse_color(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

/// Writes a smaller copy of a PDF, leaving everything a reader can use intact.
///
/// `output` is only written when the copy is smaller and still matches the
/// original page for page; otherwise the error string says why and nothing on
/// disk changes. `dpi` and `quality` are the two levers the compress sheet
/// exposes; omitting them uses the engine's balanced defaults.
#[tauri::command]
pub fn compress_pdf(
    input: String,
    output: String,
    dpi: Option<f32>,
    quality: Option<u8>,
) -> Result<CompressReport, String> {
    let mut options = CompressOptions::default();
    if let Some(dpi) = dpi {
        if dpi.is_finite() && dpi >= 36.0 && dpi <= 1200.0 {
            options.max_image_dpi = dpi;
        }
    }
    if let Some(quality) = quality {
        if (1..=100).contains(&quality) {
            options.image_quality = quality;
        }
    }
    compress::compress_file(Path::new(&input), Path::new(&output), &options)
        .map_err(|err| err.to_string())
}

// ---------------------------------------------------------------------------
// Page tools
//
// Every one of these writes a new file and leaves its inputs alone. The core
// function builds the result, reopens it, and compares it with what the
// operation promised; the string error a caller gets back is the reason a
// result was refused, ready to show as-is.
// ---------------------------------------------------------------------------

/// Turns pages by a multiple of 90 degrees and writes a new file.
#[tauri::command]
pub fn rotate_pages(
    input: String,
    output: String,
    pages: Vec<usize>,
    degrees: i32,
) -> Result<PageOpResult, String> {
    let report = pages::rotate_pages(Path::new(&input), Path::new(&output), &pages, degrees)
        .map_err(|err| err.to_string())?;
    let carry = carry_to(&input, &output, &report)?;
    Ok(PageOpResult { report, carry })
}

/// What a page operation returns: the page report, plus what happened to the marks.
///
/// `report` is flattened, so every field the frontend already reads stays where it
/// was and `carry` is purely additive.
#[derive(Serialize)]
pub struct PageOpResult {
    #[serde(flatten)]
    pub report: pages::PageOpReport,
    pub carry: pages::CarryReport,
}

/// Copies the marks of the source file into the file the operation just wrote.
///
/// The pages are already written and verified by the time this runs, so a failure
/// here is reported as a carry failure rather than as a failed operation.
fn carry_to(from: &str, to: &str, report: &pages::PageOpReport) -> Result<pages::CarryReport, String> {
    pages::carry_everything(Path::new(from), Path::new(to), report)
        .map_err(|err| format!("the pages were written, but their marks could not be carried: {err}"))
}

/// Removes pages and writes a new file.
#[tauri::command]
pub fn delete_pages(
    input: String,
    output: String,
    pages: Vec<usize>,
) -> Result<PageOpResult, String> {
    let report = pages::delete_pages(Path::new(&input), Path::new(&output), &pages)
        .map_err(|err| err.to_string())?;
    let carry = carry_to(&input, &output, &report)?;
    Ok(PageOpResult { report, carry })
}

/// Writes the pages in a new order to a new file.
#[tauri::command]
pub fn reorder_pages(
    input: String,
    output: String,
    order: Vec<usize>,
) -> Result<PageOpResult, String> {
    let report = pages::reorder_pages(Path::new(&input), Path::new(&output), &order)
        .map_err(|err| err.to_string())?;
    let carry = carry_to(&input, &output, &report)?;
    Ok(PageOpResult { report, carry })
}

/// Writes the named pages to their own file, in the order they are named.
#[tauri::command]
pub fn extract_pages(
    input: String,
    output: String,
    pages: Vec<usize>,
) -> Result<PageOpResult, String> {
    let report = pages::extract_pages(Path::new(&input), Path::new(&output), &pages)
        .map_err(|err| err.to_string())?;
    let carry = carry_to(&input, &output, &report)?;
    Ok(PageOpResult { report, carry })
}

/// What a split returns: the split report, plus what happened to the marks.
///
/// `report` is flattened, so every field the frontend already reads stays where it
/// was and `carry` is purely additive.
#[derive(Serialize)]
pub struct SplitResult {
    #[serde(flatten)]
    pub report: pages::SplitReport,
    pub carry: pages::SplitCarry,
}

/// Writes one file as two, split before the page at `at`.
#[tauri::command]
pub fn split_pdf(
    input: String,
    first_output: String,
    second_output: String,
    at: usize,
) -> Result<SplitResult, String> {
    let report = pages::split_pdf(
        Path::new(&input),
        Path::new(&first_output),
        Path::new(&second_output),
        at,
    )
    .map_err(|err| err.to_string())?;
    let carry = pages::carry_split(
        Path::new(&input),
        Path::new(&first_output),
        Path::new(&second_output),
        &report,
    )
    .map_err(|err| format!("the pages were written, but their marks could not be carried: {err}"))?;
    Ok(SplitResult { report, carry })
}

/// Copies pages of `source` into `target` at `at`, writing a new file.
#[tauri::command]
pub fn insert_pages(
    target: String,
    source: String,
    pages: Vec<usize>,
    at: usize,
    output: String,
) -> Result<PageOpResult, String> {
    let report = pages::insert_pages(
        Path::new(&target),
        Path::new(&source),
        &pages,
        at,
        Path::new(&output),
    )
    .map_err(|err| err.to_string())?;
    let carry = carry_to(&target, &output, &report)?;
    Ok(PageOpResult { report, carry })
}


// ---------------------------------------------------------------------------
// Kept copies
//
// Every write to a handout goes through the version store: the file as it was is
// copied aside first, once per editing session. These two commands are how the
// window lists those copies and puts one back.
// ---------------------------------------------------------------------------

/// The copies kept of `path`, newest first.
///
/// A handout that was deleted still answers as long as a copy of it was taken: the
/// store remembers the path its copies came from.
#[tauri::command]
pub fn file_versions(path: String) -> Result<Vec<rustynotes_core::safety::Version>, String> {
    rustynotes_core::safety::versions_for(Path::new(&path)).map_err(|err| err.to_string())
}

/// Puts a kept copy back over `path`, and says what was checked.
///
/// A version is the page and its notes together, and both go back. The file as it
/// stood is copied aside first, so a restore can be undone too.
///
/// When the restored handout is the one open in the window, the session is closed
/// before the restore and opened again after it, whatever the restore did. That is not
/// an optimisation: SQLite keeps the notes database open, and a file must never be
/// replaced under an open connection. Closing it also means the reopened session reads
/// the notes that were just put back.
#[tauri::command]
pub fn restore_file_version(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    version: String,
) -> Result<rustynotes_core::safety::RestoreReport, String> {
    let open = {
        let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
        let open = guard
            .as_ref()
            .is_some_and(|session| session.path() == Path::new(&path));
        if open {
            *guard = None;
        }
        open
    };

    let report = rustynotes_core::safety::restore(Path::new(&path), &version);

    if open {
        // Whatever the restore did, the window goes back to a document that matches
        // the disk. A failure here leaves the handout closed, never half-open.
        if let Ok((mut session, _warning)) = Session::open(Path::new(&path)) {
            if let Ok(store) = library_store(&app, &state) {
                session.attach_recent_store(store);
            }
            if let Ok(mut guard) = state.session.lock() {
                *guard = Some(session);
            }
        }
    }
    report.map_err(|err| err.to_string())
}

/// One picture painted on a page, as the frontend addresses it.
#[derive(Serialize)]
pub struct PagePictureDto {
    pub page_index: usize,
    pub bbox: BBox,
    pub width_px: u32,
    pub height_px: u32,
    /// `None` when the picture is painted inline rather than as an object.
    pub object_number: Option<u32>,
    pub object_generation: Option<u16>,
    pub draw: usize,
    pub in_form: bool,
}

/// What a picture removal or move did.
#[derive(Serialize)]
pub struct PictureReportDto {
    pub page_index: usize,
    pub landed_on: usize,
    /// `stream` when the painting operator was cut out, `cover` when the picture
    /// was covered with the page's own background.
    pub method: &'static str,
    pub from: BBox,
    pub to: Option<BBox>,
    pub object_dropped: bool,
    pub pages_checked: usize,
    pub stray_pixel_changes: u64,
}

impl From<PictureReport> for PictureReportDto {
    fn from(report: PictureReport) -> Self {
        Self {
            page_index: report.page_index,
            landed_on: report.landed_on,
            method: match report.method {
                RemovalMethod::StreamEdit => "stream",
                RemovalMethod::BackgroundCover => "cover",
            },
            from: report.from,
            to: report.to,
            object_dropped: report.object_dropped,
            pages_checked: report.pages_checked,
            stray_pixel_changes: report.stray_pixel_changes,
        }
    }
}

/// Lists the pictures painted on a page.
///
/// These are the pictures already in the document, not the image marks the user
/// adds on top of it; those are [`images_for_page`].
#[tauri::command]
pub fn page_pictures(state: State<'_, AppState>, page: usize) -> Result<Vec<PagePictureDto>, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    let found = pictures::pictures_in_file(session.render_path()).map_err(|e| e.to_string())?;
    Ok(found
        .into_iter()
        .filter(|picture| picture.page_index == page)
        .map(|picture| PagePictureDto {
            page_index: picture.page_index,
            bbox: picture.bbox,
            width_px: picture.width_px,
            height_px: picture.height_px,
            object_number: picture.object.map(|id| id.0),
            object_generation: picture.object.map(|id| id.1),
            draw: picture.draw,
            in_form: picture.in_form.is_some(),
        })
        .collect())
}

/// Takes a picture out of a page, and refreshes the session when it lands.
#[tauri::command]
pub fn delete_page_picture(
    state: State<'_, AppState>,
    page: usize,
    object_number: Option<u32>,
    object_generation: Option<u16>,
    draw: usize,
) -> Result<PictureReportDto, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    let target = PictureRef {
        page_index: page,
        object: object_number.zip(object_generation),
        draw,
    };
    writable(session)?;
    let report =
        pictures::remove_picture_in_file(session.render_path(), target).map_err(|e| e.to_string())?;
    session.refresh_after_write().map_err(|e| e.to_string())?;
    Ok(report.into())
}

/// Moves a picture to another place, on the same page or another one.
///
/// `to` is the destination box in PDF points on the displayed page; leaving it
/// out keeps the picture's size and puts it back at the coordinates it had.
#[tauri::command]
pub fn move_page_picture(
    state: State<'_, AppState>,
    page: usize,
    object_number: Option<u32>,
    object_generation: Option<u16>,
    draw: usize,
    to_page: usize,
    to: Option<BBox>,
) -> Result<PictureReportDto, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    let target = PictureRef {
        page_index: page,
        object: object_number.zip(object_generation),
        draw,
    };
    writable(session)?;
    let report = pictures::move_picture_in_file(session.render_path(), target, MoveTarget { page_index: to_page, bbox: to })
        .map_err(|e| e.to_string())?;
    session.refresh_after_write().map_err(|e| e.to_string())?;
    Ok(report.into())
}

#[tauri::command]
pub fn library_thumbnail(
    state: State<'_, AppState>,
    path: String,
    page: usize,
    max_width_px: u32,
) -> Result<Vec<u8>, String> {
    state
        .thumbs
        .get_or_render(Path::new(&path), page, max_width_px)
        .map(|png| png.as_ref().clone())
        .map_err(|e| e.to_string())
}

/// One file's page count in a library listing, or the reason it could not be read.
#[derive(Serialize)]
pub struct PageFactsRow {
    pub path: String,
    pub facts: Option<PageFacts>,
    pub error: Option<String>,
}

/// Page count, note count and last opened for one file.
#[tauri::command]
pub fn file_facts(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<FileFacts, String> {
    let recent = library_store(&app, &state).ok();
    state
        .facts
        .facts(Path::new(&path), recent.as_ref())
        .map_err(|e| e.to_string())
}

/// Page counts for a whole listing, in the order the paths were given.
///
/// This is the listing's call: it parses each PDF once and never hashes a file, so a
/// library that only wants page counts pays nothing for notes it is not showing.
#[tauri::command]
pub fn library_page_facts(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<Vec<PageFactsRow>, String> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let results = state.facts.page_facts_many(&paths);
    Ok(paths
        .into_iter()
        .zip(results)
        .map(|(path, outcome)| {
            let path = path.to_string_lossy().into_owned();
            match outcome {
                Ok(facts) => PageFactsRow {
                    path,
                    facts: Some(facts),
                    error: None,
                },
                Err(err) => PageFactsRow {
                    path,
                    facts: None,
                    error: Some(err.to_string()),
                },
            }
        })
        .collect())
}

/// Notes recorded for this version of a file, or `None` when it has no note store.
///
/// Its own call on purpose: this is the only one that hashes a file, so a library that
/// does not show note counts never pays for a digest.
#[tauri::command]
pub fn file_note_count(state: State<'_, AppState>, path: String) -> Result<Option<usize>, String> {
    state
        .facts
        .note_count(Path::new(&path))
        .map_err(|e| e.to_string())
}

/// Whether OCR can run, and what every page is: text, recognised, or a picture.
///
/// The one call the frontend needs for OCR. Grey the button on
/// `readiness.available == false` and show `readiness.reason`; badge a page with
/// `state: "Recognised"`, and offer "Recognise text" only where it is
/// `"NeedsOcr"`.
#[tauri::command]
pub fn ocr_status(state: State<'_, AppState>) -> Result<OcrStatus, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session.ocr_status().map_err(|e| e.to_string())
}

/// Recognises one page and writes its invisible text layer into the file.
#[tauri::command]
pub fn ocr_page(
    state: State<'_, AppState>,
    page: usize,
    languages: Option<Vec<String>>,
) -> Result<OcrPageReport, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .ocr_page(page, &languages.unwrap_or_default())
        .map_err(|e| e.to_string())
}

/// Recognises every page that needs it, emitting `ocr://page` per page.
///
/// The payload is one [`OcrPageReport`], so the frontend can update a progress
/// row and a badge without polling.
#[tauri::command]
pub fn ocr_document(
    app: AppHandle,
    state: State<'_, AppState>,
    languages: Option<Vec<String>>,
    max_pages: Option<usize>,
) -> Result<OcrDocumentReport, String> {
    let mut guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_mut().ok_or_else(|| NO_DOCUMENT.to_string())?;
    let handle = app.clone();
    let mut on_page = move |report: &OcrPageReport| {
        let _ = handle.emit("ocr://page", report.clone());
    };
    session
        .ocr_document(&languages.unwrap_or_default(), max_pages, &mut on_page)
        .map_err(|e| e.to_string())
}

/// Compresses a PDF and reports what actually happened, sizes measured on disk.
///
/// The original is kept as a version before anything is written. If that copy
/// cannot be kept, nothing is written and the error says so.
#[tauri::command]
pub fn compress_pdf_with_readout(
    input: String,
    output: String,
    dpi: Option<f32>,
    quality: Option<u8>,
) -> Result<CompressOutcome, String> {
    let mut options = CompressOptions::default();
    if let Some(dpi) = dpi {
        if dpi.is_finite() && (36.0..=1200.0).contains(&dpi) {
            options.max_image_dpi = dpi;
        }
    }
    if let Some(quality) = quality {
        if (1..=100).contains(&quality) {
            options.image_quality = quality;
        }
    }
    compress::compress_document(Path::new(&input), Path::new(&output), &options)
        .map_err(|err| err.to_string())
}

/// Writes the document's notes as a text file, and nothing else.
///
/// This is the whole-document view's "save as text": the same text the range
/// export puts beside a PDF, through the same version gate, with no PDF written.
/// Page numbers are zero-based and both ends are included.
#[tauri::command]
pub fn export_notes_text(
    state: State<'_, AppState>,
    path: String,
    first_page: usize,
    last_page: usize,
) -> Result<NotesTextReport, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .write_notes_text(Path::new(&path), first_page, last_page)
        .map_err(|err| err.to_string())
}

/// Exports a page range, with the notes inside the PDF or in a file of their own.
///
/// Page numbers are zero-based and both ends are included.
#[tauri::command]
pub fn export_pdf_range(
    state: State<'_, AppState>,
    output: String,
    first_page: usize,
    last_page: usize,
    notes: NotesPlacement,
    notes_path: Option<String>,
) -> Result<RangeExportReport, String> {
    let guard = state.session.lock().map_err(|_| POISONED.to_string())?;
    let session = guard.as_ref().ok_or_else(|| NO_DOCUMENT.to_string())?;
    session
        .export_range(
            Path::new(&output),
            first_page,
            last_page,
            notes,
            notes_path.as_deref().map(Path::new),
        )
        .map_err(|err| err.to_string())
}
