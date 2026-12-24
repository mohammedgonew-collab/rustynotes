//! Page thumbnails, cached page text, and the recent-files list.
//!
//! This layer is UI-agnostic. The caller passes an open [`Document`] and, for the
//! recent list, an explicit database path. Nothing here guesses a folder, invents a
//! timestamp, or panics on a fallible call: every failure is a [`DocError`].
//!
//! Document search lives in [`crate::search`], which keeps its own per-page index.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::pdf::text::{extract_page_text, PageText, TextError};
use crate::pdf::{Document, PdfError};

/// Smallest thumbnail width honoured, in pixels.
pub const THUMBNAIL_MIN_WIDTH_PX: u32 = 48;

/// Largest thumbnail width honoured, in pixels.
pub const THUMBNAIL_MAX_WIDTH_PX: u32 = 400;

/// Everything that can go wrong in this module.
#[derive(Debug, thiserror::Error)]
pub enum DocError {
    #[error("pdf error: {0}")]
    Pdf(#[from] PdfError),
    #[error("text error: {0}")]
    Text(#[from] TextError),
    #[error("page index {0} out of range")]
    PageOutOfRange(usize),
    #[error("thumbnail width must be greater than zero")]
    ThumbnailWidthZero,
    #[error("png encode error: {0}")]
    Png(String),
    #[error("page text cache is poisoned")]
    CachePoisoned,
    #[error("recent files error: {0}")]
    Recent(String),
    #[error("recent files store is not configured")]
    RecentNotConfigured,
}

// ---------------------------------------------------------------------------
// Page text cache
// ---------------------------------------------------------------------------

/// Per-page extracted text, kept for the life of one open document.
///
/// [`Mutex`] rather than [`std::cell::RefCell`] so a `Session` holding this stays
/// `Sync`, and [`Arc`] so a caller never copies a page's words.
#[derive(Debug, Default)]
pub struct PageTextCache {
    pages: Mutex<HashMap<usize, Arc<PageText>>>,
}

impl PageTextCache {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> Result<MutexGuard<'_, HashMap<usize, Arc<PageText>>>, DocError> {
        self.pages.lock().map_err(|_| DocError::CachePoisoned)
    }

    /// How many pages have been extracted so far.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::CachePoisoned`] if the cache lock was lost.
    pub fn cached_pages(&self) -> Result<usize, DocError> {
        Ok(self.lock()?.len())
    }

    /// Returns the text of `page_index`, extracting and caching it on first use.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::PageOutOfRange`] when `page_index >= doc.page_count()`,
    /// [`DocError::Text`] if extraction fails, and [`DocError::CachePoisoned`] if the
    /// cache lock was lost.
    pub fn get(&self, doc: &Document, page_index: usize) -> Result<Arc<PageText>, DocError> {
        if let Some(cached) = self.lock()?.get(&page_index) {
            return Ok(Arc::clone(cached));
        }
        if page_index >= doc.page_count() {
            return Err(DocError::PageOutOfRange(page_index));
        }

        let extracted = Arc::new(extract_page_text(doc.pdfium_document(), page_index)?);
        let mut pages = self.lock()?;
        Ok(Arc::clone(pages.entry(page_index).or_insert(extracted)))
    }

    /// Drops every cached page.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::CachePoisoned`] if the cache lock was lost.
    pub fn clear(&self) -> Result<(), DocError> {
        self.lock()?.clear();
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Thumbnails
// ---------------------------------------------------------------------------

/// Renders `page_index` at a thumbnail width and returns PNG bytes.
///
/// The bitmap is rendered at the small width directly, never rendered large and
/// shrunk, so calling this for every page of a long handout stays cheap. `max_width_px`
/// is clamped to [`THUMBNAIL_MIN_WIDTH_PX`]..=[`THUMBNAIL_MAX_WIDTH_PX`].
///
/// # Errors
///
/// Returns [`DocError::ThumbnailWidthZero`] for `max_width_px == 0` before touching
/// PDFium, [`DocError::PageOutOfRange`] for a page past the end, [`DocError::Pdf`] if
/// rendering fails, and [`DocError::Png`] if the bitmap cannot be encoded.
pub fn render_thumbnail(
    doc: &Document,
    page_index: usize,
    max_width_px: u32,
) -> Result<Vec<u8>, DocError> {
    if max_width_px == 0 {
        return Err(DocError::ThumbnailWidthZero);
    }
    if page_index >= doc.page_count() {
        return Err(DocError::PageOutOfRange(page_index));
    }

    let width_px = max_width_px.clamp(THUMBNAIL_MIN_WIDTH_PX, THUMBNAIL_MAX_WIDTH_PX);
    let rendered = doc.render_page(page_index, width_px)?;
    encode_png(&rendered.rgba, rendered.width_px, rendered.height_px)
}

/// Encodes tightly packed RGBA pixels as an 8-bit RGBA PNG.
fn encode_png(rgba: &[u8], width_px: u32, height_px: u32) -> Result<Vec<u8>, DocError> {
    let expected = usize::try_from(width_px)
        .ok()
        .and_then(|width| {
            usize::try_from(height_px)
                .ok()
                .and_then(|height| width.checked_mul(height))
        })
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| DocError::Png("bitmap dimensions overflow".to_owned()))?;
    if width_px == 0 || height_px == 0 || rgba.len() != expected {
        return Err(DocError::Png(format!(
            "expected {expected} RGBA bytes for {width_px}x{height_px}, got {}",
            rgba.len()
        )));
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width_px, height_px);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|err| DocError::Png(err.to_string()))?;
        writer
            .write_image_data(rgba)
            .map_err(|err| DocError::Png(err.to_string()))?;
        writer
            .finish()
            .map_err(|err| DocError::Png(err.to_string()))?;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Recent files
// ---------------------------------------------------------------------------

/// One entry in the recent-files list.
///
/// Every field is supplied by the caller: this layer never reads a clock and never
/// derives a page number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentFile {
    /// Absolute path as the app spells it; also the dedupe key.
    pub path: String,
    pub display_name: String,
    pub page_count: usize,
    pub last_page: usize,
    /// Unix seconds, UTC, from the caller.
    pub last_opened: i64,
    /// The name of the library folder this file is filed under, if any.
    ///
    /// Kept as a name as well as an id so a reader that only knows the old shape
    /// still groups files the way it did. It is read from the folder tree, never
    /// written: filing goes through `folder_id`.
    #[serde(default)]
    pub folder: Option<String>,
    /// The folder this file is filed under, or `None` when it is unfiled.
    #[serde(default)]
    pub folder_id: Option<i64>,
    /// Whether he took this file out of the library listing.
    ///
    /// A removed file is still a file: its path stays valid, it opens by its path,
    /// and nothing on disk was touched to remove it. The listing skips it, and a
    /// refresh of the folder leaves it skipped.
    #[serde(default)]
    pub removed: bool,
    /// Unix seconds, UTC, when the file entered the library by being found in the
    /// folder the library refreshes from, rather than by being opened.
    ///
    /// A file that arrived this way has `last_opened` of 0: it is in the library,
    /// but nobody has read it yet, and nothing may claim it was opened.
    #[serde(default)]
    pub added_at: Option<i64>,
}

/// One file in the Drive folder the library reads from the cloud.
///
/// A row exists whether or not the file has been downloaded: `local_path` is the
/// downloaded copy, and is `None` while the file is only in the cloud. Nothing in
/// this row is trusted about what the file *is* beyond `is_pdf` (a name), and the
/// bytes are checked again before a copy is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudRow {
    pub folder_id: String,
    pub file_id: String,
    pub name: String,
    pub mime_type: Option<String>,
    pub size: Option<u64>,
    pub modified: Option<String>,
    /// Whether the row can ever be a handout: a PDF by name.
    pub is_pdf: bool,
    /// Where the downloaded copy sits, when there is one.
    pub local_path: Option<String>,
    /// Unix seconds, UTC, when that copy was written.
    pub fetched_at: Option<i64>,
    /// The remote `modified` this row's copy was fetched at.
    ///
    /// A refresh writes the folder's current `modified` and leaves the copy alone, so
    /// this is what says which version of the handout is actually on disk. `None` on a
    /// row with no copy, and on a row whose copy was taken before this was recorded.
    #[serde(default)]
    pub synced_modified: Option<String>,
}

impl CloudRow {
    /// Whether this row's file is on disk and ready to open.
    #[must_use]
    pub fn is_downloaded(&self) -> bool {
        self.local_path.is_some()
    }

    /// Whether the copy on disk is older than the file Drive now has.
    ///
    /// A refresh updates `modified` from the folder listing and keeps the copy exactly
    /// as it was, so the copy's own version (`synced_modified`) disagreeing with the
    /// folder's is the handout having changed in Drive after the copy was taken. A copy
    /// taken before its version was recorded falls back to `fetched_at`: a remote
    /// version newer than the moment the copy was written is newer than the copy.
    #[must_use]
    pub fn is_stale(&self) -> bool {
        if self.local_path.is_none() {
            return false;
        }
        let Some(remote) = self.modified.as_deref() else {
            return false;
        };
        match self.synced_modified.as_deref() {
            Some(copy) => crate::drive::version_is_newer(remote, copy),
            None => self
                .fetched_at
                .is_some_and(|fetched| crate::drive::version_is_newer_than_seconds(remote, fetched)),
        }
    }

    /// Whether the library should offer this file again: a copy is on disk, and that
    /// copy is not the version the folder has now.
    ///
    /// The copy is kept as it is. Nothing here fetches, deletes or re-keys anything: a
    /// stale row is a row that says so, and the person decides when to take the new one.
    #[must_use]
    pub fn needs_update(&self) -> bool {
        self.is_downloaded() && self.is_stale()
    }
}

/// The display name to show for a path: its file name, or the whole path if there is
/// no file name.
#[must_use]
pub fn display_name_for(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.to_string_lossy().into_owned(), |name| {
            name.to_string_lossy().into_owned()
        })
}

const RECENT_SCHEMA: &str = "\
CREATE TABLE IF NOT EXISTS recent_files (
    path         TEXT PRIMARY KEY NOT NULL,
    display_name TEXT NOT NULL,
    page_count   INTEGER NOT NULL,
    last_page    INTEGER NOT NULL,
    last_opened  INTEGER NOT NULL,
    added_at     INTEGER,
    removed      INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS recent_files_opened ON recent_files (last_opened DESC);
CREATE TABLE IF NOT EXISTS folders (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    parent_id  INTEGER,
    name       TEXT NOT NULL,
    colour     TEXT,
    shape      TEXT,
    favourite  INTEGER NOT NULL DEFAULT 0,
    position   INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS cloud_files (
    folder_id  TEXT NOT NULL,
    file_id    TEXT NOT NULL,
    name       TEXT NOT NULL,
    mime_type  TEXT,
    size       INTEGER,
    modified   TEXT,
    is_pdf     INTEGER NOT NULL,
    local_path TEXT,
    fetched_at INTEGER,
    synced_modified TEXT,
    PRIMARY KEY (folder_id, file_id)
);
";

/// The setting holding the folder the library refreshes from.
pub const LIBRARY_FOLDER_SETTING: &str = "library_folder";

/// The setting holding the Drive folder the library reads from the cloud.
pub const DRIVE_FOLDER_SETTING: &str = "drive_folder_id";

/// The setting holding the Drive API key he pasted in Settings.
///
/// A key, not a password: it is scoped to the Drive API and to this project's
/// quota. It is stored with the rest of his settings on his own machine and is
/// never sent back to the interface once saved.
pub const DRIVE_KEY_SETTING: &str = "drive_api_key";

/// The setting holding whether new PDFs in that folder come down by themselves.
///
/// Off unless he turns it on for the folder: a shared folder can be written by
/// anyone it was shared with, so nothing is fetched without a word from him.
pub const DRIVE_AUTO_SETTING: &str = "drive_auto_download";

/// One folder in the library tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderNode {
    pub id: i64,
    /// The folder this one sits inside, or `None` for a top-level folder.
    pub parent_id: Option<i64>,
    pub name: String,
    /// A palette key such as `amber`, or `None` for the default look.
    pub colour: Option<String>,
    /// An icon key such as `folder` or `star`, or `None` for the default shape.
    pub shape: Option<String>,
    pub favourite: bool,
    /// Where this folder sits among its siblings, smallest first.
    pub position: i64,
    pub created_at: i64,
    /// Files filed directly in this folder.
    pub file_count: usize,
    /// Files in this folder and in every folder under it.
    pub deep_count: usize,
}

/// The recent-files list, stored in a SQLite database at an explicit path.
///
/// The app decides where the database lives; this type only opens the path it is
/// given. Rows are deduped by `path` and listed newest first, ties broken by path so
/// the order is stable.
#[derive(Clone)]
pub struct RecentStore {
    conn: std::sync::Arc<Mutex<Connection>>,
}

impl std::fmt::Debug for RecentStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecentStore").finish_non_exhaustive()
    }
}


/// The columns a table has, or an empty list when the table does not exist.
fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>, DocError> {
    let mut statement = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|err| DocError::Recent(err.to_string()))?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|err| DocError::Recent(err.to_string()))?;
    let mut names = Vec::new();
    for column in columns {
        names.push(column.map_err(|err| DocError::Recent(err.to_string()))?);
    }
    Ok(names)
}

/// Rebuilds the flat `folders` table into the tree, keeping every folder and every
/// filing that was already there.
///
/// The old table was `folders(name, created_at)` and a file pointed at a folder by
/// name. The new one gives every folder an id and a place in a tree. Names that a
/// file mentions but that the old table never held are turned into top-level
/// folders too, so no filing is lost. Running this on a database that already has
/// the tree does nothing.
fn migrate_folder_tree(conn: &Connection) -> Result<(), DocError> {
    let columns = table_columns(conn, "folders")?;
    if columns.iter().any(|column| column == "id") {
        return Ok(());
    }
    if !columns.is_empty() {
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE folders_tree (
                 id         INTEGER PRIMARY KEY AUTOINCREMENT,
                 parent_id  INTEGER,
                 name       TEXT NOT NULL,
                 colour     TEXT,
                 shape      TEXT,
                 favourite  INTEGER NOT NULL DEFAULT 0,
                 position   INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL
             );
             INSERT INTO folders_tree (parent_id, name, colour, shape, favourite, position, created_at)
             SELECT NULL, name, NULL, NULL, 0,
                    ROW_NUMBER() OVER (ORDER BY created_at ASC, name ASC) - 1,
                    created_at
             FROM folders;
             DROP TABLE folders;
             ALTER TABLE folders_tree RENAME TO folders;
             CREATE INDEX IF NOT EXISTS folders_parent ON folders (parent_id, position, name);
             COMMIT;",
        )
        .map_err(|err| DocError::Recent(err.to_string()))?;
    }
    // A file can name a folder the old table never held; keep that filing too.
    conn.execute(
        "INSERT INTO folders (parent_id, name, colour, shape, favourite, position, created_at)
         SELECT NULL, name, NULL, NULL, 0, 0, 0
         FROM (SELECT DISTINCT TRIM(folder) AS name
                 FROM recent_files
                WHERE folder IS NOT NULL
                  AND TRIM(folder) <> ''
                  AND TRIM(folder) NOT IN (SELECT name FROM folders))",
        [],
    )
    .map_err(|err| DocError::Recent(err.to_string()))?;
    // Top-level order: the order the old table listed them in, then anything new.
    let mut statement = conn
        .prepare("SELECT id FROM folders WHERE parent_id IS NULL ORDER BY position ASC, name ASC")
        .map_err(|err| DocError::Recent(err.to_string()))?;
    let ids = statement
        .query_map([], |row| row.get::<_, i64>(0))
        .map_err(|err| DocError::Recent(err.to_string()))?;
    let mut ordered = Vec::new();
    for id in ids {
        ordered.push(id.map_err(|err| DocError::Recent(err.to_string()))?);
    }
    drop(statement);
    for (position, id) in ordered.iter().enumerate() {
        let position = i64::try_from(position).unwrap_or(i64::MAX);
        conn.execute(
            "UPDATE folders SET position = ?2 WHERE id = ?1",
            params![id, position],
        )
        .map_err(|err| DocError::Recent(err.to_string()))?;
    }
    // Point every file at the id of the folder it named.
    conn.execute(
        "UPDATE recent_files
            SET folder_id = (SELECT f.id FROM folders f
                              WHERE f.parent_id IS NULL AND f.name = TRIM(recent_files.folder))
          WHERE folder_id IS NULL AND folder IS NOT NULL AND TRIM(folder) <> ''",
        [],
    )
    .map_err(|err| DocError::Recent(err.to_string()))?;
    Ok(())
}

/// Adds `column` to `table` when an older database does not have it yet, so a
/// library created before that column existed keeps working.
///
/// `table`, `column` and `decl` are only ever called with the constants in this
/// module; they are spliced into DDL because SQLite cannot bind an identifier.
fn add_column_if_missing(
    conn: &Connection,
    table: &str,
    column: &str,
    decl: &str,
) -> Result<(), DocError> {
    let mut statement = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|err| DocError::Recent(err.to_string()))?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|err| DocError::Recent(err.to_string()))?;
    for present in columns {
        let present = present.map_err(|err| DocError::Recent(err.to_string()))?;
        if present == column {
            return Ok(());
        }
    }
    conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"), [])
        .map_err(|err| DocError::Recent(err.to_string()))?;
    Ok(())
}

/// The longest folder name the library accepts.
const FOLDER_NAME_MAX_CHARS: usize = 80;
/// The longest colour or shape key the library accepts.
const FOLDER_STYLE_MAX_CHARS: usize = 32;

/// Trims a folder name and refuses one that cannot be drawn.
fn validate_folder_name(name: &str) -> Result<String, DocError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(DocError::Recent("a folder name cannot be empty".to_owned()));
    }
    if name.chars().count() > FOLDER_NAME_MAX_CHARS {
        return Err(DocError::Recent(format!(
            "a folder name cannot be longer than {FOLDER_NAME_MAX_CHARS} characters"
        )));
    }
    Ok(name.to_owned())
}

/// Trims a colour or shape key. An empty value clears it back to the default.
fn validate_style(value: &str, what: &str) -> Result<Option<String>, DocError> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().count() > FOLDER_STYLE_MAX_CHARS {
        return Err(DocError::Recent(format!(
            "a folder {what} cannot be longer than {FOLDER_STYLE_MAX_CHARS} characters"
        )));
    }
    Ok(Some(value.to_owned()))
}

/// Fails when no folder has that id.
fn require_folder(conn: &Connection, id: i64) -> Result<(), DocError> {
    let found: Option<i64> = conn
        .query_row("SELECT id FROM folders WHERE id = ?1", params![id], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|err| DocError::Recent(err.to_string()))?;
    if found.is_none() {
        return Err(DocError::Recent(format!("no folder with id {id}")));
    }
    Ok(())
}

/// The folder a folder sits in, or `None` at the top level.
fn folder_parent(conn: &Connection, id: i64) -> Result<Option<i64>, DocError> {
    conn.query_row(
        "SELECT parent_id FROM folders WHERE id = ?1",
        params![id],
        |row| row.get::<_, Option<i64>>(0),
    )
    .optional()
    .map_err(|err| DocError::Recent(err.to_string()))?
    .ok_or_else(|| DocError::Recent(format!("no folder with id {id}")))
}

/// Whether a folder at this level already has this name, ignoring case and ignoring
/// one folder (the one being renamed or moved).
fn sibling_name_taken(
    conn: &Connection,
    parent: Option<i64>,
    name: &str,
    except: Option<i64>,
) -> Result<bool, DocError> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT id FROM folders
              WHERE parent_id IS ?1 AND lower(name) = lower(?2) AND id IS NOT ?3
              LIMIT 1",
            params![parent, name, except],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| DocError::Recent(err.to_string()))?;
    Ok(found.is_some())
}

/// The place a new folder takes at the end of its siblings.
fn next_position(conn: &Connection, parent: Option<i64>) -> Result<i64, DocError> {
    let highest: Option<i64> = conn
        .query_row(
            "SELECT MAX(position) FROM folders WHERE parent_id IS ?1",
            params![parent],
            |row| row.get(0),
        )
        .map_err(|err| DocError::Recent(err.to_string()))?;
    Ok(highest.map_or(0, |position| position.saturating_add(1)))
}

/// Rewrites the places of one level as 0, 1, 2, ... in their current order, so a
/// delete or a move never leaves a gap or a tie.
fn renumber_siblings(conn: &Connection, parent: Option<i64>) -> Result<(), DocError> {
    let mut statement = conn
        .prepare(
            "SELECT id FROM folders WHERE parent_id IS ?1 ORDER BY position ASC, name ASC",
        )
        .map_err(|err| DocError::Recent(err.to_string()))?;
    let ids = statement
        .query_map(params![parent], |row| row.get::<_, i64>(0))
        .map_err(|err| DocError::Recent(err.to_string()))?;
    let mut ordered = Vec::new();
    for id in ids {
        ordered.push(id.map_err(|err| DocError::Recent(err.to_string()))?);
    }
    drop(statement);
    for (place, id) in ordered.iter().enumerate() {
        conn.execute(
            "UPDATE folders SET position = ?2 WHERE id = ?1",
            params![id, i64::try_from(place).unwrap_or(i64::MAX)],
        )
        .map_err(|err| DocError::Recent(err.to_string()))?;
    }
    Ok(())
}

/// Puts one folder at `position` among its siblings and renumbers the level.
fn place_sibling(
    conn: &Connection,
    id: i64,
    parent: Option<i64>,
    position: i64,
) -> Result<(), DocError> {
    let mut statement = conn
        .prepare(
            "SELECT id FROM folders
              WHERE parent_id IS ?1 AND id IS NOT ?2
              ORDER BY position ASC, name ASC",
        )
        .map_err(|err| DocError::Recent(err.to_string()))?;
    let ids = statement
        .query_map(params![parent, id], |row| row.get::<_, i64>(0))
        .map_err(|err| DocError::Recent(err.to_string()))?;
    let mut siblings = Vec::new();
    for sibling in ids {
        siblings.push(sibling.map_err(|err| DocError::Recent(err.to_string()))?);
    }
    drop(statement);
    let target = usize::try_from(position.max(0)).unwrap_or(usize::MAX);
    let at = target.min(siblings.len());
    siblings.insert(at, id);
    for (place, sibling) in siblings.iter().enumerate() {
        conn.execute(
            "UPDATE folders SET position = ?2 WHERE id = ?1",
            params![sibling, i64::try_from(place).unwrap_or(i64::MAX)],
        )
        .map_err(|err| DocError::Recent(err.to_string()))?;
    }
    Ok(())
}

/// Whether `candidate` is inside `ancestor`, however deep.
fn is_descendant(conn: &Connection, candidate: i64, ancestor: i64) -> Result<bool, DocError> {
    let mut cursor = Some(candidate);
    let mut guard = 0_usize;
    while let Some(id) = cursor {
        if id == ancestor {
            return Ok(true);
        }
        cursor = folder_parent(conn, id)?;
        guard += 1;
        if guard > 10_000 {
            break;
        }
    }
    Ok(false)
}

impl RecentStore {
    /// Opens (creating if needed) the recent-files database at `path`.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the database cannot be opened or its schema
    /// cannot be created.
    pub fn open(path: &Path) -> Result<Self, DocError> {
        let conn = Connection::open(path).map_err(|err| DocError::Recent(err.to_string()))?;
        conn.execute_batch(RECENT_SCHEMA)
            .map_err(|err| DocError::Recent(err.to_string()))?;
        add_column_if_missing(&conn, "recent_files", "folder", "TEXT")?;
        add_column_if_missing(&conn, "recent_files", "added_at", "INTEGER")?;
        add_column_if_missing(&conn, "recent_files", "folder_id", "INTEGER")?;
        add_column_if_missing(&conn, "recent_files", "removed", "INTEGER NOT NULL DEFAULT 0")?;
        // A copy's own remote version, so a later listing can say whether the copy is
        // still the version the folder has. Rows written before this column existed
        // fall back to `fetched_at`.
        add_column_if_missing(&conn, "cloud_files", "synced_modified", "TEXT")?;
        migrate_folder_tree(&conn)?;
        conn.execute(
            "CREATE INDEX IF NOT EXISTS folders_parent ON folders (parent_id, position, name)",
            [],
        )
        .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(Self {
            conn: std::sync::Arc::new(Mutex::new(conn)),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Connection>, DocError> {
        self.conn
            .lock()
            .map_err(|_| DocError::Recent("recent files database lock is poisoned".to_owned()))
    }

    /// Inserts `file`, or replaces the entry with the same path.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the write fails or a page number does not fit in
    /// a SQLite integer.
    pub fn add_or_update(&self, file: &RecentFile) -> Result<(), DocError> {
        let page_count = i64::try_from(file.page_count).map_err(|_| {
            DocError::Recent(format!("page count {} is too large", file.page_count))
        })?;
        let last_page = i64::try_from(file.last_page).map_err(|_| {
            DocError::Recent(format!("page index {} is too large", file.last_page))
        })?;

        self.lock()?
            .execute(
                "INSERT INTO recent_files (path, display_name, page_count, last_page, last_opened, folder, added_at, folder_id, removed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(path) DO UPDATE SET
                     display_name = excluded.display_name,
                     page_count   = excluded.page_count,
                     last_page    = excluded.last_page,
                     last_opened  = excluded.last_opened,
                     folder       = COALESCE(excluded.folder, recent_files.folder),
                     added_at     = COALESCE(recent_files.added_at, excluded.added_at),
                     folder_id    = COALESCE(excluded.folder_id, recent_files.folder_id),
                     removed      = recent_files.removed",
                params![
                    file.path,
                    file.display_name,
                    page_count,
                    last_page,
                    file.last_opened,
                    file.folder,
                    file.added_at,
                    file.folder_id,
                    i64::from(file.removed)
                ],
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(())
    }

    /// Returns up to `limit` entries, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the query fails or a stored value is out of range.
    pub fn list(&self, limit: usize) -> Result<Vec<RecentFile>, DocError> {
        self.list_with(limit, false)
    }

    /// The files he took out of the library, newest first, so they can be put back.
    ///
    /// A removed file was never touched on disk: this lists the library's record of
    /// it, nothing more.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the query fails or a stored value is out of range.
    pub fn list_removed(&self, limit: usize) -> Result<Vec<RecentFile>, DocError> {
        self.list_with(limit, true)
    }

    /// Lists the library, either the files it shows or the ones he removed.
    fn list_with(&self, limit: usize, removed: bool) -> Result<Vec<RecentFile>, DocError> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let conn = self.lock()?;
        let mut statement = conn
            .prepare(
                "SELECT r.path, r.display_name, r.page_count, r.last_page, r.last_opened,
                        COALESCE(f.name, r.folder), r.added_at, r.folder_id, r.removed
                   FROM recent_files r
                   LEFT JOIN folders f ON f.id = r.folder_id
                  WHERE r.removed = ?2
                  ORDER BY COALESCE(NULLIF(r.last_opened, 0), r.added_at, 0) DESC, r.path ASC
                  LIMIT ?1",
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;

        let rows = statement
            .query_map(params![limit, i64::from(removed)], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<i64>>(7)?,
                    row.get::<_, i64>(8)?,
                ))
            })
            .map_err(|err| DocError::Recent(err.to_string()))?;

        let mut entries = Vec::new();
        for row in rows {
            let (
                path,
                display_name,
                page_count,
                last_page,
                last_opened,
                folder,
                added_at,
                folder_id,
                removed,
            ) = row.map_err(|err| DocError::Recent(err.to_string()))?;
            entries.push(RecentFile {
                page_count: usize::try_from(page_count).map_err(|_| {
                    DocError::Recent(format!("stored page count {page_count} is negative"))
                })?,
                last_page: usize::try_from(last_page).map_err(|_| {
                    DocError::Recent(format!("stored page index {last_page} is negative"))
                })?,
                path,
                display_name,
                last_opened,
                folder,
                folder_id,
                removed: removed != 0,
                added_at,
            });
        }
        Ok(entries)
    }

    /// Every path the library holds, whether it is shown or removed.
    ///
    /// A sweep of the folder uses this so a file he removed is not read again or
    /// counted as new.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the query fails.
    pub fn known_paths(&self) -> Result<Vec<String>, DocError> {
        let conn = self.lock()?;
        let mut statement = conn
            .prepare("SELECT path FROM recent_files")
            .map_err(|err| DocError::Recent(err.to_string()))?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|err| DocError::Recent(err.to_string()))?;
        let mut paths = Vec::new();
        for row in rows {
            paths.push(row.map_err(|err| DocError::Recent(err.to_string()))?);
        }
        Ok(paths)
    }

    /// Takes a file out of the library listing, or puts it back.
    ///
    /// Nothing on disk changes either way: no rename, no move, no write, no delete.
    /// The path stays valid and the file still opens by its path. Reports whether the
    /// library had such a file.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the update fails.
    pub fn set_file_removed(&self, path: &str, removed: bool) -> Result<bool, DocError> {
        let updated = self
            .lock()?
            .execute(
                "UPDATE recent_files SET removed = ?2 WHERE path = ?1",
                params![path, i64::from(removed)],
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(updated > 0)
    }

    /// Returns the stored entry for `path`, or `None` when the library has no entry.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the query fails or a stored value is out of range.
    pub fn get(&self, path: &str) -> Result<Option<RecentFile>, DocError> {
        let conn = self.lock()?;
        let mut statement = conn
            .prepare(
                "SELECT r.path, r.display_name, r.page_count, r.last_page, r.last_opened,
                        COALESCE(f.name, r.folder), r.added_at, r.folder_id, r.removed
                   FROM recent_files r
                   LEFT JOIN folders f ON f.id = r.folder_id
                  WHERE r.path = ?1",
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;

        let row = statement
            .query_row(params![path], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<i64>>(7)?,
                    row.get::<_, i64>(8)?,
                ))
            })
            .optional()
            .map_err(|err| DocError::Recent(err.to_string()))?;

        let Some((
            path,
            display_name,
            page_count,
            last_page,
            last_opened,
            folder,
            added_at,
            folder_id,
            removed,
        )) = row
        else {
            return Ok(None);
        };
        Ok(Some(RecentFile {
            page_count: usize::try_from(page_count)
                .map_err(|_| DocError::Recent(format!("stored page count {page_count} is negative")))?,
            last_page: usize::try_from(last_page)
                .map_err(|_| DocError::Recent(format!("stored page index {last_page} is negative")))?,
            path,
            display_name,
            last_opened,
            folder,
            folder_id,
            removed: removed != 0,
            added_at,
        }))
    }

    /// Removes the entry for `path`, reporting whether anything was removed.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the delete fails.
    pub fn remove(&self, path: &str) -> Result<bool, DocError> {
        let removed = self
            .lock()?
            .execute("DELETE FROM recent_files WHERE path = ?1", params![path])
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(removed > 0)
    }

    /// Removes every entry.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the delete fails.
    pub fn clear(&self) -> Result<(), DocError> {
        self.lock()?
            .execute("DELETE FROM recent_files", [])
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(())
    }

    /// Lists the library folders, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the query fails.
    /// The whole folder tree, deepest-first by each folder's place among its
    /// siblings, with how many files sit in each folder and in everything under it.
    ///
    /// One call answers the sidebar: the nodes carry their parent, so the client
    /// nests them without asking again per folder.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the query fails.
    pub fn folder_tree(&self) -> Result<Vec<FolderNode>, DocError> {
        let conn = self.lock()?;
        let mut statement = conn
            .prepare(
                "SELECT id, parent_id, name, colour, shape, favourite, position, created_at
                   FROM folders
                  ORDER BY position ASC, name ASC",
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        let rows = statement
            .query_map([], |row| {
                Ok(FolderNode {
                    id: row.get(0)?,
                    parent_id: row.get(1)?,
                    name: row.get(2)?,
                    colour: row.get(3)?,
                    shape: row.get(4)?,
                    favourite: row.get::<_, i64>(5)? != 0,
                    position: row.get(6)?,
                    created_at: row.get(7)?,
                    file_count: 0,
                    deep_count: 0,
                })
            })
            .map_err(|err| DocError::Recent(err.to_string()))?;
        let mut nodes = Vec::new();
        for row in rows {
            nodes.push(row.map_err(|err| DocError::Recent(err.to_string()))?);
        }
        drop(statement);

        let mut direct: HashMap<i64, usize> = HashMap::new();
        let mut statement = conn
            .prepare(
                "SELECT folder_id, COUNT(*) FROM recent_files
                  WHERE folder_id IS NOT NULL AND removed = 0
                  GROUP BY folder_id",
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        let counts = statement
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
            .map_err(|err| DocError::Recent(err.to_string()))?;
        for count in counts {
            let (id, files) = count.map_err(|err| DocError::Recent(err.to_string()))?;
            direct.insert(id, usize::try_from(files).unwrap_or(0));
        }
        drop(statement);

        for node in &mut nodes {
            node.file_count = direct.get(&node.id).copied().unwrap_or(0);
        }

        // A folder's deep count is the sum of the direct counts of every folder in
        // the chain above it, so one pass over the folders answers every count and
        // the sidebar never asks per folder.
        let parents: HashMap<i64, Option<i64>> = nodes
            .iter()
            .map(|node| (node.id, node.parent_id))
            .collect();
        let places: HashMap<i64, usize> = nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.id, index))
            .collect();
        let direct_counts: Vec<usize> = nodes.iter().map(|node| node.file_count).collect();
        let mut deep = direct_counts.clone();
        for (index, node) in nodes.iter().enumerate() {
            let mut cursor = parents.get(&node.id).copied().flatten();
            let mut guard = 0_usize;
            while let Some(parent) = cursor {
                if let Some(&place) = places.get(&parent) {
                    deep[place] += direct_counts[index];
                }
                cursor = parents.get(&parent).copied().flatten();
                guard += 1;
                if guard > 10_000 {
                    break;
                }
            }
        }
        for (node, total) in nodes.iter_mut().zip(deep) {
            node.deep_count = total;
        }

        // Depth-first, siblings in their own order: the order a sidebar draws in.
        let mut children: HashMap<Option<i64>, Vec<usize>> = HashMap::new();
        for (index, node) in nodes.iter().enumerate() {
            children.entry(node.parent_id).or_default().push(index);
        }
        let mut ordered: Vec<FolderNode> = Vec::with_capacity(nodes.len());
        let mut stack: Vec<usize> = children
            .get(&None)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .rev()
            .collect();
        let mut seen = 0_usize;
        while let Some(index) = stack.pop() {
            let node = nodes[index].clone();
            if let Some(kids) = children.get(&Some(node.id)) {
                for kid in kids.iter().rev() {
                    stack.push(*kid);
                }
            }
            ordered.push(node);
            seen += 1;
            if seen > nodes.len() {
                break;
            }
        }
        // Anything unreachable (a parent cycle cannot be made through the API, but a
        // hand-edited database could hold one) is still listed, at the end.
        if ordered.len() < nodes.len() {
            let listed: std::collections::HashSet<i64> = ordered.iter().map(|n| n.id).collect();
            for node in nodes {
                if !listed.contains(&node.id) {
                    ordered.push(node);
                }
            }
        }
        Ok(ordered)
    }

    /// Creates a folder under `parent`, or at the top level when it is `None`, and
    /// returns its id.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] when the name is blank or too long, when the
    /// parent does not exist, or when a folder with that name is already there at
    /// that level (names are compared without case).
    pub fn create_folder_in(
        &self,
        parent: Option<i64>,
        name: &str,
        now: i64,
    ) -> Result<i64, DocError> {
        let name = validate_folder_name(name)?;
        let conn = self.lock()?;
        if let Some(parent) = parent {
            require_folder(&conn, parent)?;
        }
        if sibling_name_taken(&conn, parent, &name, None)? {
            return Err(DocError::Recent(format!(
                "a folder named {name} is already here"
            )));
        }
        let position = next_position(&conn, parent)?;
        conn.execute(
            "INSERT INTO folders (parent_id, name, colour, shape, favourite, position, created_at)
             VALUES (?1, ?2, NULL, NULL, 0, ?3, ?4)",
            params![parent, name, position, now],
        )
        .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(conn.last_insert_rowid())
    }

    /// Renames a folder. Its children and its files follow it.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] when the folder is not there, the name is blank
    /// or too long, or a sibling already has that name.
    pub fn rename_folder_by_id(&self, id: i64, name: &str) -> Result<(), DocError> {
        let name = validate_folder_name(name)?;
        let conn = self.lock()?;
        let parent = folder_parent(&conn, id)?;
        if sibling_name_taken(&conn, parent, &name, Some(id))? {
            return Err(DocError::Recent(format!(
                "a folder named {name} is already here"
            )));
        }
        conn.execute(
            "UPDATE folders SET name = ?2 WHERE id = ?1",
            params![id, name],
        )
        .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(())
    }

    /// Sets a folder's look: its colour, its shape, or both.
    ///
    /// `None` leaves that part as it is; an empty string clears it back to the
    /// default look.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] when the folder is not there or a value is too long.
    pub fn set_folder_style(
        &self,
        id: i64,
        colour: Option<&str>,
        shape: Option<&str>,
    ) -> Result<(), DocError> {
        let colour = colour.map(|value| validate_style(value, "colour")).transpose()?;
        let shape = shape.map(|value| validate_style(value, "shape")).transpose()?;
        let conn = self.lock()?;
        require_folder(&conn, id)?;
        if let Some(colour) = colour {
            conn.execute(
                "UPDATE folders SET colour = ?2 WHERE id = ?1",
                params![id, colour],
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        }
        if let Some(shape) = shape {
            conn.execute(
                "UPDATE folders SET shape = ?2 WHERE id = ?1",
                params![id, shape],
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        }
        Ok(())
    }

    /// Marks a folder as a favourite, or takes the mark off.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] when the folder is not there.
    pub fn set_folder_favourite(&self, id: i64, favourite: bool) -> Result<(), DocError> {
        let conn = self.lock()?;
        require_folder(&conn, id)?;
        conn.execute(
            "UPDATE folders SET favourite = ?2 WHERE id = ?1",
            params![id, i64::from(favourite)],
        )
        .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(())
    }

    /// Deletes a folder. Nothing on disk is touched and nothing leaves the library:
    /// the folder's files become unfiled, and the folders inside it move up to where
    /// it was.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] when the delete fails.
    pub fn delete_folder_by_id(&self, id: i64) -> Result<bool, DocError> {
        let mut conn = self.lock()?;
        // Deleting a folder that is already gone is nothing to do, not a failure.
        let parent = conn
            .query_row(
                "SELECT parent_id FROM folders WHERE id = ?1",
                params![id],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()
            .map_err(|err| DocError::Recent(err.to_string()))?;
        let Some(parent) = parent else {
            return Ok(false);
        };
        let transaction = conn
            .transaction()
            .map_err(|err| DocError::Recent(err.to_string()))?;
        transaction
            .execute(
                "UPDATE folders SET parent_id = ?2 WHERE parent_id = ?1",
                params![id, parent],
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        transaction
            .execute(
                "UPDATE recent_files SET folder_id = NULL, folder = NULL WHERE folder_id = ?1",
                params![id],
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        let removed = transaction
            .execute("DELETE FROM folders WHERE id = ?1", params![id])
            .map_err(|err| DocError::Recent(err.to_string()))?;
        transaction
            .commit()
            .map_err(|err| DocError::Recent(err.to_string()))?;
        renumber_siblings(&conn, parent)?;
        Ok(removed > 0)
    }

    /// Moves a folder under another folder, or to the top level with `None`, and
    /// optionally to a place among its new siblings.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] when the folder or the new parent is not there,
    /// when the new parent is the folder itself or a folder inside it, or when a
    /// folder with the same name is already at that level.
    pub fn move_folder(
        &self,
        id: i64,
        parent: Option<i64>,
        position: Option<i64>,
    ) -> Result<(), DocError> {
        let conn = self.lock()?;
        require_folder(&conn, id)?;
        if let Some(parent) = parent {
            require_folder(&conn, parent)?;
            if parent == id || is_descendant(&conn, parent, id)? {
                return Err(DocError::Recent(
                    "a folder cannot be moved inside itself".to_owned(),
                ));
            }
        }
        let name: String = conn
            .query_row("SELECT name FROM folders WHERE id = ?1", params![id], |row| {
                row.get(0)
            })
            .map_err(|err| DocError::Recent(err.to_string()))?;
        if sibling_name_taken(&conn, parent, &name, Some(id))? {
            return Err(DocError::Recent(format!(
                "a folder named {name} is already there"
            )));
        }
        let old_parent = folder_parent(&conn, id)?;
        conn.execute(
            "UPDATE folders SET parent_id = ?2 WHERE id = ?1",
            params![id, parent],
        )
        .map_err(|err| DocError::Recent(err.to_string()))?;
        renumber_siblings(&conn, old_parent)?;
        match position {
            Some(position) => place_sibling(&conn, id, parent, position)?,
            None => {
                let end = next_position(&conn, parent)?;
                conn.execute(
                    "UPDATE folders SET position = ?2 WHERE id = ?1",
                    params![id, end],
                )
                .map_err(|err| DocError::Recent(err.to_string()))?;
                renumber_siblings(&conn, parent)?;
            }
        }
        Ok(())
    }

    /// Moves a folder to a place among its own siblings.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] when the folder is not there.
    pub fn set_folder_position(&self, id: i64, position: i64) -> Result<(), DocError> {
        let conn = self.lock()?;
        require_folder(&conn, id)?;
        let parent = folder_parent(&conn, id)?;
        place_sibling(&conn, id, parent, position)?;
        Ok(())
    }

    /// Files `path` under a folder, or unfiles it when `folder_id` is `None`.
    /// Reports whether the file is in the library at all.
    ///
    /// This only changes where the file appears in the library. Nothing on disk is
    /// moved, renamed or touched.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] when the folder is not there or the update fails.
    pub fn set_file_folder_id(
        &self,
        path: &str,
        folder_id: Option<i64>,
    ) -> Result<bool, DocError> {
        let conn = self.lock()?;
        if let Some(folder_id) = folder_id {
            require_folder(&conn, folder_id)?;
        }
        let updated = conn
            .execute(
                "UPDATE recent_files SET folder_id = ?2, folder = NULL WHERE path = ?1",
                params![path, folder_id],
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(updated > 0)
    }

    /* --------------------------------------------------- legacy, name-based API */

    /// The names of the top-level folders, in their order. Superseded by
    /// [`RecentStore::folder_tree`].
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the query fails.
    pub fn folders(&self) -> Result<Vec<String>, DocError> {
        Ok(self
            .folder_tree()?
            .into_iter()
            .filter(|node| node.parent_id.is_none())
            .map(|node| node.name)
            .collect())
    }

    /// Creates a top-level folder. An existing name is not an error.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the insert fails or the name is blank.
    pub fn create_folder(&self, name: &str, now: i64) -> Result<(), DocError> {
        match self.create_folder_in(None, name, now) {
            Ok(_) => Ok(()),
            Err(DocError::Recent(message)) if message.starts_with("a folder named") => Ok(()),
            Err(err) => Err(err),
        }
    }

    /// Renames a top-level folder. Superseded by [`RecentStore::rename_folder_by_id`].
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the folder does not exist or the new name is
    /// blank or already taken at the top level.
    pub fn rename_folder(&self, from: &str, to: &str) -> Result<(), DocError> {
        let id = self
            .folder_id_by_name(from)?
            .ok_or_else(|| DocError::Recent(format!("no folder named {from}")))?;
        self.rename_folder_by_id(id, to)
    }

    /// Deletes a top-level folder. Its files stay in the library, unfiled.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the delete fails.
    pub fn delete_folder(&self, name: &str) -> Result<bool, DocError> {
        let Some(id) = self.folder_id_by_name(name)? else {
            return Ok(false);
        };
        self.delete_folder_by_id(id)
    }

    /// Files `path` under a top-level folder by name. Superseded by
    /// [`RecentStore::set_file_folder_id`].
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the update fails.
    pub fn set_file_folder(&self, path: &str, folder: Option<&str>) -> Result<bool, DocError> {
        let id = match folder {
            Some(name) if !name.trim().is_empty() => self.folder_id_by_name(name)?,
            _ => None,
        };
        self.set_file_folder_id(path, id)
    }

    /// The id of a top-level folder by name, or `None`.
    fn folder_id_by_name(&self, name: &str) -> Result<Option<i64>, DocError> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT id FROM folders WHERE parent_id IS NULL AND lower(name) = lower(?1)",
            params![name.trim()],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|err| DocError::Recent(err.to_string()))
    }
}

/// Adds a row only when the library has no row for that path.
impl RecentStore {
    /// Inserts `file` when no row with its path exists yet, and reports whether it
    /// did. An existing row is left exactly as it is: a file he has opened keeps its
    /// `last_opened`, its page and its folder.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the write fails or a page number does not fit
    /// in a SQLite integer.
    pub fn insert_if_absent(&self, file: &RecentFile) -> Result<bool, DocError> {
        let page_count = i64::try_from(file.page_count).map_err(|_| {
            DocError::Recent(format!("page count {} is too large", file.page_count))
        })?;
        let last_page = i64::try_from(file.last_page).map_err(|_| {
            DocError::Recent(format!("page index {} is too large", file.last_page))
        })?;
        let inserted = self
            .lock()?
            .execute(
                "INSERT INTO recent_files (path, display_name, page_count, last_page, last_opened, folder, added_at, folder_id, removed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(path) DO NOTHING",
                params![
                    file.path,
                    file.display_name,
                    page_count,
                    last_page,
                    file.last_opened,
                    file.folder,
                    file.added_at,
                    file.folder_id,
                    i64::from(file.removed)
                ],
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(inserted > 0)
    }

    /// Reads one library setting, or `None` when it has never been set.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the query fails.
    pub fn setting(&self, key: &str) -> Result<Option<String>, DocError> {
        let conn = self.lock()?;
        let mut statement = conn
            .prepare("SELECT value FROM settings WHERE key = ?1")
            .map_err(|err| DocError::Recent(err.to_string()))?;
        let value = statement
            .query_row(params![key], |row| row.get::<_, String>(0))
            .optional()
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(value)
    }

    /// Stores one library setting.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the write fails.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), DocError> {
        self.lock()?
            .execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(())
    }

    /// Forgets one library setting.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the delete fails.
    pub fn clear_setting(&self, key: &str) -> Result<(), DocError> {
        self.lock()?
            .execute("DELETE FROM settings WHERE key = ?1", params![key])
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(())
    }

    /// The folder the library refreshes from, when one is set.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the read fails.
    pub fn library_folder(&self) -> Result<Option<PathBuf>, DocError> {
        let stored = self.setting(LIBRARY_FOLDER_SETTING)?;
        Ok(stored.and_then(|value| {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
        }))
    }

    /// Stores the folder the library refreshes from.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the write fails.
    pub fn set_library_folder(&self, folder: &Path) -> Result<(), DocError> {
        self.set_setting(LIBRARY_FOLDER_SETTING, &folder.to_string_lossy())
    }

    /// Forgets the folder the library refreshes from.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the delete fails.
    pub fn clear_library_folder(&self) -> Result<(), DocError> {
        self.clear_setting(LIBRARY_FOLDER_SETTING)
    }

    /* ------------------------------------------------------- the cloud folder */

    /// The Drive folder the library reads from the cloud, when one is set.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the read fails.
    pub fn drive_folder(&self) -> Result<Option<String>, DocError> {
        let stored = self.setting(DRIVE_FOLDER_SETTING)?;
        Ok(stored.and_then(|value| {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }))
    }

    /// Stores the Drive folder the library reads from the cloud.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the write fails.
    pub fn set_drive_folder(&self, folder_id: &str) -> Result<(), DocError> {
        self.set_setting(DRIVE_FOLDER_SETTING, folder_id)
    }

    /// Forgets the Drive folder.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the delete fails.
    pub fn clear_drive_folder(&self) -> Result<(), DocError> {
        self.clear_setting(DRIVE_FOLDER_SETTING)
    }

    /// The Drive API key he saved, when he has saved one.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the read fails.
    pub fn drive_api_key(&self) -> Result<Option<String>, DocError> {
        let stored = self.setting(DRIVE_KEY_SETTING)?;
        Ok(stored.and_then(|value| {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }))
    }

    /// Saves the Drive API key. An empty string clears it.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the write fails.
    pub fn set_drive_api_key(&self, key: &str) -> Result<(), DocError> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return self.clear_drive_api_key();
        }
        self.set_setting(DRIVE_KEY_SETTING, trimmed)
    }

    /// Forgets the saved Drive API key.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the delete fails.
    pub fn clear_drive_api_key(&self) -> Result<(), DocError> {
        self.clear_setting(DRIVE_KEY_SETTING)
    }

    /// Whether new PDFs in that folder are fetched without being asked.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the read fails.
    pub fn drive_auto_download(&self) -> Result<bool, DocError> {
        Ok(self.setting(DRIVE_AUTO_SETTING)?.as_deref() == Some("1"))
    }

    /// Turns auto-download on or off for the folder.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the write fails.
    pub fn set_drive_auto_download(&self, on: bool) -> Result<(), DocError> {
        self.set_setting(DRIVE_AUTO_SETTING, if on { "1" } else { "0" })
    }

    /// Every row kept for one Drive folder, by name.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the query fails.
    pub fn cloud_files(&self, folder_id: &str) -> Result<Vec<CloudRow>, DocError> {
        let conn = self.lock()?;
        let mut statement = conn
            .prepare(
                "SELECT folder_id, file_id, name, mime_type, size, modified, is_pdf, local_path, fetched_at, synced_modified
                 FROM cloud_files WHERE folder_id = ?1
                 ORDER BY name COLLATE NOCASE ASC, file_id ASC",
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        let rows = statement
            .query_map(params![folder_id], |row| {
                Ok(CloudRow {
                    folder_id: row.get(0)?,
                    file_id: row.get(1)?,
                    name: row.get(2)?,
                    mime_type: row.get(3)?,
                    size: row.get::<_, Option<i64>>(4)?.and_then(|size| u64::try_from(size).ok()),
                    modified: row.get(5)?,
                    is_pdf: row.get::<_, i64>(6)? != 0,
                    local_path: row.get(7)?,
                    fetched_at: row.get(8)?,
                    synced_modified: row.get(9)?,
                })
            })
            .map_err(|err| DocError::Recent(err.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|err| DocError::Recent(err.to_string()))?);
        }
        Ok(out)
    }

    /// Writes one folder listing: new rows are added, known rows are updated and
    /// keep the copy they already have.
    ///
    /// A row the listing no longer has is dropped, unless its file is on disk:
    /// a handout that moved out of the folder is still open in the library until
    /// he closes it, and its copy is not deleted behind his back.
    ///
    /// `modified` is the folder's version, so it follows the listing. The copy's own
    /// version (`synced_modified`) and its path are left exactly as they are: a file
    /// that changed in Drive keeps its old copy on disk, and [`CloudRow::needs_update`]
    /// says so rather than the row pretending to be current.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the write fails.
    pub fn upsert_cloud_files(
        &self,
        folder_id: &str,
        files: &[crate::drive::CloudFile],
    ) -> Result<usize, DocError> {
        let mut conn = self.lock()?;
        let transaction = conn
            .transaction()
            .map_err(|err| DocError::Recent(err.to_string()))?;
        let mut written = 0_usize;
        // Rows without a copy are the listing's to own: they are dropped and
        // written again below, so a file that left the folder leaves the library.
        transaction
            .execute(
                "DELETE FROM cloud_files WHERE folder_id = ?1 AND local_path IS NULL",
                params![folder_id],
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        {
            let mut statement = transaction
                .prepare(
                    "INSERT INTO cloud_files (folder_id, file_id, name, mime_type, size, modified, is_pdf)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(folder_id, file_id) DO UPDATE SET
                         name      = excluded.name,
                         mime_type = excluded.mime_type,
                         size      = excluded.size,
                         modified  = excluded.modified,
                         is_pdf    = excluded.is_pdf",
                )
                .map_err(|err| DocError::Recent(err.to_string()))?;
            for file in files {
                let size = file.size.and_then(|size| i64::try_from(size).ok());
                statement
                    .execute(params![
                        folder_id,
                        file.id.as_str(),
                        file.name.as_str(),
                        file.mime_type.as_deref(),
                        size,
                        file.modified.as_deref(),
                        i64::from(file.is_pdf),
                    ])
                    .map_err(|err| DocError::Recent(err.to_string()))?;
                written += 1;
            }
        }
        transaction
            .commit()
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(written)
    }

    /// Records that one row's file is now on disk, at the version the listing has now.
    ///
    /// The copy's version is taken from the row's own `modified` in the same statement,
    /// so a fetch that happened after a refresh records the version it fetched. That is
    /// what clears a stale row: the copy and the folder agree again.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the write fails.
    pub fn set_cloud_local(
        &self,
        folder_id: &str,
        file_id: &str,
        path: &Path,
        now: i64,
    ) -> Result<(), DocError> {
        self.lock()?
            .execute(
                "UPDATE cloud_files SET local_path = ?3, fetched_at = ?4,
                     synced_modified = (SELECT modified FROM cloud_files
                                        WHERE folder_id = ?1 AND file_id = ?2)
                 WHERE folder_id = ?1 AND file_id = ?2",
                params![folder_id, file_id, path.to_string_lossy(), now],
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(())
    }

    /// Forgets one row's downloaded copy, leaving the row in the cloud.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the write fails.
    pub fn clear_cloud_local(&self, folder_id: &str, file_id: &str) -> Result<bool, DocError> {
        let changed = self
            .lock()?
            .execute(
                "UPDATE cloud_files SET local_path = NULL, fetched_at = NULL, synced_modified = NULL
                 WHERE folder_id = ?1 AND file_id = ?2",
                params![folder_id, file_id],
            )
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(changed > 0)
    }

    /// Drops every row kept for one Drive folder.
    ///
    /// # Errors
    ///
    /// Returns [`DocError::Recent`] if the delete fails.
    pub fn clear_cloud_folder(&self, folder_id: &str) -> Result<usize, DocError> {
        let removed = self
            .lock()?
            .execute("DELETE FROM cloud_files WHERE folder_id = ?1", params![folder_id])
            .map_err(|err| DocError::Recent(err.to_string()))?;
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

    // ---- real handout plumbing ------------------------------------------------

    fn handout_path() -> Option<PathBuf> {
        match env::var_os("PDF_TEXT_TEST_FILE") {
            Some(path) if !path.is_empty() => Some(PathBuf::from(path)),
            _ => {
                eprintln!("skipping: PDF_TEXT_TEST_FILE is unset");
                None
            }
        }
    }

    fn open_handout() -> Result<Option<Document>, Box<dyn std::error::Error>> {
        let Some(path) = handout_path() else {
            return Ok(None);
        };
        Ok(Some(Document::open(&path)?))
    }

    fn png_size(bytes: &[u8]) -> Result<(u32, u32), String> {
        if bytes.len() < 24 {
            return Err(format!("only {} bytes, too short for a PNG", bytes.len()));
        }
        if !bytes.starts_with(&PNG_SIGNATURE) {
            return Err("missing PNG signature".to_owned());
        }
        if &bytes[12..16] != b"IHDR" {
            return Err("first chunk is not IHDR".to_owned());
        }
        let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        Ok((width, height))
    }

    // ---- thumbnails -----------------------------------------------------------

    #[test]
    fn thumbnail_is_a_png_smaller_than_the_full_width_render() -> TestResult {
        let Some(doc) = open_handout()? else {
            return Ok(());
        };

        let thumbnail = render_thumbnail(&doc, 0, 120)?;
        let (width, height) = png_size(&thumbnail)?;
        assert_eq!(width, 120);
        assert!(height > 0);

        let full = doc.render_page(0, 1200)?;
        let full_png = encode_png(&full.rgba, full.width_px, full.height_px)?;
        assert!(
            thumbnail.len() < full_png.len(),
            "thumbnail is {} bytes, full render is {} bytes",
            thumbnail.len(),
            full_png.len()
        );

        if doc.page_count() > 1 {
            let next = render_thumbnail(&doc, 1, 120)?;
            assert!(next.starts_with(&PNG_SIGNATURE));
            assert_ne!(
                thumbnail, next,
                "page 0 and page 1 produced identical thumbnails"
            );
        }
        Ok(())
    }

    #[test]
    fn thumbnail_clamps_width_and_rejects_zero() -> TestResult {
        let Some(doc) = open_handout()? else {
            return Ok(());
        };

        assert!(matches!(
            render_thumbnail(&doc, 0, 0),
            Err(DocError::ThumbnailWidthZero)
        ));

        let narrow = render_thumbnail(&doc, 0, 1)?;
        assert_eq!(png_size(&narrow)?.0, THUMBNAIL_MIN_WIDTH_PX);

        let wide = render_thumbnail(&doc, 0, 10_000)?;
        assert_eq!(png_size(&wide)?.0, THUMBNAIL_MAX_WIDTH_PX);

        let past_the_end = doc.page_count();
        assert!(matches!(
            render_thumbnail(&doc, past_the_end, 120),
            Err(DocError::PageOutOfRange(page)) if page == past_the_end
        ));
        Ok(())
    }

    // ---- recent files ---------------------------------------------------------

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Result<Self, std::io::Error> {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!(
                "rustynotes_doc_test_{}_{label}_{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&path)?;
            Ok(Self { path })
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

    fn recent(path: &str, last_page: usize, last_opened: i64) -> RecentFile {
        RecentFile {
            path: path.to_owned(),
            display_name: display_name_for(Path::new(path)),
            page_count: 40,
            last_page,
            last_opened,
            folder: None,
            folder_id: None,
            removed: false,
            added_at: None,
        }
    }

    /// A row as a folder sweep writes it: found in the folder, never opened.
    fn imported(path: &str, added_at: i64) -> RecentFile {
        RecentFile {
            path: path.to_owned(),
            display_name: display_name_for(Path::new(path)),
            page_count: 12,
            last_page: 0,
            last_opened: 0,
            folder: None,
            folder_id: None,
            removed: false,
            added_at: Some(added_at),
        }
    }

    #[test]
    fn recent_store_round_trip_dedupes_and_orders_newest_first() -> TestResult {
        let dir = TestDir::new("round_trip")?;
        let store = RecentStore::open(&dir.db_path())?;

        assert!(store.list(10)?.is_empty());

        store.add_or_update(&recent("/lectures/a.pdf", 3, 100))?;
        store.add_or_update(&recent("/lectures/b.pdf", 5, 200))?;

        let listed = store.list(10)?;
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].path, "/lectures/b.pdf");
        assert_eq!(listed[0].display_name, "b.pdf");
        assert_eq!(listed[0].page_count, 40);
        assert_eq!(listed[0].last_page, 5);
        assert_eq!(listed[0].last_opened, 200);
        assert_eq!(listed[1].path, "/lectures/a.pdf");

        // Same path again: updated in place, not duplicated, and it moves to the front.
        store.add_or_update(&recent("/lectures/a.pdf", 12, 300))?;
        let listed = store.list(10)?;
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].path, "/lectures/a.pdf");
        assert_eq!(listed[0].last_page, 12);
        assert_eq!(listed[0].last_opened, 300);
        assert_eq!(listed[1].path, "/lectures/b.pdf");
        Ok(())
    }

    #[test]
    fn recent_store_limit_remove_and_clear() -> TestResult {
        let dir = TestDir::new("limit_remove_clear")?;
        let store = RecentStore::open(&dir.db_path())?;

        for (index, path) in ["/a.pdf", "/b.pdf", "/c.pdf"].iter().enumerate() {
            let opened = 100 + i64::try_from(index)? * 10;
            store.add_or_update(&recent(path, index, opened))?;
        }

        let listed = store.list(2)?;
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].path, "/c.pdf");
        assert_eq!(listed[1].path, "/b.pdf");
        assert!(store.list(0)?.is_empty());

        assert!(store.remove("/b.pdf")?);
        assert!(!store.remove("/b.pdf")?, "second remove reported a delete");
        assert_eq!(store.list(10)?.len(), 2);

        store.clear()?;
        assert!(store.list(10)?.is_empty());
        Ok(())
    }

    #[test]
    fn an_imported_handout_sorts_above_older_opened_files() -> TestResult {
        let dir = TestDir::new("imported_order")?;
        let store = RecentStore::open(&dir.db_path())?;
        store.add_or_update(&recent("/lectures/old.pdf", 3, 1_700_000_000))?;
        assert!(store.insert_if_absent(&imported("/lectures/new.pdf", 1_700_000_500))?);

        let listed = store.list(10)?;
        assert_eq!(listed[0].display_name, "new.pdf", "the newer arrival comes first");
        assert_eq!(listed[0].last_opened, 0, "it is in the library, not opened");
        assert_eq!(listed[0].added_at, Some(1_700_000_500));
        assert_eq!(listed[1].display_name, "old.pdf");
        Ok(())
    }

    #[test]
    fn insert_if_absent_never_rewrites_a_row_he_opened() -> TestResult {
        let dir = TestDir::new("insert_absent")?;
        let store = RecentStore::open(&dir.db_path())?;
        store.add_or_update(&recent("/lectures/a.pdf", 7, 1_700_000_900))?;

        assert!(!store.insert_if_absent(&imported("/lectures/a.pdf", 1_700_000_100))?);

        let row = store.get("/lectures/a.pdf")?.expect("row");
        assert_eq!(row.last_page, 7);
        assert_eq!(row.last_opened, 1_700_000_900);
        assert_eq!(row.added_at, None, "a file he opened was never added by a sweep");
        Ok(())
    }

    #[test]
    fn the_library_folder_is_stored_and_cleared() -> TestResult {
        let dir = TestDir::new("folder_setting")?;
        let store = RecentStore::open(&dir.db_path())?;

        assert_eq!(store.library_folder()?, None, "no folder until he picks one");
        store.set_library_folder(Path::new("/handouts"))?;
        assert_eq!(store.library_folder()?, Some(PathBuf::from("/handouts")));

        // Reopening the database keeps it: the setting lives in the library file.
        drop(store);
        let reopened = RecentStore::open(&dir.db_path())?;
        assert_eq!(reopened.library_folder()?, Some(PathBuf::from("/handouts")));
        reopened.clear_library_folder()?;
        assert_eq!(reopened.library_folder()?, None);
        Ok(())
    }

    #[test]
    fn recent_store_keeps_data_when_reopened() -> TestResult {
        let dir = TestDir::new("reopen")?;
        let db_path = dir.db_path();

        {
            let store = RecentStore::open(&db_path)?;
            store.add_or_update(&recent("/lectures/a.pdf", 7, 1_000))?;
            store.add_or_update(&recent("/lectures/b.pdf", 9, 2_000))?;
        }

        let reopened = RecentStore::open(&db_path)?;
        let listed = reopened.list(10)?;
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].path, "/lectures/b.pdf");
        assert_eq!(listed[0].last_page, 9);
        assert_eq!(listed[0].last_opened, 2_000);
        assert_eq!(listed[1].path, "/lectures/a.pdf");
        assert_eq!(listed[1].last_page, 7);
        Ok(())
    }

    #[test]
    fn display_name_falls_back_to_the_whole_path() {
        assert_eq!(
            display_name_for(Path::new("/lectures/محاضرة 3.pdf")),
            "محاضرة 3.pdf"
        );
        assert_eq!(display_name_for(Path::new("")), "");
    }
    // ---- folder tree ----------------------------------------------------------

    /// A library as v0.1.14 left it: a flat `folders` table keyed by name, files
    /// pointing at a folder by name.
    fn legacy_library(path: &Path) -> TestResult {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE recent_files (
                 path         TEXT PRIMARY KEY NOT NULL,
                 display_name TEXT NOT NULL,
                 page_count   INTEGER NOT NULL,
                 last_page    INTEGER NOT NULL,
                 last_opened  INTEGER NOT NULL,
                 folder       TEXT
             );
             CREATE TABLE folders (
                 name       TEXT PRIMARY KEY NOT NULL,
                 created_at INTEGER NOT NULL
             );
             INSERT INTO folders (name, created_at) VALUES ('Cardio', 100), ('Colorectal', 50);
             INSERT INTO recent_files (path, display_name, page_count, last_page, last_opened, folder)
             VALUES ('/l/a.pdf', 'a.pdf', 4, 1, 1700000000, 'Cardio'),
                    ('/l/b.pdf', 'b.pdf', 5, 0, 1700000100, 'Orphan'),
                    ('/l/c.pdf', 'c.pdf', 6, 0, 1700000200, NULL);",
        )?;
        Ok(())
    }

    #[test]
    fn a_legacy_library_migrates_into_a_tree_without_losing_a_row() -> TestResult {
        let dir = TestDir::new("migrate_tree")?;
        legacy_library(&dir.db_path())?;

        let store = RecentStore::open(&dir.db_path())?;
        let tree = store.folder_tree()?;
        let mut names: Vec<String> = tree.iter().map(|node| node.name.clone()).collect();
        names.sort();
        assert_eq!(
            names,
            vec!["Cardio".to_owned(), "Colorectal".to_owned(), "Orphan".to_owned()],
            "every folder kept, and the name a file used became a folder"
        );
        for node in &tree {
            assert!(node.parent_id.is_none(), "the old library was flat");
        }
        let mut positions: Vec<i64> = tree.iter().map(|node| node.position).collect();
        positions.sort();
        assert_eq!(positions, vec![0, 1, 2], "places are rewritten without a gap");

        let files = store.list(10)?;
        assert_eq!(files.len(), 3, "no file lost");
        let cardio = tree.iter().find(|node| node.name == "Cardio").expect("cardio");
        let orphan = tree.iter().find(|node| node.name == "Orphan").expect("orphan");
        let a = files.iter().find(|row| row.display_name == "a.pdf").expect("a");
        let b = files.iter().find(|row| row.display_name == "b.pdf").expect("b");
        let c = files.iter().find(|row| row.display_name == "c.pdf").expect("c");
        assert_eq!(a.folder_id, Some(cardio.id));
        assert_eq!(a.folder.as_deref(), Some("Cardio"), "the old name still reads back");
        assert_eq!(b.folder_id, Some(orphan.id), "an orphaned filing is kept");
        assert_eq!(c.folder_id, None);
        assert_eq!(c.folder, None);
        Ok(())
    }

    #[test]
    fn a_migrated_library_migrates_only_once() -> TestResult {
        let dir = TestDir::new("migrate_twice")?;
        legacy_library(&dir.db_path())?;
        let first = RecentStore::open(&dir.db_path())?;
        let before = first.folder_tree()?;
        drop(first);

        let second = RecentStore::open(&dir.db_path())?;
        let after = second.folder_tree()?;
        assert_eq!(before, after, "reopening changes nothing");
        assert_eq!(second.list(10)?.len(), 3);
        Ok(())
    }

    #[test]
    fn the_tree_nests_orders_and_counts() -> TestResult {
        let dir = TestDir::new("tree")?;
        let store = RecentStore::open(&dir.db_path())?;
        let cardio = store.create_folder_in(None, "Cardio", 10)?;
        let week = store.create_folder_in(Some(cardio), "Week 1", 11)?;
        let colorectal = store.create_folder_in(None, "Colorectal", 12)?;
        for (path, folder) in [
            ("/l/a.pdf", Some(week)),
            ("/l/b.pdf", Some(week)),
            ("/l/c.pdf", Some(colorectal)),
            ("/l/d.pdf", None),
        ] {
            store.insert_if_absent(&RecentFile {
                path: path.to_owned(),
                display_name: display_name_for(Path::new(path)),
                page_count: 1,
                last_page: 0,
                last_opened: 0,
                folder: None,
                folder_id: folder,
                removed: false,
                added_at: Some(5),
            })?;
        }

        let tree = store.folder_tree()?;
        let order: Vec<&str> = tree.iter().map(|node| node.name.as_str()).collect();
        assert_eq!(order, vec!["Cardio", "Week 1", "Colorectal"], "depth first, siblings in order");

        let cardio_node = &tree[0];
        assert_eq!(cardio_node.file_count, 0, "no file sits in Cardio itself");
        assert_eq!(cardio_node.deep_count, 2, "both files under Week 1 count for it");
        assert_eq!(tree[1].file_count, 2);
        assert_eq!(tree[1].deep_count, 2);
        assert_eq!(tree[1].parent_id, Some(cardio));
        assert_eq!(tree[2].file_count, 1);
        assert_eq!(tree[2].deep_count, 1);
        Ok(())
    }

    #[test]
    fn folder_names_are_unique_among_siblings_only() -> TestResult {
        let dir = TestDir::new("names")?;
        let store = RecentStore::open(&dir.db_path())?;
        let cardio = store.create_folder_in(None, "Cardio", 1)?;
        let colorectal = store.create_folder_in(None, "Colorectal", 2)?;

        assert!(store.create_folder_in(None, "Cardio", 3).is_err(), "same level, same name");
        assert!(store.create_folder_in(None, "  cardio  ", 3).is_err(), "ignoring case and spaces");
        assert!(store.create_folder_in(None, "   ", 3).is_err(), "a blank name");

        store.create_folder_in(Some(cardio), "Week 1", 4)?;
        store.create_folder_in(Some(colorectal), "Week 1", 5)?;
        let tree = store.folder_tree()?;
        assert_eq!(
            tree.iter().filter(|node| node.name == "Week 1").count(),
            2,
            "the same name is fine under different parents"
        );
        Ok(())
    }

    #[test]
    fn a_folder_cannot_move_inside_itself() -> TestResult {
        let dir = TestDir::new("cycle")?;
        let store = RecentStore::open(&dir.db_path())?;
        let outer = store.create_folder_in(None, "Cardio", 1)?;
        let inner = store.create_folder_in(Some(outer), "Week 1", 2)?;
        let deep = store.create_folder_in(Some(inner), "Lecture 1", 3)?;

        assert!(store.move_folder(outer, Some(outer), None).is_err(), "into itself");
        assert!(store.move_folder(outer, Some(inner), None).is_err(), "into its child");
        assert!(store.move_folder(outer, Some(deep), None).is_err(), "into its grandchild");

        let tree = store.folder_tree()?;
        assert_eq!(tree.len(), 3, "a refused move changes nothing");
        assert!(store.move_folder(deep, None, None).is_ok(), "out to the top level");
        let tree = store.folder_tree()?;
        let moved = tree.iter().find(|node| node.id == deep).expect("deep");
        assert_eq!(moved.parent_id, None);
        Ok(())
    }

    #[test]
    fn deleting_a_folder_keeps_its_files_and_moves_its_children_up() -> TestResult {
        let dir = TestDir::new("delete_tree")?;
        let store = RecentStore::open(&dir.db_path())?;
        let outer = store.create_folder_in(None, "Cardio", 1)?;
        let inner = store.create_folder_in(Some(outer), "Week 1", 2)?;
        store.insert_if_absent(&RecentFile {
            path: "/l/a.pdf".to_owned(),
            display_name: "a.pdf".to_owned(),
            page_count: 3,
            last_page: 0,
            last_opened: 0,
            folder: None,
            folder_id: Some(outer),
            removed: false,
            added_at: Some(1),
        })?;

        assert!(store.delete_folder_by_id(outer)?);
        let tree = store.folder_tree()?;
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].id, inner);
        assert_eq!(tree[0].parent_id, None, "the child moved up to where its parent was");

        let files = store.list(10)?;
        assert_eq!(files.len(), 1, "the file is still in the library");
        assert_eq!(files[0].folder_id, None, "and it is unfiled, not deleted");
        assert!(!store.delete_folder_by_id(outer)?, "deleting it twice reports nothing done");
        Ok(())
    }

    #[test]
    fn a_folder_keeps_its_look_and_its_mark() -> TestResult {
        let dir = TestDir::new("look")?;
        let store = RecentStore::open(&dir.db_path())?;
        let folder = store.create_folder_in(None, "Cardio", 1)?;

        store.set_folder_style(folder, Some("amber"), Some("star"))?;
        store.set_folder_favourite(folder, true)?;
        let node = store.folder_tree()?.into_iter().next().expect("node");
        assert_eq!(node.colour.as_deref(), Some("amber"));
        assert_eq!(node.shape.as_deref(), Some("star"));
        assert!(node.favourite);

        store.set_folder_style(folder, Some(""), None)?;
        let node = store.folder_tree()?.into_iter().next().expect("node");
        assert_eq!(node.colour, None, "an empty colour clears it");
        assert_eq!(node.shape.as_deref(), Some("star"), "the shape was left alone");

        store.set_folder_favourite(folder, false)?;
        assert!(!store.folder_tree()?.into_iter().next().expect("node").favourite);
        Ok(())
    }

    #[test]
    fn folders_can_be_reordered() -> TestResult {
        let dir = TestDir::new("reorder")?;
        let store = RecentStore::open(&dir.db_path())?;
        let a = store.create_folder_in(None, "A", 1)?;
        let b = store.create_folder_in(None, "B", 2)?;
        let c = store.create_folder_in(None, "C", 3)?;

        store.set_folder_position(c, 0)?;
        let names: Vec<String> = store
            .folder_tree()?
            .into_iter()
            .map(|node| node.name)
            .collect();
        assert_eq!(names, vec!["C", "A", "B"]);

        store.set_folder_position(a, 99)?;
        let names: Vec<String> = store
            .folder_tree()?
            .into_iter()
            .map(|node| node.name)
            .collect();
        assert_eq!(names, vec!["C", "B", "A"], "a place past the end lands last");

        let places: Vec<i64> = store.folder_tree()?.iter().map(|node| node.position).collect();
        assert_eq!(places, vec![0, 1, 2]);
        assert!(store.set_folder_position(b, 0).is_ok());
        Ok(())
    }

    #[test]
    fn filing_a_handout_changes_only_the_library() -> TestResult {
        let dir = TestDir::new("filing")?;
        let handout = dir.path.join("handout.pdf");
        fs::write(&handout, b"%PDF-1.4\nunchanged\n")?;
        let before = fs::read(&handout)?;

        let store = RecentStore::open(&dir.db_path())?;
        let folder = store.create_folder_in(None, "Cardio", 1)?;
        store.insert_if_absent(&RecentFile {
            path: handout.to_string_lossy().into_owned(),
            display_name: "handout.pdf".to_owned(),
            page_count: 1,
            last_page: 0,
            last_opened: 0,
            folder: None,
            folder_id: None,
            removed: false,
            added_at: Some(1),
        })?;

        assert!(store.set_file_folder_id(&handout.to_string_lossy(), Some(folder))?);
        let row = store.get(&handout.to_string_lossy())?.expect("row");
        assert_eq!(row.folder_id, Some(folder));
        assert_eq!(row.folder.as_deref(), Some("Cardio"));
        assert_eq!(fs::read(&handout)?, before, "filing never writes to the handout");
        assert_eq!(fs::metadata(&handout)?.len(), before.len() as u64);

        assert!(store.set_file_folder_id(&handout.to_string_lossy(), None)?);
        assert_eq!(store.get(&handout.to_string_lossy())?.expect("row").folder_id, None);
        assert!(
            store.set_file_folder_id(&handout.to_string_lossy(), Some(9_999)).is_err(),
            "filing into a folder that is not there is refused"
        );
        Ok(())
    }

    #[test]
    fn the_old_name_based_calls_still_work() -> TestResult {
        let dir = TestDir::new("legacy_api")?;
        let store = RecentStore::open(&dir.db_path())?;
        store.create_folder("Cardio", 1)?;
        store.create_folder("Cardio", 2)?; // a repeat is not an error
        assert_eq!(store.folders()?, vec!["Cardio".to_owned()]);

        store.rename_folder("Cardio", "Heart")?;
        assert_eq!(store.folders()?, vec!["Heart".to_owned()]);

        store.insert_if_absent(&recent("/l/a.pdf", 0, 5))?;
        assert!(store.set_file_folder("/l/a.pdf", Some("Heart"))?);
        assert_eq!(
            store.get("/l/a.pdf")?.expect("row").folder.as_deref(),
            Some("Heart")
        );

        assert!(store.delete_folder("Heart")?);
        assert!(store.folders()?.is_empty());
        assert_eq!(store.get("/l/a.pdf")?.expect("row").folder_id, None);
        Ok(())
    }

    // ---- removing a file from the listing -------------------------------------

    fn handout_row(path: &str, folder: Option<i64>) -> RecentFile {
        RecentFile {
            path: path.to_owned(),
            display_name: display_name_for(Path::new(path)),
            page_count: 3,
            last_page: 0,
            last_opened: 0,
            folder: None,
            folder_id: folder,
            removed: false,
            added_at: Some(10),
        }
    }

    #[test]
    fn removing_a_file_hides_it_and_touches_nothing() -> TestResult {
        let dir = TestDir::new("remove")?;
        let handout = dir.path.join("Lecture.pdf");
        fs::write(&handout, b"%PDF-1.4\nleave me alone\n")?;
        let before = fs::read(&handout)?;
        let opened_before = fs::metadata(&handout)?.modified()?;
        let key = handout.to_string_lossy().into_owned();

        let store = RecentStore::open(&dir.db_path())?;
        store.insert_if_absent(&handout_row(&key, None))?;
        assert_eq!(store.list(10)?.len(), 1);

        assert!(store.set_file_removed(&key, true)?);
        assert!(store.list(10)?.is_empty(), "it is out of the listing");
        assert_eq!(store.list_removed(10)?.len(), 1, "but it is still recorded");
        assert!(store.get(&key)?.is_some(), "the row is still there");
        assert!(store.get(&key)?.expect("row").removed);

        assert_eq!(fs::read(&handout)?, before, "the file was not written to");
        assert_eq!(fs::metadata(&handout)?.modified()?, opened_before, "and not touched");
        assert!(handout.exists(), "and not removed or renamed");
        Ok(())
    }

    #[test]
    fn a_removed_file_can_be_put_back() -> TestResult {
        let dir = TestDir::new("restore")?;
        let store = RecentStore::open(&dir.db_path())?;
        store.insert_if_absent(&handout_row("/l/a.pdf", None))?;

        store.set_file_removed("/l/a.pdf", true)?;
        assert!(store.list(10)?.is_empty());

        assert!(store.set_file_removed("/l/a.pdf", false)?);
        let listed = store.list(10)?;
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].removed);
        assert!(store.list_removed(10)?.is_empty());

        assert!(
            !store.set_file_removed("/l/never-seen.pdf", true)?,
            "a file the library does not know is not silently invented"
        );
        Ok(())
    }

    #[test]
    fn removed_files_do_not_count_in_a_folder() -> TestResult {
        let dir = TestDir::new("removed_counts")?;
        let store = RecentStore::open(&dir.db_path())?;
        let folder = store.create_folder_in(None, "Cardio", 1)?;
        store.insert_if_absent(&handout_row("/l/a.pdf", Some(folder)))?;
        store.insert_if_absent(&handout_row("/l/b.pdf", Some(folder)))?;

        assert_eq!(store.folder_tree()?[0].file_count, 2);
        store.set_file_removed("/l/a.pdf", true)?;
        let node = store.folder_tree()?.into_iter().next().expect("node");
        assert_eq!(node.file_count, 1, "a removed file is not counted");
        assert_eq!(node.deep_count, 1);
        Ok(())
    }

    #[test]
    fn opening_a_removed_file_does_not_silently_put_it_back() -> TestResult {
        let dir = TestDir::new("removed_open")?;
        let store = RecentStore::open(&dir.db_path())?;
        store.insert_if_absent(&handout_row("/l/a.pdf", None))?;
        store.set_file_removed("/l/a.pdf", true)?;

        // Opening a file records it again; that must not undo his choice.
        let mut row = store.get("/l/a.pdf")?.expect("row");
        row.last_opened = 1_700_000_500;
        store.add_or_update(&row)?;

        assert!(store.list(10)?.is_empty(), "still removed");
        assert_eq!(store.get("/l/a.pdf")?.expect("row").last_opened, 1_700_000_500);
        Ok(())
    }

    #[test]
    fn a_folder_sweep_never_brings_a_removed_file_back() -> TestResult {
        let dir = TestDir::new("removed_sweep")?;
        let folder = dir.path.join("handouts");
        fs::create_dir_all(&folder)?;
        let handout = folder.join("Lecture.pdf");
        fs::write(&handout, b"%PDF-1.4\n")?;

        let store = RecentStore::open(&dir.db_path())?;
        let key = handout.to_string_lossy().into_owned();
        store.insert_if_absent(&handout_row(&key, None))?;
        store.set_file_removed(&key, true)?;

        let mut asked_for_pages = 0;
        let report = crate::scan::scan_folder(&folder, &store, 1_700_000_000, |_| {
            asked_for_pages += 1;
            Some(3)
        })?;

        assert_eq!(report.imported, 0, "a sweep must not re-import it");
        assert_eq!(asked_for_pages, 0, "and must not even read it again");
        assert!(store.list(10)?.is_empty(), "it stays out of the listing");
        assert_eq!(store.list_removed(10)?.len(), 1, "and stays in the removed list");
        assert!(handout.exists());
        Ok(())
    }

    #[test]
    fn restoring_a_file_puts_it_back_in_its_folder() -> TestResult {
        let dir = TestDir::new("restore_folder")?;
        let store = RecentStore::open(&dir.db_path())?;
        let cardio = store.create_folder_in(None, "Cardio", 1)?;
        let week = store.create_folder_in(Some(cardio), "Week 1", 2)?;
        store.insert_if_absent(&handout_row("/l/a.pdf", Some(week)))?;

        let counts = |store: &RecentStore| -> Result<(usize, usize, usize), Box<dyn std::error::Error>> {
            let tree = store.folder_tree()?;
            let week = tree.iter().find(|node| node.name == "Week 1").expect("week");
            let cardio = tree.iter().find(|node| node.name == "Cardio").expect("cardio");
            Ok((week.file_count, week.deep_count, cardio.deep_count))
        };

        assert_eq!(counts(&store)?, (1, 1, 1));

        store.set_file_removed("/l/a.pdf", true)?;
        assert_eq!(counts(&store)?, (0, 0, 0), "removing takes it out of the counts");
        let hidden = store.list_removed(10)?;
        assert_eq!(hidden.len(), 1);
        assert_eq!(
            hidden[0].folder.as_deref(),
            Some("Week 1"),
            "the removed list still says which folder it belongs to"
        );
        assert_eq!(hidden[0].folder_id, Some(week), "and the filing was never lost");

        store.set_file_removed("/l/a.pdf", false)?;
        assert_eq!(counts(&store)?, (1, 1, 1), "restoring brings the counts back");
        let listed = store.list(10)?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].folder_id, Some(week), "it is back in its own folder");
        assert_eq!(listed[0].folder.as_deref(), Some("Week 1"));
        Ok(())
    }

    #[test]
    fn restoring_after_the_folder_is_gone_leaves_it_unfiled() -> TestResult {
        let dir = TestDir::new("restore_orphan")?;
        let store = RecentStore::open(&dir.db_path())?;
        let folder = store.create_folder_in(None, "Cardio", 1)?;
        store.insert_if_absent(&handout_row("/l/a.pdf", Some(folder)))?;
        store.set_file_removed("/l/a.pdf", true)?;

        store.delete_folder_by_id(folder)?;
        store.set_file_removed("/l/a.pdf", false)?;

        let listed = store.list(10)?;
        assert_eq!(listed.len(), 1, "it comes back");
        assert_eq!(listed[0].folder_id, None, "unfiled, because its folder is gone");
        Ok(())
    }

}

#[cfg(test)]
mod cloud_tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::drive::CloudFile;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn store() -> Result<(RecentStore, PathBuf), Box<dyn std::error::Error>> {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("rn-cloud-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("library.sqlite");
        Ok((RecentStore::open(&path)?, dir))
    }

    fn cloud_file(id: &str, name: &str) -> CloudFile {
        CloudFile {
            id: id.to_owned(),
            name: name.to_owned(),
            mime_type: Some("application/pdf".to_owned()),
            size: Some(4096),
            modified: Some("2026-12-20T10:00:00Z".to_owned()),
            is_pdf: crate::scan::is_pdf(name),
        }
    }

    #[test]
    fn a_listing_is_kept_with_its_fields() -> TestResult {
        let (store, dir) = store()?;
        let written = store.upsert_cloud_files(
            "folder",
            &[cloud_file("a", "Local Cardiac Examination v1.pdf")],
        )?;
        assert_eq!(written, 1);
        let rows = store.cloud_files("folder")?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Local Cardiac Examination v1.pdf");
        assert_eq!(rows[0].size, Some(4096));
        assert_eq!(rows[0].mime_type.as_deref(), Some("application/pdf"));
        assert!(rows[0].is_pdf);
        assert!(!rows[0].is_downloaded(), "nothing has been fetched yet");
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn a_second_listing_keeps_the_copy_a_row_already_has() -> TestResult {
        let (store, dir) = store()?;
        store.upsert_cloud_files("folder", &[cloud_file("a", "one.pdf")])?;
        store.set_cloud_local("folder", "a", &dir.join("a.pdf"), 100)?;
        store.upsert_cloud_files("folder", &[cloud_file("a", "one renamed.pdf")])?;
        let rows = store.cloud_files("folder")?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "one renamed.pdf");
        assert_eq!(rows[0].local_path.as_deref(), Some(dir.join("a.pdf").to_string_lossy().as_ref()));
        assert_eq!(rows[0].fetched_at, Some(100));
        store.clear_cloud_local("folder", "a")?;
        assert!(!store.cloud_files("folder")?[0].is_downloaded());
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn a_copy_the_folder_has_replaced_is_marked_for_an_update() -> TestResult {
        let (store, dir) = store()?;
        let copy = dir.join("a.pdf");
        store.upsert_cloud_files("folder", &[cloud_file("a", "one.pdf")])?;
        store.set_cloud_local("folder", "a", &copy, 1_797_760_900)?;

        let rows = store.cloud_files("folder")?;
        assert_eq!(rows[0].synced_modified.as_deref(), Some("2026-12-20T10:00:00Z"));
        assert!(rows[0].is_downloaded());
        assert!(!rows[0].needs_update(), "the copy is the version the folder has");

        // The handout changes in Drive. A refresh updates the row and leaves the copy.
        let mut replaced = cloud_file("a", "one.pdf");
        replaced.modified = Some("2026-12-21T08:00:00.000Z".to_owned());
        store.upsert_cloud_files("folder", &[replaced])?;

        let rows = store.cloud_files("folder")?;
        assert_eq!(
            rows[0].local_path.as_deref(),
            Some(copy.to_string_lossy().as_ref()),
            "the old copy is kept, not deleted"
        );
        assert_eq!(rows[0].fetched_at, Some(1_797_760_900), "the copy's own record is untouched");
        assert!(rows[0].needs_update(), "the copy is older than the folder's version");

        // Taking the new version makes the row current again.
        store.set_cloud_local("folder", "a", &copy, 1_797_900_000)?;
        let rows = store.cloud_files("folder")?;
        assert_eq!(rows[0].synced_modified.as_deref(), Some("2026-12-21T08:00:00.000Z"));
        assert!(!rows[0].needs_update());
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn a_copy_taken_before_its_version_was_recorded_uses_the_moment_it_was_written() -> TestResult {
        let (store, dir) = store()?;
        let mut listed = cloud_file("a", "one.pdf");
        listed.modified = Some("2026-12-21T08:00:00Z".to_owned());
        store.upsert_cloud_files("folder", &[listed])?;
        // 2026-12-20T10:00:00Z, an hour before the folder's version.
        store.set_cloud_local("folder", "a", &dir.join("a.pdf"), 1_797_760_800)?;
        // A row written before this column existed has no copy version of its own.
        store
            .lock()?
            .execute("UPDATE cloud_files SET synced_modified = NULL", [])?;
        assert!(
            store.cloud_files("folder")?[0].needs_update(),
            "a copy written before the folder's version is a copy of an older handout"
        );

        // A copy written after the folder's version is that version.
        store.set_cloud_local("folder", "a", &dir.join("a.pdf"), 1_797_900_000)?;
        store
            .lock()?
            .execute("UPDATE cloud_files SET synced_modified = NULL", [])?;
        assert!(!store.cloud_files("folder")?[0].needs_update());
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn a_row_with_no_copy_is_never_stale() -> TestResult {
        let (store, dir) = store()?;
        store.upsert_cloud_files("folder", &[cloud_file("a", "one.pdf")])?;
        let rows = store.cloud_files("folder")?;
        assert!(!rows[0].is_downloaded());
        assert!(!rows[0].is_stale());
        assert!(!rows[0].needs_update());

        // A row whose copy has no remote version to compare with is not claimed stale
        // either: nothing says the file changed.
        let mut undated = cloud_file("b", "two.pdf");
        undated.modified = None;
        store.upsert_cloud_files("folder", &[undated])?;
        store.set_cloud_local("folder", "b", &dir.join("b.pdf"), 100)?;
        let rows = store.cloud_files("folder")?;
        let row = rows.iter().find(|row| row.file_id == "b").expect("row b");
        assert!(row.is_downloaded());
        assert!(!row.needs_update());
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn a_file_that_left_the_folder_leaves_unless_it_is_downloaded() -> TestResult {
        let (store, dir) = store()?;
        store.upsert_cloud_files(
            "folder",
            &[cloud_file("a", "one.pdf"), cloud_file("b", "two.pdf")],
        )?;
        store.set_cloud_local("folder", "b", &dir.join("b.pdf"), 7)?;
        // The next listing only has `a`: `b` went, but its copy is still here.
        store.upsert_cloud_files("folder", &[cloud_file("a", "one.pdf")])?;
        let rows = store.cloud_files("folder")?;
        assert_eq!(rows.len(), 2, "the downloaded row stays while its copy does");
        assert!(rows.iter().any(|row| row.file_id == "b" && row.is_downloaded()));
        // A third listing drops the copy, and then the row goes too.
        store.clear_cloud_local("folder", "b")?;
        store.upsert_cloud_files("folder", &[cloud_file("a", "one.pdf")])?;
        assert_eq!(store.cloud_files("folder")?.len(), 1);
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn another_folder_keeps_its_own_rows() -> TestResult {
        let (store, dir) = store()?;
        store.upsert_cloud_files("one", &[cloud_file("a", "one.pdf")])?;
        store.upsert_cloud_files("two", &[cloud_file("b", "two.pdf")])?;
        assert_eq!(store.cloud_files("one")?.len(), 1);
        assert_eq!(store.clear_cloud_folder("one")?, 1);
        assert_eq!(store.cloud_files("one")?.len(), 0);
        assert_eq!(store.cloud_files("two")?.len(), 1);
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn the_folder_and_its_auto_download_setting_survive_a_reopen() -> TestResult {
        let (store, dir) = store()?;
        assert_eq!(store.drive_folder()?, None);
        assert!(!store.drive_auto_download()?, "auto-download starts off");
        store.set_drive_folder("1AbCdEfGhIjKlMnOp")?;
        store.set_drive_auto_download(true)?;
        let reopened = RecentStore::open(&dir.join("library.sqlite"))?;
        assert_eq!(reopened.drive_folder()?.as_deref(), Some("1AbCdEfGhIjKlMnOp"));
        assert!(reopened.drive_auto_download()?);
        reopened.clear_drive_folder()?;
        assert_eq!(reopened.drive_folder()?, None);
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }
}
