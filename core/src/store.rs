//! SQLite sidecar store for PDF notes and page marks, with versioned migrations and hash
//! checks.
//!
//! Notes and marks share one database and one `file_hash`, so a PDF's notes and its ink,
//! text boxes, cover rectangles and placed images always travel together. The ink and
//! text-box tables arrived in schema version 2 and the cover and image tables in version
//! 3; older databases upgrade in place and keep every row.

use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row, Transaction};

use crate::marks::{StrokeKind, 
    color_from_hex, color_to_hex, points_from_json, points_to_json, validate_box_shape,
    validate_image_data, validate_image_shape, validate_rect_shape, validate_stroke_shape,
    ImageMark, InkStroke, MarkId, RectMark, TextBox,
};
use crate::model::{
    validate, Anchor, BBox, FileHash, ModelError, Note, NoteId, NoteKind,
};

const META_FILE_HASH_KEY: &str = "file_hash";

const NOTES_FOR_PAGE_SQL: &str = "\
SELECT id, file_hash, page_index, word_index, line_index,
       bbox_x0, bbox_y0, bbox_x1, bbox_y1,
       word_text, context_before, context_after,
       kind, tag, body, created_at, updated_at
FROM notes
WHERE file_hash = ?1 AND page_index = ?2
ORDER BY created_at ASC, id ASC";

const ALL_NOTES_SQL: &str = "\
SELECT id, file_hash, page_index, word_index, line_index,
       bbox_x0, bbox_y0, bbox_x1, bbox_y1,
       word_text, context_before, context_after,
       kind, tag, body, created_at, updated_at
FROM notes
WHERE file_hash = ?1
ORDER BY page_index ASC, created_at ASC, id ASC";

const GET_NOTE_SQL: &str = "\
SELECT id, file_hash, page_index, word_index, line_index,
       bbox_x0, bbox_y0, bbox_x1, bbox_y1,
       word_text, context_before, context_after,
       kind, tag, body, created_at, updated_at
FROM notes
WHERE id = ?1";

const INSERT_NOTE_SQL: &str = "\
INSERT INTO notes (
    file_hash, page_index, word_index, line_index,
    bbox_x0, bbox_y0, bbox_x1, bbox_y1,
    word_text, context_before, context_after,
    kind, tag, body, created_at, updated_at
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)";

const UPDATE_NOTE_SQL: &str = "\
UPDATE notes
SET file_hash = ?1,
    page_index = ?2,
    word_index = ?3,
    line_index = ?4,
    bbox_x0 = ?5,
    bbox_y0 = ?6,
    bbox_x1 = ?7,
    bbox_y1 = ?8,
    word_text = ?9,
    context_before = ?10,
    context_after = ?11,
    kind = ?12,
    tag = ?13,
    body = ?14,
    created_at = ?15,
    updated_at = ?16
WHERE id = ?17";

const STROKES_FOR_PAGE_SQL: &str = "\
SELECT id, file_hash, page_index, points, color, width, kind, alpha, created_at, updated_at
FROM ink_strokes
WHERE file_hash = ?1 AND page_index = ?2
ORDER BY created_at ASC, id ASC";

const INSERT_STROKE_SQL: &str = "\
INSERT INTO ink_strokes (file_hash, page_index, points, color, width, kind, alpha, created_at, updated_at)
VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)";

const UPDATE_STROKE_SQL: &str = "\
UPDATE ink_strokes
SET page_index = ?1,
    points = ?2,
    color = ?3,
    width = ?4,
    kind = ?5,
    alpha = ?6,
    created_at = ?7,
    updated_at = ?8
WHERE id = ?9";

const BOXES_FOR_PAGE_SQL: &str = "\
SELECT id, file_hash, page_index, bbox_x0, bbox_y0, bbox_x1, bbox_y1,
       text, color, font_size, created_at, updated_at
FROM text_boxes
WHERE file_hash = ?1 AND page_index = ?2
ORDER BY created_at ASC, id ASC";

const INSERT_BOX_SQL: &str = "\
INSERT INTO text_boxes (
    file_hash, page_index, bbox_x0, bbox_y0, bbox_x1, bbox_y1,
    text, color, font_size, created_at, updated_at
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)";

const UPDATE_BOX_SQL: &str = "\
UPDATE text_boxes
SET page_index = ?1,
    bbox_x0 = ?2,
    bbox_y0 = ?3,
    bbox_x1 = ?4,
    bbox_y1 = ?5,
    text = ?6,
    color = ?7,
    font_size = ?8,
    created_at = ?9,
    updated_at = ?10
WHERE id = ?11";

const RECTS_FOR_PAGE_SQL: &str = "\
SELECT id, file_hash, page_index, bbox_x0, bbox_y0, bbox_x1, bbox_y1,
       color, created_at, updated_at
FROM rect_marks
WHERE file_hash = ?1 AND page_index = ?2
ORDER BY created_at ASC, id ASC";

const INSERT_RECT_SQL: &str = "\
INSERT INTO rect_marks (
    file_hash, page_index, bbox_x0, bbox_y0, bbox_x1, bbox_y1,
    color, created_at, updated_at
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)";

const UPDATE_RECT_SQL: &str = "\
UPDATE rect_marks
SET page_index = ?1,
    bbox_x0 = ?2,
    bbox_y0 = ?3,
    bbox_x1 = ?4,
    bbox_y1 = ?5,
    color = ?6,
    created_at = ?7,
    updated_at = ?8
WHERE id = ?9";

const IMAGES_FOR_PAGE_SQL: &str = "\
SELECT id, file_hash, page_index, bbox_x0, bbox_y0, bbox_x1, bbox_y1,
       data, created_at, updated_at
FROM image_marks
WHERE file_hash = ?1 AND page_index = ?2
ORDER BY created_at ASC, id ASC";

const INSERT_IMAGE_SQL: &str = "\
INSERT INTO image_marks (
    file_hash, page_index, bbox_x0, bbox_y0, bbox_x1, bbox_y1,
    data, created_at, updated_at
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)";

const UPDATE_IMAGE_SQL: &str = "\
UPDATE image_marks
SET page_index = ?1,
    bbox_x0 = ?2,
    bbox_y0 = ?3,
    bbox_x1 = ?4,
    bbox_y1 = ?5,
    data = ?6,
    created_at = ?7,
    updated_at = ?8
WHERE id = ?9";

type MigrationStep = fn(&Transaction<'_>) -> Result<(), StoreError>;

/// Newest version of the sidecar database schema, as stored in the database's
/// `user_version`.
///
/// This lives here rather than in `model.rs` because the store owns migrations, and
/// `model.rs` is frozen for this change; `crate::model::SCHEMA_VERSION` still says 1 and
/// nothing should read it for a comparison against a live database. Version 2 adds the
/// `ink_strokes` and `text_boxes` tables, version 3 the `rect_marks` and `image_marks`
/// tables.
pub const SCHEMA_VERSION: i64 = 4;

/// Migration steps, in order: index 0 upgrades version 0 to version 1, and so on. Each
/// step is appended, never edited once shipped.
const MIGRATIONS: &[MigrationStep] =
    &[migrate_v0_to_v1, migrate_v1_to_v2, migrate_v2_to_v3, migrate_v3_to_v4];

const _: () = assert!(MIGRATIONS.len() as i64 == SCHEMA_VERSION);

/// Persistent note and mark store backed by a single SQLite database file.
pub struct Store {
    conn: Connection,
    /// The handout this database belongs to, when it was opened through
    /// [`Store::open_for_pdf`]. The version store needs it to file a copy of the notes
    /// under the same version as the page they annotate.
    pdf: Option<PathBuf>,
}

/// Rows of each kind filed under one file hash.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MarkCounts {
    pub notes: usize,
    pub strokes: usize,
    pub text_boxes: usize,
    pub rects: usize,
    pub images: usize,
}

impl MarkCounts {
    /// Every row, of every kind.
    #[must_use]
    pub fn total(&self) -> usize {
        self.notes + self.strokes + self.text_boxes + self.rects + self.images
    }
}

/// Returned when the PDF opened with [`Store::open_for_pdf`] has a different hash
/// than the one recorded in the sidecar database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashWarning {
    pub stored: FileHash,
    pub current: FileHash,
}

/// Errors produced by [`Store`].
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("model error: {0}")]
    Model(#[from] crate::model::ModelError),
    #[error("mark error: {0}")]
    Marks(#[from] crate::marks::MarksError),
    #[error("unsupported schema version {0}")]
    UnsupportedSchema(i64),
    #[error("note {0} not found")]
    NotFound(NoteId),
    #[error("mark {0} not found")]
    MarkNotFound(MarkId),
    #[error("{0}")]
    Corrupt(String),
    /// A copy of the handout and its notes could not be kept, so nothing was changed.
    #[error("{0}")]
    Backup(#[from] crate::safety::BackupError),
}

impl Store {
    /// Opens (or creates) a note database at `path` and runs any pending migrations.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let mut conn = Connection::open(path)?;
        migrate(&mut conn)?;
        Ok(Self { conn, pdf: None })
    }

    /// Opens the `<stem>.notes.sqlite` sidecar database next to `pdf_path` and checks
    /// its recorded `file_hash` against `current_hash`.
    ///
    /// On a fresh database, `current_hash` is recorded in `meta`. On a mismatch, the
    /// database still opens normally and `Some(HashWarning)` is returned.
    pub fn open_for_pdf(
        pdf_path: &Path,
        current_hash: &FileHash,
    ) -> Result<(Self, Option<HashWarning>), StoreError> {
        let db_path = sidecar_path(pdf_path)?;
        let mut store = Self::open(&db_path)?;
        store.pdf = Some(pdf_path.to_path_buf());

        let stored: Option<FileHash> = store
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![META_FILE_HASH_KEY],
                |row| row.get(0),
            )
            .optional()?;

        let warning = match stored {
            None => {
                store.conn.execute(
                    "INSERT INTO meta (key, value) VALUES (?1, ?2)",
                    params![META_FILE_HASH_KEY, current_hash],
                )?;
                None
            }
            Some(stored_hash) if stored_hash == *current_hash => None,
            Some(stored_hash) => Some(HashWarning {
                stored: stored_hash,
                current: current_hash.clone(),
            }),
        };

        Ok((store, warning))
    }

    /// Keeps the session's copy of this document, page and notes, before a change.
    ///
    /// SQLite writes in place and has no single commit moment to hook, so every method
    /// that changes a row calls this first. It is one call into the version store, and
    /// after the first change in a session it is a set lookup that does nothing. A
    /// database opened without its PDF - the library counting notes, or a test - has no
    /// version to belong to and passes straight through.
    fn guard(&self) -> Result<(), StoreError> {
        let Some(pdf) = &self.pdf else {
            return Ok(());
        };
        crate::safety::guard(pdf)?;
        Ok(())
    }

    /// Returns the database's current `PRAGMA user_version`.
    pub fn schema_version(&self) -> Result<i64, StoreError> {
        read_user_version(&self.conn)
    }

    /// Validates and inserts `note`, returning its newly assigned [`NoteId`].
    pub fn insert(&mut self, note: &Note) -> Result<NoteId, StoreError> {
        validate(note)?;
        self.guard()?;
        let page_index = usize_to_i64(note.anchor.page_index, "page_index")?;
        let word_index = usize_to_i64(note.anchor.word_index, "word_index")?;
        let line_index = usize_to_i64(note.anchor.line_index, "line_index")?;

        self.conn.execute(
            INSERT_NOTE_SQL,
            params![
                note.anchor.file_hash,
                page_index,
                word_index,
                line_index,
                f64::from(note.anchor.bbox.x0),
                f64::from(note.anchor.bbox.y0),
                f64::from(note.anchor.bbox.x1),
                f64::from(note.anchor.bbox.y1),
                note.anchor.word_text,
                note.anchor.context_before,
                note.anchor.context_after,
                note.kind.as_str(),
                note.tag,
                note.body,
                note.created_at,
                note.updated_at,
            ],
        )?;

        Ok(self.conn.last_insert_rowid())
    }

    /// Validates and updates an existing note identified by `note.id`.
    ///
    /// Uses `note.updated_at` verbatim without reading the system clock.
    pub fn update(&mut self, note: &Note) -> Result<(), StoreError> {
        validate(note)?;
        self.guard()?;
        let page_index = usize_to_i64(note.anchor.page_index, "page_index")?;
        let word_index = usize_to_i64(note.anchor.word_index, "word_index")?;
        let line_index = usize_to_i64(note.anchor.line_index, "line_index")?;

        let changed = self.conn.execute(
            UPDATE_NOTE_SQL,
            params![
                note.anchor.file_hash,
                page_index,
                word_index,
                line_index,
                f64::from(note.anchor.bbox.x0),
                f64::from(note.anchor.bbox.y0),
                f64::from(note.anchor.bbox.x1),
                f64::from(note.anchor.bbox.y1),
                note.anchor.word_text,
                note.anchor.context_before,
                note.anchor.context_after,
                note.kind.as_str(),
                note.tag,
                note.body,
                note.created_at,
                note.updated_at,
                note.id,
            ],
        )?;

        if changed == 0 {
            return Err(StoreError::NotFound(note.id));
        }

        Ok(())
    }

    /// Deletes the note with `id`, returning `Ok(false)` if no such row existed.
    pub fn delete(&mut self, id: NoteId) -> Result<bool, StoreError> {
        self.guard()?;
        let changed = self
            .conn
            .execute("DELETE FROM notes WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    /// Fetches a single note by `id`, or `Ok(None)` if it does not exist.
    pub fn get(&self, id: NoteId) -> Result<Option<Note>, StoreError> {
        let raw = self
            .conn
            .query_row(GET_NOTE_SQL, params![id], RawRow::from_row)
            .optional()?;
        raw.map(RawRow::into_note).transpose()
    }

    /// Returns all notes for `file_hash` on `page_index`, ordered by `created_at`.
    pub fn notes_for_page(
        &self,
        file_hash: &FileHash,
        page_index: usize,
    ) -> Result<Vec<Note>, StoreError> {
        let page_index = usize_to_i64(page_index, "page_index")?;
        let mut stmt = self.conn.prepare(NOTES_FOR_PAGE_SQL)?;
        let rows = stmt.query_map(params![file_hash, page_index], RawRow::from_row)?;
        collect_notes(rows)
    }

    /// Returns all notes for `file_hash` across all pages.
    pub fn all_notes(&self, file_hash: &FileHash) -> Result<Vec<Note>, StoreError> {
        let mut stmt = self.conn.prepare(ALL_NOTES_SQL)?;
        let rows = stmt.query_map(params![file_hash], RawRow::from_row)?;
        collect_notes(rows)
    }

    /// The hash this database records for its file, as written by the last open or
    /// rekey. `None` only for a database that has never been opened against a PDF.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] when the value cannot be read.
    pub fn recorded_hash(&self) -> Result<Option<FileHash>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![META_FILE_HASH_KEY],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Records `hash` as the hash of the file this sidecar belongs to.
    ///
    /// The stored value is what [`Store::open_for_pdf`] compares against the file on
    /// disk, so a rekey that moves rows without writing this leaves the warning firing
    /// on every open, for a mismatch that no longer exists.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] when the value cannot be written.
    pub fn set_file_hash(&mut self, hash: &FileHash) -> Result<(), StoreError> {
        self.guard()?;
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![META_FILE_HASH_KEY, hash],
        )?;
        Ok(())
    }

    /// How many rows of each kind are filed under `file_hash`.
    ///
    /// Used to report what a rekey did, and to see what was already sitting under the
    /// hash the marks are moving to.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] when a count cannot be read.
    pub fn mark_counts(&self, file_hash: &FileHash) -> Result<MarkCounts, StoreError> {
        let mut counts = MarkCounts::default();
        for (table, slot) in [
            ("notes", 0usize),
            ("ink_strokes", 1),
            ("text_boxes", 2),
            ("rect_marks", 3),
            ("image_marks", 4),
        ] {
            let sql = format!("SELECT count(*) FROM {table} WHERE file_hash = ?1");
            let count: i64 = self.conn.query_row(&sql, params![file_hash], |row| row.get(0))?;
            let count = usize::try_from(count)
                .map_err(|_| StoreError::Corrupt(format!("{table} count {count} is negative")))?;
            match slot {
                0 => counts.notes = count,
                1 => counts.strokes = count,
                2 => counts.text_boxes = count,
                3 => counts.rects = count,
                _ => counts.images = count,
            }
        }
        Ok(counts)
    }

    /// Every hash this database has rows under, apart from `except`.
    ///
    /// A sidecar belongs to one file, so a hash other than the file's current one is
    /// another version of the same handout. Used when a hash warning is accepted: the
    /// warning names only the hash `meta` recorded, while rows can sit under more than
    /// one, because a note written after a replacement is filed under the hash on screen
    /// at the time.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] when the hashes cannot be read.
    pub fn other_hashes(&self, except: &FileHash) -> Result<Vec<FileHash>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT file_hash FROM (
                 SELECT file_hash FROM notes
                 UNION SELECT file_hash FROM ink_strokes
                 UNION SELECT file_hash FROM text_boxes
                 UNION SELECT file_hash FROM rect_marks
                 UNION SELECT file_hash FROM image_marks
             ) WHERE file_hash <> ?1 ORDER BY file_hash",
        )?;
        let rows = stmt.query_map(params![except], |row| row.get::<_, FileHash>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Moves every mark from one file hash to another, and records the new hash.
    ///
    /// Used when the app itself rewrites a file, and when the person accepts a hash
    /// warning: the bytes changed, but the marks still belong to the same handout, and
    /// leaving them under the old hash would hide every note, stroke, box, rect and
    /// picture from the session that follows and from every later one.
    ///
    /// Rows that already sit under `to` are left where they are and the moved rows join
    /// them: a note written after the file was replaced is filed under the new hash, and
    /// nothing about it is different from the notes that arrive with the move. Every row
    /// keeps its own id, so nothing is rewritten and nothing is dropped.
    ///
    /// Returns how many rows moved. A hash that does not change is a no-op for the rows,
    /// but the recorded hash is still written, because a stale one is exactly what makes
    /// the warning come back.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] when a row cannot be updated.
    pub fn rekey(&mut self, from: &FileHash, to: &FileHash) -> Result<usize, StoreError> {
        if from == to {
            self.set_file_hash(to)?;
            return Ok(0);
        }
        self.guard()?;
        let mut moved = 0usize;
        for table in [
            "notes",
            "ink_strokes",
            "text_boxes",
            "rect_marks",
            "image_marks",
        ] {
            let sql = format!("UPDATE {table} SET file_hash = ?1 WHERE file_hash = ?2");
            moved += self.conn.execute(&sql, params![to, from])?;
        }
        self.set_file_hash(to)?;
        Ok(moved)
    }

    /// Validates and inserts `stroke`, returning its newly assigned [`MarkId`].
    ///
    /// Only the page-independent rules run here (point count, finite coordinates, width
    /// range), because the store does not know the page box. The exporter checks the mark
    /// against the real page before anything is written to a PDF.
    pub fn insert_stroke(
        &mut self,
        file_hash: &FileHash,
        stroke: &InkStroke,
    ) -> Result<MarkId, StoreError> {
        self.guard()?;
        validate_stroke_shape(stroke)?;
        let page_index = usize_to_i64(stroke.page_index, "page_index")?;

        self.conn.execute(
            INSERT_STROKE_SQL,
            params![
                file_hash,
                page_index,
                points_to_json(&stroke.points),
                color_to_hex(stroke.color),
                f64::from(stroke.width),
                kind_to_text(stroke.kind),
                f64::from(stroke.alpha),
                stroke.created_at,
                stroke.updated_at,
            ],
        )?;

        Ok(self.conn.last_insert_rowid())
    }

    /// Returns the strokes for `file_hash` on `page_index`, ordered by `created_at`.
    pub fn strokes_for_page(
        &self,
        file_hash: &FileHash,
        page_index: usize,
    ) -> Result<Vec<InkStroke>, StoreError> {
        let page_index = usize_to_i64(page_index, "page_index")?;
        let mut stmt = self.conn.prepare(STROKES_FOR_PAGE_SQL)?;
        let rows = stmt.query_map(params![file_hash, page_index], RawStroke::from_row)?;
        let mut strokes = Vec::new();
        for row in rows {
            strokes.push(row?.into_stroke()?);
        }
        Ok(strokes)
    }

    /// Validates and updates the stroke identified by `stroke.id`.
    ///
    /// `file_hash` is not touched: an [`InkStroke`] carries no hash, and a stroke never
    /// moves between files. Uses `stroke.updated_at` verbatim.
    pub fn update_stroke(&mut self, stroke: &InkStroke) -> Result<(), StoreError> {
        self.guard()?;
        validate_stroke_shape(stroke)?;
        let page_index = usize_to_i64(stroke.page_index, "page_index")?;

        let changed = self.conn.execute(
            UPDATE_STROKE_SQL,
            params![
                page_index,
                points_to_json(&stroke.points),
                color_to_hex(stroke.color),
                f64::from(stroke.width),
                kind_to_text(stroke.kind),
                f64::from(stroke.alpha),
                stroke.created_at,
                stroke.updated_at,
                stroke.id,
            ],
        )?;

        if changed == 0 {
            return Err(StoreError::MarkNotFound(stroke.id));
        }

        Ok(())
    }

    /// Returns the stroke with `id`, or [`StoreError::MarkNotFound`] if there is none.
    pub fn stroke_by_id(&self, id: MarkId) -> Result<InkStroke, StoreError> {
        let mut statement = self.conn.prepare(
            "SELECT id, file_hash, page_index, points, color, width, kind, alpha,
                    created_at, updated_at
             FROM ink_strokes WHERE id = ?1",
        )?;
        let mut rows = statement.query(params![id])?;
        match rows.next()? {
            Some(row) => RawStroke::from_row(row)?.into_stroke(),
            None => Err(StoreError::MarkNotFound(id)),
        }
    }

    /// Deletes the stroke with `id`, returning `Ok(false)` if no such row existed.
    pub fn delete_stroke(&mut self, id: MarkId) -> Result<bool, StoreError> {
        self.guard()?;
        let changed = self
            .conn
            .execute("DELETE FROM ink_strokes WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    /// Validates and inserts `text_box`, returning its newly assigned [`MarkId`].
    ///
    /// Like [`insert_stroke`](Self::insert_stroke), this checks only the page-independent
    /// rules; page bounds are checked at export time.
    pub fn insert_box(
        &mut self,
        file_hash: &FileHash,
        text_box: &TextBox,
    ) -> Result<MarkId, StoreError> {
        self.guard()?;
        validate_box_shape(text_box)?;
        let page_index = usize_to_i64(text_box.page_index, "page_index")?;

        self.conn.execute(
            INSERT_BOX_SQL,
            params![
                file_hash,
                page_index,
                f64::from(text_box.bbox.x0),
                f64::from(text_box.bbox.y0),
                f64::from(text_box.bbox.x1),
                f64::from(text_box.bbox.y1),
                text_box.text,
                color_to_hex(text_box.color),
                f64::from(text_box.font_size),
                text_box.created_at,
                text_box.updated_at,
            ],
        )?;

        Ok(self.conn.last_insert_rowid())
    }

    /// Returns the text boxes for `file_hash` on `page_index`, ordered by `created_at`.
    pub fn boxes_for_page(
        &self,
        file_hash: &FileHash,
        page_index: usize,
    ) -> Result<Vec<TextBox>, StoreError> {
        let page_index = usize_to_i64(page_index, "page_index")?;
        let mut stmt = self.conn.prepare(BOXES_FOR_PAGE_SQL)?;
        let rows = stmt.query_map(params![file_hash, page_index], RawBox::from_row)?;
        let mut boxes = Vec::new();
        for row in rows {
            boxes.push(row?.into_box()?);
        }
        Ok(boxes)
    }

    /// Validates and updates the text box identified by `text_box.id`.
    ///
    /// `file_hash` is not touched, for the same reason as
    /// [`update_stroke`](Self::update_stroke).
    pub fn update_box(&mut self, text_box: &TextBox) -> Result<(), StoreError> {
        self.guard()?;
        validate_box_shape(text_box)?;
        let page_index = usize_to_i64(text_box.page_index, "page_index")?;

        let changed = self.conn.execute(
            UPDATE_BOX_SQL,
            params![
                page_index,
                f64::from(text_box.bbox.x0),
                f64::from(text_box.bbox.y0),
                f64::from(text_box.bbox.x1),
                f64::from(text_box.bbox.y1),
                text_box.text,
                color_to_hex(text_box.color),
                f64::from(text_box.font_size),
                text_box.created_at,
                text_box.updated_at,
                text_box.id,
            ],
        )?;

        if changed == 0 {
            return Err(StoreError::MarkNotFound(text_box.id));
        }

        Ok(())
    }

    /// Deletes the text box with `id`, returning `Ok(false)` if no such row existed.
    pub fn delete_box(&mut self, id: MarkId) -> Result<bool, StoreError> {
        self.guard()?;
        let changed = self
            .conn
            .execute("DELETE FROM text_boxes WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    /// Validates and inserts `rect`, returning its newly assigned [`MarkId`].
    ///
    /// As with the other marks, only the page-independent rules run here; the exporter
    /// checks the cover against the real page before anything is written to a PDF.
    pub fn insert_rect(
        &mut self,
        file_hash: &FileHash,
        rect: &RectMark,
    ) -> Result<MarkId, StoreError> {
        self.guard()?;
        validate_rect_shape(rect)?;
        let page_index = usize_to_i64(rect.page_index, "page_index")?;

        self.conn.execute(
            INSERT_RECT_SQL,
            params![
                file_hash,
                page_index,
                f64::from(rect.bbox.x0),
                f64::from(rect.bbox.y0),
                f64::from(rect.bbox.x1),
                f64::from(rect.bbox.y1),
                color_to_hex(rect.color),
                rect.created_at,
                rect.updated_at,
            ],
        )?;

        Ok(self.conn.last_insert_rowid())
    }

    /// Returns the cover rectangles for `file_hash` on `page_index`, ordered by
    /// `created_at`.
    pub fn rects_for_page(
        &self,
        file_hash: &FileHash,
        page_index: usize,
    ) -> Result<Vec<RectMark>, StoreError> {
        let page_index = usize_to_i64(page_index, "page_index")?;
        let mut stmt = self.conn.prepare(RECTS_FOR_PAGE_SQL)?;
        let rows = stmt.query_map(params![file_hash, page_index], RawRect::from_row)?;
        let mut rects = Vec::new();
        for row in rows {
            rects.push(row?.into_rect()?);
        }
        Ok(rects)
    }

    /// Validates and updates the cover rectangle identified by `rect.id`.
    ///
    /// `file_hash` is not touched, for the same reason as
    /// [`update_stroke`](Self::update_stroke).
    pub fn update_rect(&mut self, rect: &RectMark) -> Result<(), StoreError> {
        self.guard()?;
        validate_rect_shape(rect)?;
        let page_index = usize_to_i64(rect.page_index, "page_index")?;

        let changed = self.conn.execute(
            UPDATE_RECT_SQL,
            params![
                page_index,
                f64::from(rect.bbox.x0),
                f64::from(rect.bbox.y0),
                f64::from(rect.bbox.x1),
                f64::from(rect.bbox.y1),
                color_to_hex(rect.color),
                rect.created_at,
                rect.updated_at,
                rect.id,
            ],
        )?;

        if changed == 0 {
            return Err(StoreError::MarkNotFound(rect.id));
        }

        Ok(())
    }

    /// Deletes the cover rectangle with `id`, returning `Ok(false)` if no such row existed.
    pub fn delete_rect(&mut self, id: MarkId) -> Result<bool, StoreError> {
        self.guard()?;
        let changed = self
            .conn
            .execute("DELETE FROM rect_marks WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    /// Validates and inserts `image`, returning its newly assigned [`MarkId`].
    ///
    /// Both the geometry and the bytes are checked: the sidecar is what the user backs up
    /// next to the PDF, so it never grows by a 40 MB photo. Anything over
    /// [`crate::marks::MAX_IMAGE_BYTES`] is refused with
    /// [`crate::marks::MarksError::ImageTooLarge`], and bytes that are neither PNG nor JPEG
    /// with [`crate::marks::MarksError::InvalidImage`].
    pub fn insert_image(
        &mut self,
        file_hash: &FileHash,
        image: &ImageMark,
    ) -> Result<MarkId, StoreError> {
        self.guard()?;
        validate_image_shape(image)?;
        validate_image_data(image)?;
        let page_index = usize_to_i64(image.page_index, "page_index")?;

        self.conn.execute(
            INSERT_IMAGE_SQL,
            params![
                file_hash,
                page_index,
                f64::from(image.bbox.x0),
                f64::from(image.bbox.y0),
                f64::from(image.bbox.x1),
                f64::from(image.bbox.y1),
                image.data,
                image.created_at,
                image.updated_at,
            ],
        )?;

        Ok(self.conn.last_insert_rowid())
    }

    /// Returns the placed images for `file_hash` on `page_index`, ordered by `created_at`.
    ///
    /// Each image comes back with its bytes exactly as they were stored.
    pub fn images_for_page(
        &self,
        file_hash: &FileHash,
        page_index: usize,
    ) -> Result<Vec<ImageMark>, StoreError> {
        let page_index = usize_to_i64(page_index, "page_index")?;
        let mut stmt = self.conn.prepare(IMAGES_FOR_PAGE_SQL)?;
        let rows = stmt.query_map(params![file_hash, page_index], RawImage::from_row)?;
        let mut images = Vec::new();
        for row in rows {
            images.push(row?.into_image()?);
        }
        Ok(images)
    }

    /// Validates and updates the placed image identified by `image.id`.
    ///
    /// `file_hash` is not touched, for the same reason as
    /// [`update_stroke`](Self::update_stroke). Replacing the bytes of an image mark is how
    /// a picture already on the page gets swapped for another one.
    pub fn update_image(&mut self, image: &ImageMark) -> Result<(), StoreError> {
        self.guard()?;
        validate_image_shape(image)?;
        validate_image_data(image)?;
        let page_index = usize_to_i64(image.page_index, "page_index")?;

        let changed = self.conn.execute(
            UPDATE_IMAGE_SQL,
            params![
                page_index,
                f64::from(image.bbox.x0),
                f64::from(image.bbox.y0),
                f64::from(image.bbox.x1),
                f64::from(image.bbox.y1),
                image.data,
                image.created_at,
                image.updated_at,
                image.id,
            ],
        )?;

        if changed == 0 {
            return Err(StoreError::MarkNotFound(image.id));
        }

        Ok(())
    }

    /// Deletes the placed image with `id`, returning `Ok(false)` if no such row existed.
    pub fn delete_image(&mut self, id: MarkId) -> Result<bool, StoreError> {
        self.guard()?;
        let changed = self
            .conn
            .execute("DELETE FROM image_marks WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }
}

/// Where the notes database for `pdf_path` lives: `<stem>.notes.sqlite` beside it.
///
/// Public because the version store files a copy of the notes under the same version as
/// the PDF, and both halves have to agree on the name or a restore would put the notes
/// back somewhere the app never looks.
pub fn sidecar_path(pdf_path: &Path) -> Result<PathBuf, StoreError> {
    let stem = pdf_path.file_stem().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "pdf path has no file stem")
    })?;
    let mut name = stem.to_os_string();
    name.push(".notes.sqlite");
    Ok(pdf_path.with_file_name(name))
}

/// Whether the PDF at `pdf_path` already has a sidecar note database beside it.
///
/// Listing the library asks this before counting notes, because a file with no sidecar
/// has none and nothing here creates one.
#[must_use]
pub fn has_sidecar(pdf_path: &Path) -> bool {
    sidecar_path(pdf_path).is_ok_and(|path| path.is_file())
}

/// Counts the notes recorded for `file_hash` in the sidecar beside `pdf_path`.
///
/// Returns `Ok(None)` when the file has no sidecar, so a library listing never creates a
/// database next to a handout. The sidecar is opened read-only and is never migrated:
/// reading a count must not change the file the user will open later. Notes recorded
/// against a different version of the PDF are not counted, because opening the file
/// would not show them either.
///
/// # Errors
///
/// Returns [`StoreError::Io`] when the path has no file stem, and [`StoreError::Sqlite`]
/// when the sidecar exists but cannot be read.
pub fn count_notes_for_pdf(
    pdf_path: &Path,
    file_hash: &FileHash,
) -> Result<Option<usize>, StoreError> {
    let db_path = sidecar_path(pdf_path)?;
    if !db_path.is_file() {
        return Ok(None);
    }

    let conn = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;

    // A database that was created but never migrated has no `notes` table yet.
    let has_notes_table: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'notes'",
            [],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    if !has_notes_table {
        return Ok(Some(0));
    }

    let count: i64 = conn.query_row(
        "SELECT count(*) FROM notes WHERE file_hash = ?1",
        params![file_hash],
        |row| row.get(0),
    )?;

    usize::try_from(count)
        .map(Some)
        .map_err(|_| StoreError::Corrupt(format!("stored note count {count} is negative")))
}

/// The notes recorded for `file_hash` in the sidecar beside `pdf_path`, read without
/// writing anything.
///
/// Returns `Ok(None)` when the file has no sidecar, so a search across the library never
/// creates a database next to a handout. The sidecar is opened read-only and is never
/// migrated, for the same reason [`count_notes_for_pdf`] is: reading must not change the
/// file the user will open later. Notes recorded against a different version of the PDF
/// are left out, because opening the file would not show them either.
///
/// # Errors
///
/// Returns [`StoreError::Io`] when the path has no file stem, and [`StoreError::Sqlite`]
/// when the sidecar exists but cannot be read.
pub fn notes_for_pdf_read_only(
    pdf_path: &Path,
    file_hash: &FileHash,
) -> Result<Option<Vec<Note>>, StoreError> {
    let db_path = sidecar_path(pdf_path)?;
    if !db_path.is_file() {
        return Ok(None);
    }

    let conn = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;

    // A database that was created but never migrated has no `notes` table yet.
    let has_notes_table: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'notes'",
            [],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    if !has_notes_table {
        return Ok(Some(Vec::new()));
    }

    let mut stmt = conn.prepare(ALL_NOTES_SQL)?;
    let rows = stmt.query_map(params![file_hash], RawRow::from_row)?;
    collect_notes(rows).map(Some)
}

fn read_user_version(conn: &Connection) -> Result<i64, StoreError> {
    let version = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    Ok(version)
}

fn migrate(conn: &mut Connection) -> Result<(), StoreError> {
    let mut version = read_user_version(conn)?;
    let target = SCHEMA_VERSION;

    if version < 0 || version > target {
        return Err(StoreError::UnsupportedSchema(version));
    }

    while version < target {
        let step_index =
            usize::try_from(version).map_err(|_| StoreError::UnsupportedSchema(version))?;
        let step = MIGRATIONS
            .get(step_index)
            .ok_or(StoreError::UnsupportedSchema(version))?;
        let next_version = version + 1;

        let tx = conn.transaction()?;
        step(&tx)?;
        tx.pragma_update(None, "user_version", next_version)?;
        tx.commit()?;

        version = next_version;
    }

    Ok(())
}

fn migrate_v0_to_v1(tx: &Transaction<'_>) -> Result<(), StoreError> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS notes (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            file_hash TEXT NOT NULL,
            page_index INTEGER NOT NULL,
            word_index INTEGER NOT NULL,
            line_index INTEGER NOT NULL,
            bbox_x0 REAL NOT NULL,
            bbox_y0 REAL NOT NULL,
            bbox_x1 REAL NOT NULL,
            bbox_y1 REAL NOT NULL,
            word_text TEXT NOT NULL,
            context_before TEXT NOT NULL,
            context_after TEXT NOT NULL,
            kind TEXT NOT NULL,
            tag TEXT,
            body TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_notes_file_page ON notes(file_hash, page_index);",
    )?;
    Ok(())
}

/// Version 2 adds page marks: free ink strokes and text boxes. It only creates new
/// tables, so a version 1 database keeps every note row exactly as it was.
fn migrate_v1_to_v2(tx: &Transaction<'_>) -> Result<(), StoreError> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS ink_strokes (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            file_hash TEXT NOT NULL,
            page_index INTEGER NOT NULL,
            points TEXT NOT NULL,
            color TEXT NOT NULL,
            width REAL NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_ink_file_page ON ink_strokes(file_hash, page_index);
        CREATE TABLE IF NOT EXISTS text_boxes (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            file_hash TEXT NOT NULL,
            page_index INTEGER NOT NULL,
            bbox_x0 REAL NOT NULL,
            bbox_y0 REAL NOT NULL,
            bbox_x1 REAL NOT NULL,
            bbox_y1 REAL NOT NULL,
            text TEXT NOT NULL,
            color TEXT NOT NULL,
            font_size REAL NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_boxes_file_page ON text_boxes(file_hash, page_index);",
    )?;
    Ok(())
}

/// Version 4 records which tool drew each stroke and its opacity, so a highlighter
/// stays a translucent highlighter after a reload and in the exported PDF. Existing
/// rows keep their exact appearance: opaque, drawn with the pen.
fn migrate_v3_to_v4(tx: &Transaction<'_>) -> Result<(), StoreError> {
    tx.execute_batch(
        "ALTER TABLE ink_strokes ADD COLUMN kind TEXT NOT NULL DEFAULT 'pen';
         ALTER TABLE ink_strokes ADD COLUMN alpha REAL NOT NULL DEFAULT 1.0;",
    )?;
    Ok(())
}

/// Version 3 adds the layered marks: opaque cover rectangles and placed images. Like the
/// step before it, it only creates new tables, so a version 2 database keeps every stroke
/// and text box exactly as it was.
fn migrate_v2_to_v3(tx: &Transaction<'_>) -> Result<(), StoreError> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS rect_marks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            file_hash TEXT NOT NULL,
            page_index INTEGER NOT NULL,
            bbox_x0 REAL NOT NULL,
            bbox_y0 REAL NOT NULL,
            bbox_x1 REAL NOT NULL,
            bbox_y1 REAL NOT NULL,
            color TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_rects_file_page ON rect_marks(file_hash, page_index);
        CREATE TABLE IF NOT EXISTS image_marks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            file_hash TEXT NOT NULL,
            page_index INTEGER NOT NULL,
            bbox_x0 REAL NOT NULL,
            bbox_y0 REAL NOT NULL,
            bbox_x1 REAL NOT NULL,
            bbox_y1 REAL NOT NULL,
            data BLOB NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_images_file_page ON image_marks(file_hash, page_index);",
    )?;
    Ok(())
}

fn usize_to_i64(value: usize, field: &'static str) -> Result<i64, StoreError> {
    i64::try_from(value).map_err(|_| {
        rusqlite::Error::ToSqlConversionFailure(Box::new(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{field} overflows i64: {value}"),
        )))
        .into()
    })
}

fn i64_to_usize(value: i64, col_idx: usize) -> rusqlite::Result<usize> {
    usize::try_from(value).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(
            col_idx,
            rusqlite::types::Type::Integer,
            Box::new(err),
        )
    })
}

fn collect_notes<I>(rows: I) -> Result<Vec<Note>, StoreError>
where
    I: Iterator<Item = rusqlite::Result<RawRow>>,
{
    let mut notes = Vec::new();
    for row in rows {
        notes.push(row?.into_note()?);
    }
    Ok(notes)
}

struct RawRow {
    id: NoteId,
    file_hash: FileHash,
    page_index: usize,
    word_index: usize,
    line_index: usize,
    bbox_x0: f64,
    bbox_y0: f64,
    bbox_x1: f64,
    bbox_y1: f64,
    word_text: String,
    context_before: String,
    context_after: String,
    kind: String,
    tag: Option<String>,
    body: String,
    created_at: i64,
    updated_at: i64,
}

impl RawRow {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            file_hash: row.get(1)?,
            page_index: i64_to_usize(row.get(2)?, 2)?,
            word_index: i64_to_usize(row.get(3)?, 3)?,
            line_index: i64_to_usize(row.get(4)?, 4)?,
            bbox_x0: row.get(5)?,
            bbox_y0: row.get(6)?,
            bbox_x1: row.get(7)?,
            bbox_y1: row.get(8)?,
            word_text: row.get(9)?,
            context_before: row.get(10)?,
            context_after: row.get(11)?,
            kind: row.get(12)?,
            tag: row.get(13)?,
            body: row.get(14)?,
            created_at: row.get(15)?,
            updated_at: row.get(16)?,
        })
    }

    fn into_note(self) -> Result<Note, StoreError> {
        let kind = NoteKind::from_str(&self.kind)
            .ok_or_else(|| ModelError::UnknownKind(self.kind))?;

        Ok(Note {
            id: self.id,
            kind,
            tag: self.tag,
            body: self.body,
            anchor: Anchor {
                file_hash: self.file_hash,
                page_index: self.page_index,
                word_index: self.word_index,
                line_index: self.line_index,
                bbox: BBox {
                    x0: self.bbox_x0 as f32,
                    y0: self.bbox_y0 as f32,
                    x1: self.bbox_x1 as f32,
                    y1: self.bbox_y1 as f32,
                },
                word_text: self.word_text,
                context_before: self.context_before,
                context_after: self.context_after,
            },
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

struct RawStroke {
    id: MarkId,
    page_index: usize,
    points: String,
    color: String,
    width: f64,
    kind: String,
    alpha: f64,
    created_at: i64,
    updated_at: i64,
}

impl RawStroke {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            // Column 1 is file_hash, which `InkStroke` does not carry.
            page_index: i64_to_usize(row.get(2)?, 2)?,
            points: row.get(3)?,
            color: row.get(4)?,
            width: row.get(5)?,
            kind: row.get(6)?,
            alpha: row.get(7)?,
            created_at: row.get(8)?,
            updated_at: row.get(9)?,
        })
    }

    fn into_stroke(self) -> Result<InkStroke, StoreError> {
        Ok(InkStroke {
            id: self.id,
            page_index: self.page_index,
            points: points_from_json(&self.points)?,
            color: color_from_hex(&self.color)?,
            width: self.width as f32,
            kind: kind_from_text(&self.kind)?,
            alpha: self.alpha as f32,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

/// The stored spelling of a stroke's tool.
fn kind_to_text(kind: StrokeKind) -> &'static str {
    match kind {
        StrokeKind::Pen => "pen",
        StrokeKind::Highlighter => "highlighter",
    }
}

/// Reads a stored tool name back. A row written before version 4 says `pen`, and an
/// unknown name is refused rather than guessed, so a corrupt row cannot silently
/// change how a mark looks.
fn kind_from_text(text: &str) -> Result<StrokeKind, StoreError> {
    match text {
        "pen" => Ok(StrokeKind::Pen),
        "highlighter" => Ok(StrokeKind::Highlighter),
        other => Err(StoreError::Corrupt(format!(
            "unknown stroke kind {other:?} in the database"
        ))),
    }
}

struct RawBox {
    id: MarkId,
    page_index: usize,
    bbox_x0: f64,
    bbox_y0: f64,
    bbox_x1: f64,
    bbox_y1: f64,
    text: String,
    color: String,
    font_size: f64,
    created_at: i64,
    updated_at: i64,
}

impl RawBox {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            // Column 1 is file_hash, which `TextBox` does not carry.
            page_index: i64_to_usize(row.get(2)?, 2)?,
            bbox_x0: row.get(3)?,
            bbox_y0: row.get(4)?,
            bbox_x1: row.get(5)?,
            bbox_y1: row.get(6)?,
            text: row.get(7)?,
            color: row.get(8)?,
            font_size: row.get(9)?,
            created_at: row.get(10)?,
            updated_at: row.get(11)?,
        })
    }

    fn into_box(self) -> Result<TextBox, StoreError> {
        Ok(TextBox {
            id: self.id,
            page_index: self.page_index,
            bbox: BBox {
                x0: self.bbox_x0 as f32,
                y0: self.bbox_y0 as f32,
                x1: self.bbox_x1 as f32,
                y1: self.bbox_y1 as f32,
            },
            text: self.text,
            color: color_from_hex(&self.color)?,
            font_size: self.font_size as f32,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

struct RawRect {
    id: MarkId,
    page_index: usize,
    bbox_x0: f64,
    bbox_y0: f64,
    bbox_x1: f64,
    bbox_y1: f64,
    color: String,
    created_at: i64,
    updated_at: i64,
}

impl RawRect {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            // Column 1 is file_hash, which `RectMark` does not carry.
            page_index: i64_to_usize(row.get(2)?, 2)?,
            bbox_x0: row.get(3)?,
            bbox_y0: row.get(4)?,
            bbox_x1: row.get(5)?,
            bbox_y1: row.get(6)?,
            color: row.get(7)?,
            created_at: row.get(8)?,
            updated_at: row.get(9)?,
        })
    }

    fn into_rect(self) -> Result<RectMark, StoreError> {
        Ok(RectMark {
            id: self.id,
            page_index: self.page_index,
            bbox: BBox {
                x0: self.bbox_x0 as f32,
                y0: self.bbox_y0 as f32,
                x1: self.bbox_x1 as f32,
                y1: self.bbox_y1 as f32,
            },
            color: color_from_hex(&self.color)?,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

struct RawImage {
    id: MarkId,
    page_index: usize,
    bbox_x0: f64,
    bbox_y0: f64,
    bbox_x1: f64,
    bbox_y1: f64,
    data: Vec<u8>,
    created_at: i64,
    updated_at: i64,
}

impl RawImage {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            // Column 1 is file_hash, which `ImageMark` does not carry.
            page_index: i64_to_usize(row.get(2)?, 2)?,
            bbox_x0: row.get(3)?,
            bbox_y0: row.get(4)?,
            bbox_x1: row.get(5)?,
            bbox_y1: row.get(6)?,
            data: row.get(7)?,
            created_at: row.get(8)?,
            updated_at: row.get(9)?,
        })
    }

    fn into_image(self) -> Result<ImageMark, StoreError> {
        let image = ImageMark {
            id: self.id,
            page_index: self.page_index,
            bbox: BBox {
                x0: self.bbox_x0 as f32,
                y0: self.bbox_y0 as f32,
                x1: self.bbox_x1 as f32,
                y1: self.bbox_y1 as f32,
            },
            data: self.data,
            created_at: self.created_at,
            updated_at: self.updated_at,
        };
        // A row the store would refuse to write is not handed back either, so a damaged
        // sidecar fails loudly here instead of at export time.
        validate_image_data(&image)?;
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::marks::{DEFAULT_COVER_COLOR, MAX_IMAGE_BYTES, MAX_STROKE_WIDTH};
    use crate::model::PdfPoint as MarkPoint;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Result<Self, io::Error> {
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir_name = format!(
                "pdf_notes_store_test_{}_{}_{}_{}",
                label,
                std::process::id(),
                nanos,
                seq
            );
            let path = std::env::temp_dir().join(dir_name);
            fs::create_dir_all(&path)?;
            Ok(Self { path })
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn make_note(
        file_hash: &str,
        page_index: usize,
        kind: NoteKind,
        body: &str,
        created_at: i64,
        updated_at: i64,
    ) -> Note {
        Note {
            id: 0,
            kind,
            tag: Some("exam".to_owned()),
            body: body.to_owned(),
            anchor: Anchor {
                file_hash: file_hash.to_owned(),
                page_index,
                word_index: 12,
                line_index: 3,
                bbox: BBox {
                    x0: 10.5,
                    y0: 20.25,
                    x1: 50.75,
                    y1: 32.0,
                },
                word_text: "glucose".to_owned(),
                context_before: "blood".to_owned(),
                context_after: "levels".to_owned(),
            },
            created_at,
            updated_at,
        }
    }

    fn make_stroke(page_index: usize, created_at: i64) -> InkStroke {
        InkStroke {
            id: 0,
            page_index,
            points: vec![
                MarkPoint { x: 100.5, y: 200.25 },
                MarkPoint { x: 118.0, y: 231.75 },
                MarkPoint { x: 140.125, y: 210.0 },
            ],
            color: [0x1a, 0x2b, 0x3c],
            width: 2.5,
            kind: StrokeKind::Pen,
            alpha: 1.0,
            created_at,
            updated_at: created_at,
        }
    }

    fn make_box(page_index: usize, created_at: i64) -> TextBox {
        TextBox {
            id: 0,
            page_index,
            bbox: BBox {
                x0: 72.0,
                y0: 600.0,
                x1: 300.0,
                y1: 660.0,
            },
            text: "Beta blockers reduce mortality".to_owned(),
            color: [0x00, 0x66, 0x33],
            font_size: 11.0,
            created_at,
            updated_at: created_at,
        }
    }

    #[test]
    fn a_version_three_database_upgrades_and_keeps_its_strokes() -> TestResult {
        let dir = TempDir::new("v3_upgrade")?;
        let db_path = dir.path().join("old.notes.sqlite");

        // A database exactly as version 3 wrote it: strokes with no kind or alpha.
        {
            let conn = rusqlite::Connection::open(&db_path)?;
            conn.execute_batch(
                "CREATE TABLE ink_strokes (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    file_hash TEXT NOT NULL,
                    page_index INTEGER NOT NULL,
                    points TEXT NOT NULL,
                    color TEXT NOT NULL,
                    width REAL NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                PRAGMA user_version = 3;",
            )?;
            conn.execute(
                "INSERT INTO ink_strokes
                    (file_hash, page_index, points, color, width, created_at, updated_at)
                 VALUES ('abc', 0, '[{\"x\":100.0,\"y\":200.0},{\"x\":120.0,\"y\":230.0}]',
                         '#1a2b3c', 2.5, 10, 10)",
                [],
            )?;
        }

        let store = Store::open(&db_path)?;
        assert_eq!(store.schema_version()?, SCHEMA_VERSION);
        let stroke = store.stroke_by_id(1)?;
        assert_eq!(stroke.kind, StrokeKind::Pen, "old ink stays a pen");
        assert!((stroke.alpha - 1.0).abs() < 1e-6, "old ink stays opaque");
        assert_eq!(stroke.color, [0x1a, 0x2b, 0x3c]);
        Ok(())
    }

    #[test]
    fn highlighter_kind_and_alpha_survive_a_reload() -> TestResult {
        let dir = TempDir::new("stroke_kind")?;
        let db_path = dir.path().join("kind.notes.sqlite");
        let hash: FileHash = "abc".to_owned();

        let id = {
            let mut store = Store::open(&db_path)?;
            let mut stroke = make_stroke(0, 1_700_000_000);
            stroke.kind = StrokeKind::Highlighter;
            stroke.alpha = 0.35;
            store.insert_stroke(&hash, &stroke)?
        };

        let store = Store::open(&db_path)?;
        let loaded = store.stroke_by_id(id)?;
        assert_eq!(loaded.kind, StrokeKind::Highlighter);
        assert!((loaded.alpha - 0.35).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn restyling_a_stroke_keeps_its_points_and_tool() -> TestResult {
        let dir = TempDir::new("restyle")?;
        let db_path = dir.path().join("restyle.notes.sqlite");
        let hash: FileHash = "abc".to_owned();
        let mut store = Store::open(&db_path)?;

        let mut stroke = make_stroke(1, 1_700_000_000);
        stroke.kind = StrokeKind::Highlighter;
        stroke.alpha = 0.3;
        let id = store.insert_stroke(&hash, &stroke)?;

        let mut loaded = store.stroke_by_id(id)?;
        let points = loaded.points.clone();
        loaded.color = [0xff, 0x00, 0x00];
        loaded.alpha = 0.6;
        loaded.updated_at = 1_700_000_500;
        store.update_stroke(&loaded)?;

        let reloaded = store.stroke_by_id(id)?;
        assert_eq!(reloaded.points, points);
        assert_eq!(reloaded.color, [0xff, 0x00, 0x00]);
        assert!((reloaded.alpha - 0.6).abs() < 1e-6);
        assert_eq!(reloaded.kind, StrokeKind::Highlighter);
        assert_eq!(reloaded.updated_at, 1_700_000_500);
        Ok(())
    }

    #[test]
    fn fresh_database_creates_schema_at_current_version() -> TestResult {
        let dir = TempDir::new("fresh")?;
        let db_path = dir.path().join("fresh.notes.sqlite");

        let store = Store::open(&db_path)?;

        assert_eq!(store.schema_version()?, SCHEMA_VERSION);
        assert_eq!(SCHEMA_VERSION, 4);

        for table in [
            "meta",
            "notes",
            "ink_strokes",
            "text_boxes",
            "rect_marks",
            "image_marks",
        ] {
            let exists: i64 = store.conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                params![table],
                |row| row.get(0),
            )?;
            assert_eq!(exists, 1, "table {table} is missing");
        }
        for index in [
            "idx_notes_file_page",
            "idx_ink_file_page",
            "idx_boxes_file_page",
            "idx_rects_file_page",
            "idx_images_file_page",
        ] {
            let exists: i64 = store.conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                params![index],
                |row| row.get(0),
            )?;
            assert_eq!(exists, 1, "index {index} is missing");
        }
        Ok(())
    }

    #[test]
    fn insert_get_update_delete_round_trip() -> TestResult {
        let dir = TempDir::new("crud")?;
        let db_path = dir.path().join("crud.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash = "aa".repeat(32);

        let note = make_note(&hash, 0, NoteKind::Note, "initial body", 1_000, 1_000);
        let id = store.insert(&note)?;

        let loaded = store.get(id)?.ok_or("inserted note missing")?;
        assert_eq!(loaded.id, id);
        assert_eq!(loaded.kind, NoteKind::Note);
        assert_eq!(loaded.tag.as_deref(), Some("exam"));
        assert_eq!(loaded.body, "initial body");
        assert_eq!(loaded.anchor, note.anchor);
        assert_eq!(loaded.created_at, 1_000);
        assert_eq!(loaded.updated_at, 1_000);

        let mut edited = loaded;
        edited.kind = NoteKind::Question;
        edited.tag = None;
        edited.body = "updated body".to_owned();
        edited.updated_at = 2_345;
        store.update(&edited)?;

        let reloaded = store.get(id)?.ok_or("updated note missing")?;
        assert_eq!(reloaded.kind, NoteKind::Question);
        assert_eq!(reloaded.tag, None);
        assert_eq!(reloaded.body, "updated body");
        assert_eq!(reloaded.created_at, 1_000);
        assert_eq!(reloaded.updated_at, 2_345);

        assert!(store.delete(id)?);
        assert_eq!(store.get(id)?.is_none(), true);
        assert!(!store.delete(id)?);
        assert!(!store.delete(999_999)?);
        Ok(())
    }

    #[test]
    fn notes_for_page_filters_by_hash_and_page_ordered_by_created_at() -> TestResult {
        let dir = TempDir::new("page_query")?;
        let db_path = dir.path().join("page.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash_a = "11".repeat(32);
        let hash_b = "22".repeat(32);

        let id_late = store.insert(&make_note(&hash_a, 2, NoteKind::Note, "late", 300, 300))?;
        let id_early = store.insert(&make_note(&hash_a, 2, NoteKind::Highlight, "", 100, 100))?;
        let id_mid = store.insert(&make_note(&hash_a, 2, NoteKind::Question, "mid?", 200, 200))?;
        let _other_page = store.insert(&make_note(&hash_a, 3, NoteKind::Note, "page 3", 50, 50))?;
        let _other_hash = store.insert(&make_note(&hash_b, 2, NoteKind::Note, "other", 150, 150))?;

        let page_notes = store.notes_for_page(&hash_a, 2)?;
        let ids: Vec<NoteId> = page_notes.iter().map(|n| n.id).collect();
        assert_eq!(ids, vec![id_early, id_mid, id_late]);

        let all_a = store.all_notes(&hash_a)?;
        assert_eq!(all_a.len(), 4);
        Ok(())
    }

    #[test]
    fn invalid_note_is_rejected_without_writing() -> TestResult {
        let dir = TempDir::new("invalid")?;
        let db_path = dir.path().join("invalid.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash = "33".repeat(32);

        let invalid = make_note(&hash, 0, NoteKind::Question, "   ", 100, 100);
        let err = store.insert(&invalid);
        assert!(matches!(
            err,
            Err(StoreError::Model(ModelError::EmptyBody(NoteKind::Question)))
        ));

        let count: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM notes", [], |row| row.get(0))?;
        assert_eq!(count, 0);
        Ok(())
    }

    #[test]
    fn migrates_version_0_database_preserving_existing_row() -> TestResult {
        let dir = TempDir::new("migrate_v0")?;
        let db_path = dir.path().join("legacy.notes.sqlite");
        let hash = "44".repeat(32);

        let existing_id = {
            let conn = Connection::open(&db_path)?;
            conn.execute_batch(
                "CREATE TABLE notes (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    file_hash TEXT NOT NULL,
                    page_index INTEGER NOT NULL,
                    word_index INTEGER NOT NULL,
                    line_index INTEGER NOT NULL,
                    bbox_x0 REAL NOT NULL,
                    bbox_y0 REAL NOT NULL,
                    bbox_x1 REAL NOT NULL,
                    bbox_y1 REAL NOT NULL,
                    word_text TEXT NOT NULL,
                    context_before TEXT NOT NULL,
                    context_after TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    tag TEXT,
                    body TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );",
            )?;
            conn.execute(
                INSERT_NOTE_SQL,
                params![
                    hash,
                    1_i64,
                    4_i64,
                    2_i64,
                    1.0_f64,
                    2.0_f64,
                    3.0_f64,
                    4.0_f64,
                    "cell",
                    "a",
                    "b",
                    "note",
                    Some("bio"),
                    "survives migration",
                    1_700_000_000_i64,
                    1_700_000_010_i64,
                ],
            )?;
            let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
            assert_eq!(version, 0);
            conn.last_insert_rowid()
        };

        let store = Store::open(&db_path)?;
        assert_eq!(store.schema_version()?, SCHEMA_VERSION);

        let survived = store.get(existing_id)?.ok_or("migrated row missing")?;
        assert_eq!(survived.id, existing_id);
        assert_eq!(survived.anchor.file_hash, hash);
        assert_eq!(survived.anchor.page_index, 1);
        assert_eq!(survived.kind, NoteKind::Note);
        assert_eq!(survived.tag.as_deref(), Some("bio"));
        assert_eq!(survived.body, "survives migration");
        assert_eq!(survived.created_at, 1_700_000_000);
        assert_eq!(survived.updated_at, 1_700_000_010);
        Ok(())
    }

    #[test]
    fn migrates_version_1_database_with_a_note_to_version_3() -> TestResult {
        let dir = TempDir::new("migrate_v1")?;
        let db_path = dir.path().join("v1.notes.sqlite");
        let hash = "77".repeat(32);

        // Build a database exactly as step 1 left it, with a note already in it.
        let existing_id = {
            let conn = Connection::open(&db_path)?;
            conn.execute_batch(
                "CREATE TABLE meta (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                CREATE TABLE notes (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    file_hash TEXT NOT NULL,
                    page_index INTEGER NOT NULL,
                    word_index INTEGER NOT NULL,
                    line_index INTEGER NOT NULL,
                    bbox_x0 REAL NOT NULL,
                    bbox_y0 REAL NOT NULL,
                    bbox_x1 REAL NOT NULL,
                    bbox_y1 REAL NOT NULL,
                    word_text TEXT NOT NULL,
                    context_before TEXT NOT NULL,
                    context_after TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    tag TEXT,
                    body TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX idx_notes_file_page ON notes(file_hash, page_index);",
            )?;
            conn.execute(
                INSERT_NOTE_SQL,
                params![
                    hash,
                    0_i64,
                    1_i64,
                    0_i64,
                    10.0_f64,
                    20.0_f64,
                    30.0_f64,
                    40.0_f64,
                    "insulin",
                    "before",
                    "after",
                    "note",
                    Some("in exam"),
                    "written at version 1",
                    1_700_000_000_i64,
                    1_700_000_000_i64,
                ],
            )?;
            conn.pragma_update(None, "user_version", 1_i64)?;
            conn.last_insert_rowid()
        };

        let mut store = Store::open(&db_path)?;
        assert_eq!(store.schema_version()?, SCHEMA_VERSION);

        let survived = store.get(existing_id)?.ok_or("note lost in v1 to v3")?;
        assert_eq!(survived.body, "written at version 1");
        assert_eq!(survived.tag.as_deref(), Some("in exam"));
        assert_eq!(survived.anchor.word_text, "insulin");

        // The new tables are usable straight after the upgrade, next to the old note.
        let stroke_id = store.insert_stroke(&hash, &make_stroke(0, 2_000))?;
        let box_id = store.insert_box(&hash, &make_box(0, 2_001))?;
        assert_eq!(store.strokes_for_page(&hash, 0)?.len(), 1);
        assert_eq!(store.boxes_for_page(&hash, 0)?.len(), 1);
        assert!(store.delete_stroke(stroke_id)?);
        assert!(store.delete_box(box_id)?);

        // Reopening a version 3 database runs no migration and keeps its rows.
        drop(store);
        let store = Store::open(&db_path)?;
        assert_eq!(store.schema_version()?, SCHEMA_VERSION);
        assert_eq!(store.all_notes(&hash)?.len(), 1);
        Ok(())
    }

    #[test]
    fn stroke_crud_round_trip() -> TestResult {
        let dir = TempDir::new("stroke_crud")?;
        let db_path = dir.path().join("strokes.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash = "88".repeat(32);

        let stroke = make_stroke(1, 1_500);
        let id = store.insert_stroke(&hash, &stroke)?;

        let loaded = store.strokes_for_page(&hash, 1)?;
        assert_eq!(loaded.len(), 1);
        let mut loaded = loaded.into_iter().next().ok_or("stroke missing")?;
        assert_eq!(loaded.id, id);
        assert_eq!(loaded.page_index, 1);
        assert_eq!(loaded.points, stroke.points);
        assert_eq!(loaded.color, stroke.color);
        assert_eq!(loaded.width, stroke.width);
        assert_eq!(loaded.created_at, 1_500);
        assert_eq!(loaded.updated_at, 1_500);

        loaded.points.push(MarkPoint { x: 150.5, y: 199.0 });
        loaded.width = MAX_STROKE_WIDTH;
        loaded.color = [0xff, 0x00, 0x10];
        loaded.updated_at = 2_000;
        store.update_stroke(&loaded)?;

        let reloaded = store.strokes_for_page(&hash, 1)?;
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].points.len(), 4);
        assert_eq!(reloaded[0].points, loaded.points);
        assert_eq!(reloaded[0].color, [0xff, 0x00, 0x10]);
        assert_eq!(reloaded[0].width, MAX_STROKE_WIDTH);
        assert_eq!(reloaded[0].created_at, 1_500);
        assert_eq!(reloaded[0].updated_at, 2_000);

        assert!(store.delete_stroke(id)?);
        assert!(store.strokes_for_page(&hash, 1)?.is_empty());
        assert!(!store.delete_stroke(id)?);

        let mut ghost = make_stroke(0, 1);
        ghost.id = 999_999;
        assert!(matches!(
            store.update_stroke(&ghost),
            Err(StoreError::MarkNotFound(999_999))
        ));
        Ok(())
    }

    #[test]
    fn box_crud_round_trip() -> TestResult {
        let dir = TempDir::new("box_crud")?;
        let db_path = dir.path().join("boxes.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash = "99".repeat(32);

        let text_box = make_box(2, 1_600);
        let id = store.insert_box(&hash, &text_box)?;

        let loaded = store.boxes_for_page(&hash, 2)?;
        assert_eq!(loaded.len(), 1);
        let mut loaded = loaded.into_iter().next().ok_or("box missing")?;
        assert_eq!(loaded.id, id);
        assert_eq!(loaded.page_index, 2);
        assert_eq!(loaded.bbox, text_box.bbox);
        assert_eq!(loaded.text, text_box.text);
        assert_eq!(loaded.color, text_box.color);
        assert_eq!(loaded.font_size, text_box.font_size);
        assert_eq!(loaded.created_at, 1_600);

        loaded.text = "edited text".to_owned();
        loaded.bbox.x1 = 320.0;
        loaded.font_size = 14.5;
        loaded.updated_at = 1_700;
        store.update_box(&loaded)?;

        let reloaded = store.boxes_for_page(&hash, 2)?;
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].text, "edited text");
        assert_eq!(reloaded[0].bbox.x1, 320.0);
        assert_eq!(reloaded[0].font_size, 14.5);
        assert_eq!(reloaded[0].updated_at, 1_700);

        assert!(store.delete_box(id)?);
        assert!(!store.delete_box(id)?);
        Ok(())
    }

    #[test]
    fn marks_round_trip_points_and_colour_exactly() -> TestResult {
        let dir = TempDir::new("exact")?;
        let db_path = dir.path().join("exact.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash = "ab".repeat(32);

        let mut stroke = make_stroke(0, 1);
        stroke.points = vec![
            MarkPoint { x: 0.1, y: -2.5 },
            MarkPoint { x: 1.0 / 3.0, y: 612.0 },
            MarkPoint { x: 123.456_79, y: 0.0 },
        ];
        stroke.color = [0x00, 0x00, 0x01];
        let id = store.insert_stroke(&hash, &stroke)?;

        let loaded = store.strokes_for_page(&hash, 0)?;
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, id);
        assert_eq!(loaded[0].points, stroke.points, "points must be bit-identical");
        assert_eq!(loaded[0].color, [0x00, 0x00, 0x01]);

        // The text on disk is the documented shape, not a debug dump.
        let stored: String = store.conn.query_row(
            "SELECT points FROM ink_strokes WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )?;
        assert_eq!(
            stored,
            "[{\"x\":0.1,\"y\":-2.5},{\"x\":0.33333334,\"y\":612},{\"x\":123.45679,\"y\":0}]"
        );
        let stored_color: String = store.conn.query_row(
            "SELECT color FROM ink_strokes WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )?;
        assert_eq!(stored_color, "#000001");
        Ok(())
    }

    #[test]
    fn marks_filter_by_hash_and_page() -> TestResult {
        let dir = TempDir::new("mark_pages")?;
        let db_path = dir.path().join("markpages.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash_a = "cd".repeat(32);
        let hash_b = "ef".repeat(32);

        let late = store.insert_stroke(&hash_a, &make_stroke(2, 300))?;
        let early = store.insert_stroke(&hash_a, &make_stroke(2, 100))?;
        let _other_page = store.insert_stroke(&hash_a, &make_stroke(3, 50))?;
        let _other_hash = store.insert_stroke(&hash_b, &make_stroke(2, 150))?;

        let page_two = store.strokes_for_page(&hash_a, 2)?;
        let ids: Vec<MarkId> = page_two.iter().map(|stroke| stroke.id).collect();
        assert_eq!(ids, vec![early, late]);

        let box_late = store.insert_box(&hash_a, &make_box(2, 300))?;
        let box_early = store.insert_box(&hash_a, &make_box(2, 100))?;
        let _box_other_page = store.insert_box(&hash_a, &make_box(4, 50))?;
        let _box_other_hash = store.insert_box(&hash_b, &make_box(2, 150))?;

        let boxes = store.boxes_for_page(&hash_a, 2)?;
        let box_ids: Vec<MarkId> = boxes.iter().map(|text_box| text_box.id).collect();
        assert_eq!(box_ids, vec![box_early, box_late]);

        assert!(store.strokes_for_page(&hash_a, 9)?.is_empty());
        assert!(store.boxes_for_page(&hash_b, 4)?.is_empty());
        Ok(())
    }

    #[test]
    fn invalid_marks_are_rejected_without_writing() -> TestResult {
        let dir = TempDir::new("invalid_marks")?;
        let db_path = dir.path().join("invalidmarks.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash = "12".repeat(32);

        let mut one_point = make_stroke(0, 1);
        one_point.points.truncate(1);
        assert!(matches!(
            store.insert_stroke(&hash, &one_point),
            Err(StoreError::Marks(crate::marks::MarksError::TooFewPoints { .. }))
        ));

        let mut fat = make_stroke(0, 1);
        fat.width = 40.0;
        assert!(matches!(
            store.insert_stroke(&hash, &fat),
            Err(StoreError::Marks(crate::marks::MarksError::StrokeWidth { .. }))
        ));

        let mut blank = make_box(0, 1);
        blank.text = "   ".to_owned();
        assert!(matches!(
            store.insert_box(&hash, &blank),
            Err(StoreError::Marks(crate::marks::MarksError::EmptyText { .. }))
        ));

        let mut inverted = make_box(0, 1);
        inverted.bbox.x1 = inverted.bbox.x0;
        assert!(matches!(
            store.insert_box(&hash, &inverted),
            Err(StoreError::Marks(crate::marks::MarksError::InvalidBox { .. }))
        ));

        let strokes: i64 =
            store
                .conn
                .query_row("SELECT COUNT(*) FROM ink_strokes", [], |row| row.get(0))?;
        let boxes: i64 =
            store
                .conn
                .query_row("SELECT COUNT(*) FROM text_boxes", [], |row| row.get(0))?;
        assert_eq!(strokes, 0);
        assert_eq!(boxes, 0);
        Ok(())
    }

    #[test]
    fn corrupt_mark_rows_are_typed_errors() -> TestResult {
        let dir = TempDir::new("corrupt")?;
        let db_path = dir.path().join("corrupt.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash = "34".repeat(32);

        let stroke_id = store.insert_stroke(&hash, &make_stroke(0, 1))?;
        store.conn.execute(
            "UPDATE ink_strokes SET points = 'not json' WHERE id = ?1",
            params![stroke_id],
        )?;
        assert!(matches!(
            store.strokes_for_page(&hash, 0),
            Err(StoreError::Marks(crate::marks::MarksError::Malformed(_)))
        ));

        store.conn.execute(
            "UPDATE ink_strokes SET points = '[{\"x\":1,\"y\":2}]', color = 'blue' WHERE id = ?1",
            params![stroke_id],
        )?;
        assert!(matches!(
            store.strokes_for_page(&hash, 0),
            Err(StoreError::Marks(crate::marks::MarksError::Malformed(_)))
        ));

        let box_id = store.insert_box(&hash, &make_box(0, 1))?;
        store.conn.execute(
            "UPDATE text_boxes SET color = '#zzzzzz' WHERE id = ?1",
            params![box_id],
        )?;
        assert!(matches!(
            store.boxes_for_page(&hash, 0),
            Err(StoreError::Marks(crate::marks::MarksError::Malformed(_)))
        ));
        Ok(())
    }

    #[test]
    fn hash_mismatch_warns_and_keeps_notes_readable() -> TestResult {
        let dir = TempDir::new("hash_warn")?;
        let pdf_path = dir.path().join("paper.pdf");
        let expected_sidecar = dir.path().join("paper.notes.sqlite");
        let original_hash: FileHash = "aa".repeat(32);
        let modified_hash: FileHash = "bb".repeat(32);

        let inserted_id = {
            let (mut store, warning) = Store::open_for_pdf(&pdf_path, &original_hash)?;
            assert!(warning.is_none());
            assert!(expected_sidecar.exists());
            store.insert(&make_note(
                &original_hash,
                0,
                NoteKind::Note,
                "important note",
                500,
                500,
            ))?
        };

        let (store, warning) = Store::open_for_pdf(&pdf_path, &modified_hash)?;
        assert_eq!(
            warning,
            Some(HashWarning {
                stored: original_hash.clone(),
                current: modified_hash,
            })
        );

        let notes = store.all_notes(&original_hash)?;
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, inserted_id);
        assert_eq!(notes[0].body, "important note");
        Ok(())
    }

    #[test]
    fn explain_query_plan_uses_idx_notes_file_page() -> TestResult {
        let dir = TempDir::new("query_plan")?;
        let db_path = dir.path().join("plan.notes.sqlite");
        let store = Store::open(&db_path)?;
        let hash = "55".repeat(32);

        let explain_sql = format!("EXPLAIN QUERY PLAN {NOTES_FOR_PAGE_SQL}");
        let mut stmt = store.conn.prepare(&explain_sql)?;
        let details: Vec<String> = stmt
            .query_map(params![hash, 0_i64], |row| row.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        assert!(
            details
                .iter()
                .any(|detail| detail.contains("idx_notes_file_page")),
            "expected idx_notes_file_page in query plan, got: {details:?}"
        );
        Ok(())
    }

    #[test]
    fn explain_query_plan_uses_mark_indexes() -> TestResult {
        let dir = TempDir::new("mark_plan")?;
        let db_path = dir.path().join("markplan.notes.sqlite");
        let store = Store::open(&db_path)?;
        let hash = "56".repeat(32);

        for (sql, index) in [
            (STROKES_FOR_PAGE_SQL, "idx_ink_file_page"),
            (BOXES_FOR_PAGE_SQL, "idx_boxes_file_page"),
            (RECTS_FOR_PAGE_SQL, "idx_rects_file_page"),
            (IMAGES_FOR_PAGE_SQL, "idx_images_file_page"),
        ] {
            let explain_sql = format!("EXPLAIN QUERY PLAN {sql}");
            let mut stmt = store.conn.prepare(&explain_sql)?;
            let details: Vec<String> = stmt
                .query_map(params![hash, 0_i64], |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            assert!(
                details.iter().any(|detail| detail.contains(index)),
                "expected {index} in query plan, got: {details:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn unknown_kind_in_database_returns_store_error() -> TestResult {
        let dir = TempDir::new("unknown_kind")?;
        let db_path = dir.path().join("bad_kind.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash = "66".repeat(32);

        let id = store.insert(&make_note(&hash, 0, NoteKind::Note, "body", 1, 1))?;
        store.conn.execute(
            "UPDATE notes SET kind = 'bogus' WHERE id = ?1",
            params![id],
        )?;

        let err = store.get(id);
        assert!(matches!(
            err,
            Err(StoreError::Model(ModelError::UnknownKind(ref s))) if s == "bogus"
        ));
        Ok(())
    }

    /// A real 2x2 RGBA PNG, used wherever a test needs image bytes.
    const PNG_RGBA_2X2_HEX: &str = "\
    89504e470d0a1a0a0000000d494844520000000200000002080600000072b60d\
    240000001749444154789c05c101010000008220a6f7dc402443550e43d30879\
    2e42a5360000000049454e44ae426082";

    fn bytes_from_hex(hex: &str) -> Vec<u8> {
        assert_eq!(hex.len() % 2, 0, "odd number of hex digits");
        (0..hex.len())
            .step_by(2)
            .map(|start| {
                u8::from_str_radix(&hex[start..start + 2], 16).expect("test hex is valid")
            })
            .collect()
    }

    fn png_bytes() -> Vec<u8> {
        bytes_from_hex(PNG_RGBA_2X2_HEX)
    }

    fn make_rect(page_index: usize, created_at: i64) -> RectMark {
        RectMark {
            id: 0,
            page_index,
            bbox: BBox {
                x0: 72.0,
                y0: 500.0,
                x1: 240.0,
                y1: 540.0,
            },
            color: DEFAULT_COVER_COLOR,
            created_at,
            updated_at: created_at,
        }
    }

    fn make_image(page_index: usize, created_at: i64) -> ImageMark {
        ImageMark {
            id: 0,
            page_index,
            bbox: BBox {
                x0: 100.0,
                y0: 200.0,
                x1: 300.0,
                y1: 400.0,
            },
            data: png_bytes(),
            created_at,
            updated_at: created_at,
        }
    }

    #[test]
    fn migrates_version_2_database_with_marks_to_version_3() -> TestResult {
        let dir = TempDir::new("migrate_v2")?;
        let db_path = dir.path().join("v2.notes.sqlite");
        let hash = "5a".repeat(32);

        // Build a database exactly as step 2 left it, with a stroke and a box in it.
        let (stroke_id, box_id) = {
            let conn = Connection::open(&db_path)?;
            conn.execute_batch(
                "CREATE TABLE meta (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                CREATE TABLE notes (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    file_hash TEXT NOT NULL,
                    page_index INTEGER NOT NULL,
                    word_index INTEGER NOT NULL,
                    line_index INTEGER NOT NULL,
                    bbox_x0 REAL NOT NULL,
                    bbox_y0 REAL NOT NULL,
                    bbox_x1 REAL NOT NULL,
                    bbox_y1 REAL NOT NULL,
                    word_text TEXT NOT NULL,
                    context_before TEXT NOT NULL,
                    context_after TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    tag TEXT,
                    body TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX idx_notes_file_page ON notes(file_hash, page_index);
                CREATE TABLE ink_strokes (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    file_hash TEXT NOT NULL,
                    page_index INTEGER NOT NULL,
                    points TEXT NOT NULL,
                    color TEXT NOT NULL,
                    width REAL NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX idx_ink_file_page ON ink_strokes(file_hash, page_index);
                CREATE TABLE text_boxes (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    file_hash TEXT NOT NULL,
                    page_index INTEGER NOT NULL,
                    bbox_x0 REAL NOT NULL,
                    bbox_y0 REAL NOT NULL,
                    bbox_x1 REAL NOT NULL,
                    bbox_y1 REAL NOT NULL,
                    text TEXT NOT NULL,
                    color TEXT NOT NULL,
                    font_size REAL NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX idx_boxes_file_page ON text_boxes(file_hash, page_index);",
            )?;
            conn.execute(
                "INSERT INTO ink_strokes
                    (file_hash, page_index, points, color, width, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    hash,
                    0_i64,
                    "[{\"x\":10,\"y\":20},{\"x\":30,\"y\":40}]",
                    "#102030",
                    2.0_f64,
                    1_700_000_000_i64,
                    1_700_000_005_i64,
                ],
            )?;
            let stroke_id = conn.last_insert_rowid();
            conn.execute(
                INSERT_BOX_SQL,
                params![
                    hash,
                    0_i64,
                    72.0_f64,
                    600.0_f64,
                    300.0_f64,
                    660.0_f64,
                    "written at version 2",
                    "#000000",
                    11.0_f64,
                    1_700_000_000_i64,
                    1_700_000_000_i64,
                ],
            )?;
            let box_id = conn.last_insert_rowid();
            conn.pragma_update(None, "user_version", 2_i64)?;
            (stroke_id, box_id)
        };

        let mut store = Store::open(&db_path)?;
        assert_eq!(store.schema_version()?, SCHEMA_VERSION);

        // Every row written at version 2 is still there, unchanged.
        let strokes = store.strokes_for_page(&hash, 0)?;
        assert_eq!(strokes.len(), 1);
        assert_eq!(strokes[0].id, stroke_id);
        assert_eq!(strokes[0].points.len(), 2);
        assert_eq!(strokes[0].color, [0x10, 0x20, 0x30]);
        assert_eq!(strokes[0].width, 2.0);
        assert_eq!(strokes[0].updated_at, 1_700_000_005);

        let boxes = store.boxes_for_page(&hash, 0)?;
        assert_eq!(boxes.len(), 1);
        assert_eq!(boxes[0].id, box_id);
        assert_eq!(boxes[0].text, "written at version 2");
        assert_eq!(boxes[0].font_size, 11.0);

        // The new tables are usable straight after the upgrade, next to the old marks.
        store.insert_rect(&hash, &make_rect(0, 2_000))?;
        store.insert_image(&hash, &make_image(0, 2_001))?;
        assert_eq!(store.rects_for_page(&hash, 0)?.len(), 1);
        assert_eq!(store.images_for_page(&hash, 0)?.len(), 1);

        // Reopening a version 3 database runs no migration and keeps everything.
        drop(store);
        let store = Store::open(&db_path)?;
        assert_eq!(store.schema_version()?, SCHEMA_VERSION);
        assert_eq!(store.strokes_for_page(&hash, 0)?.len(), 1);
        assert_eq!(store.boxes_for_page(&hash, 0)?.len(), 1);
        assert_eq!(store.rects_for_page(&hash, 0)?.len(), 1);
        assert_eq!(store.images_for_page(&hash, 0)?.len(), 1);
        Ok(())
    }

    #[test]
    fn rect_crud_round_trip() -> TestResult {
        let dir = TempDir::new("rect_crud")?;
        let db_path = dir.path().join("rects.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash = "3c".repeat(32);

        let rect = make_rect(2, 1_800);
        let id = store.insert_rect(&hash, &rect)?;

        let loaded = store.rects_for_page(&hash, 2)?;
        assert_eq!(loaded.len(), 1);
        let mut loaded = loaded.into_iter().next().ok_or("rect missing")?;
        assert_eq!(loaded.id, id);
        assert_eq!(loaded.page_index, 2);
        assert_eq!(loaded.bbox, rect.bbox);
        assert_eq!(loaded.color, DEFAULT_COVER_COLOR);
        assert_eq!(loaded.created_at, 1_800);
        assert_eq!(loaded.updated_at, 1_800);

        // The colour goes to disk as the documented #rrggbb text.
        let stored: String = store.conn.query_row(
            "SELECT color FROM rect_marks WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )?;
        assert_eq!(stored, "#ffffff");

        loaded.color = [0x00, 0x10, 0xff];
        loaded.bbox.y1 = 560.0;
        loaded.updated_at = 1_900;
        store.update_rect(&loaded)?;

        let reloaded = store.rects_for_page(&hash, 2)?;
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].color, [0x00, 0x10, 0xff]);
        assert_eq!(reloaded[0].bbox.y1, 560.0);
        assert_eq!(reloaded[0].created_at, 1_800);
        assert_eq!(reloaded[0].updated_at, 1_900);

        assert!(store.delete_rect(id)?);
        assert!(store.rects_for_page(&hash, 2)?.is_empty());
        assert!(!store.delete_rect(id)?);

        let mut ghost = make_rect(0, 1);
        ghost.id = 999_999;
        assert!(matches!(
            store.update_rect(&ghost),
            Err(StoreError::MarkNotFound(999_999))
        ));
        Ok(())
    }

    #[test]
    fn image_crud_round_trip_preserves_bytes() -> TestResult {
        let dir = TempDir::new("image_crud")?;
        let db_path = dir.path().join("images.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash = "4d".repeat(32);

        let image = make_image(1, 1_850);
        let id = store.insert_image(&hash, &image)?;

        let loaded = store.images_for_page(&hash, 1)?;
        assert_eq!(loaded.len(), 1);
        let mut loaded = loaded.into_iter().next().ok_or("image missing")?;
        assert_eq!(loaded.id, id);
        assert_eq!(loaded.page_index, 1);
        assert_eq!(loaded.bbox, image.bbox);
        assert_eq!(loaded.data, image.data, "image bytes must be bit-identical");
        assert_eq!(loaded.created_at, 1_850);

        // The bytes are a BLOB on disk, not text.
        let kind: String = store.conn.query_row(
            "SELECT typeof(data) FROM image_marks WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )?;
        assert_eq!(kind, "blob");

        // Replacing the picture is an update, and a JPEG header is a different picture.
        let jpeg_header = vec![0xff_u8, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46];
        loaded.data = jpeg_header.clone();
        loaded.bbox.x1 = 320.0;
        loaded.updated_at = 1_950;
        store.update_image(&loaded)?;

        let reloaded = store.images_for_page(&hash, 1)?;
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].data, jpeg_header);
        assert_eq!(reloaded[0].bbox.x1, 320.0);
        assert_eq!(reloaded[0].created_at, 1_850);
        assert_eq!(reloaded[0].updated_at, 1_950);

        assert!(store.delete_image(id)?);
        assert!(store.images_for_page(&hash, 1)?.is_empty());
        assert!(!store.delete_image(id)?);

        let mut ghost = make_image(0, 1);
        ghost.id = 999_998;
        assert!(matches!(
            store.update_image(&ghost),
            Err(StoreError::MarkNotFound(999_998))
        ));
        Ok(())
    }

    #[test]
    fn rects_and_images_filter_by_hash_and_page() -> TestResult {
        let dir = TempDir::new("rect_image_pages")?;
        let db_path = dir.path().join("rectimages.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash_a = "6e".repeat(32);
        let hash_b = "7f".repeat(32);

        let late = store.insert_rect(&hash_a, &make_rect(2, 300))?;
        let early = store.insert_rect(&hash_a, &make_rect(2, 100))?;
        let _rect_other_page = store.insert_rect(&hash_a, &make_rect(3, 50))?;
        let _rect_other_hash = store.insert_rect(&hash_b, &make_rect(2, 150))?;

        let rects = store.rects_for_page(&hash_a, 2)?;
        let ids: Vec<MarkId> = rects.iter().map(|rect| rect.id).collect();
        assert_eq!(ids, vec![early, late]);

        let image_late = store.insert_image(&hash_a, &make_image(2, 300))?;
        let image_early = store.insert_image(&hash_a, &make_image(2, 100))?;
        let _image_other_page = store.insert_image(&hash_a, &make_image(4, 50))?;
        let _image_other_hash = store.insert_image(&hash_b, &make_image(2, 150))?;

        let images = store.images_for_page(&hash_a, 2)?;
        let image_ids: Vec<MarkId> = images.iter().map(|image| image.id).collect();
        assert_eq!(image_ids, vec![image_early, image_late]);

        assert!(store.rects_for_page(&hash_a, 9)?.is_empty());
        assert!(store.images_for_page(&hash_b, 4)?.is_empty());
        Ok(())
    }

    #[test]
    fn invalid_rect_and_image_are_rejected_without_writing() -> TestResult {
        let dir = TempDir::new("invalid_layers")?;
        let db_path = dir.path().join("invalidlayers.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash = "8a".repeat(32);

        let mut flat = make_rect(0, 1);
        flat.bbox.x1 = flat.bbox.x0;
        assert!(matches!(
            store.insert_rect(&hash, &flat),
            Err(StoreError::Marks(crate::marks::MarksError::DegenerateBox { .. }))
        ));

        let mut huge = make_image(0, 1);
        huge.data.resize(MAX_IMAGE_BYTES + 1, 0);
        assert!(matches!(
            store.insert_image(&hash, &huge),
            Err(StoreError::Marks(crate::marks::MarksError::ImageTooLarge { .. }))
        ));

        let mut gif = make_image(0, 1);
        gif.data = b"GIF89a, not a PNG or a JPEG".to_vec();
        assert!(matches!(
            store.insert_image(&hash, &gif),
            Err(StoreError::Marks(crate::marks::MarksError::InvalidImage { .. }))
        ));

        let mut empty = make_image(0, 1);
        empty.data.clear();
        assert!(matches!(
            store.insert_image(&hash, &empty),
            Err(StoreError::Marks(crate::marks::MarksError::EmptyImage { .. }))
        ));

        let mut off_page = make_image(0, 1);
        off_page.bbox.y1 = f32::NAN;
        assert!(matches!(
            store.insert_image(&hash, &off_page),
            Err(StoreError::Marks(crate::marks::MarksError::NonFinite { .. }))
        ));

        let rects: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM rect_marks", [], |row| row.get(0))?;
        let images: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM image_marks", [], |row| row.get(0))?;
        assert_eq!(rects, 0);
        assert_eq!(images, 0);
        Ok(())
    }


    #[test]
    fn rekey_moves_every_kind_of_mark_to_the_new_hash() -> TestResult {
        let dir = TempDir::new("rekey")?;
        let mut store = Store::open(&dir.path().join("notes.sqlite"))?;
        let old = "a".repeat(64);
        let new = "b".repeat(64);

        let note = make_note(&old, 0, NoteKind::Highlight, "kept through a write", 1_700_000_000, 1_700_000_000);
        store.insert(&note)?;
        store.insert_stroke(
            &old,
            &InkStroke {
                id: 0,
                page_index: 0,
                points: vec![MarkPoint { x: 1.0, y: 2.0 }, MarkPoint { x: 3.0, y: 4.0 }],
                color: [0x11, 0x22, 0x33],
                width: 2.0,
                kind: StrokeKind::Pen,
                alpha: 1.0,
                created_at: 1_700_000_000,
                updated_at: 1_700_000_000,
            },
        )?;

        let moved = store.rekey(&old, &new)?;
        assert_eq!(moved, 2, "the note and the stroke both moved");
        assert!(store.all_notes(&old)?.is_empty(), "nothing is left under the old hash");
        assert_eq!(store.all_notes(&new)?.len(), 1, "the note is under the new hash");
        assert_eq!(store.strokes_for_page(&new, 0)?.len(), 1, "the stroke came with it");

        assert_eq!(store.rekey(&new, &new)?, 0, "the same hash is a no-op");
        Ok(())
    }

    #[test]
    fn a_rekey_records_the_new_hash_so_the_warning_does_not_come_back() -> TestResult {
        let dir = TempDir::new("rekey_meta")?;
        // The PDF itself is never read by the store: a path is enough to place the
        // sidecar and to compare hashes, which is exactly the pair under test.
        let pdf = dir.path().join("Local Cardiac Examination v1.pdf");
        let old = "c".repeat(64);
        let new = "d".repeat(64);

        let (mut store, warning) = Store::open_for_pdf(&pdf, &old)?;
        assert!(warning.is_none(), "a fresh sidecar has nothing to warn about");
        let note = make_note(&old, 0, NoteKind::Highlight, "kept through a replacement", 1_700_000_000, 1_700_000_000);
        store.insert(&note)?;

        assert_eq!(store.rekey(&old, &new)?, 1, "the note moved");
        assert_eq!(store.recorded_hash()?.as_deref(), Some(new.as_str()), "the meta hash followed the rows");
        assert_eq!(store.all_notes(&new)?.len(), 1, "the note is readable under the new hash");
        drop(store);

        let (reopened, warning) = Store::open_for_pdf(&pdf, &new)?;
        assert!(
            warning.is_none(),
            "the warning must not fire again once the marks and the hash agree: {warning:?}"
        );
        assert_eq!(reopened.all_notes(&new)?.len(), 1);
        Ok(())
    }

    #[test]
    fn a_rekey_merges_into_rows_already_filed_under_the_new_hash() -> TestResult {
        let dir = TempDir::new("rekey_merge")?;
        let mut store = Store::open(&dir.path().join("notes.sqlite"))?;
        let old = "e".repeat(64);
        let new = "f".repeat(64);

        // A note written after the file was replaced is filed under the new hash
        // already; the old version's note is still under the old one.
        let before = make_note(&old, 0, NoteKind::Highlight, "from the first version", 1_700_000_000, 1_700_000_000);
        let after = make_note(&new, 0, NoteKind::Note, "written on the second version", 1_700_000_100, 1_700_000_100);
        let before_id = store.insert(&before)?;
        let after_id = store.insert(&after)?;
        store.insert_stroke(
            &old,
            &InkStroke {
                id: 0,
                page_index: 0,
                points: vec![MarkPoint { x: 1.0, y: 2.0 }, MarkPoint { x: 3.0, y: 4.0 }],
                color: [0x11, 0x22, 0x33],
                width: 2.0,
                kind: StrokeKind::Pen,
                alpha: 1.0,
                created_at: 1_700_000_000,
                updated_at: 1_700_000_000,
            },
        )?;

        assert_eq!(store.mark_counts(&new)?.total(), 1, "one note is already there");
        let moved = store.rekey(&old, &new)?;
        assert_eq!(moved, 2, "the note and the stroke moved");

        let counts = store.mark_counts(&new)?;
        assert_eq!(counts.notes, 2, "the moved note joins the one already there");
        assert_eq!(counts.strokes, 1);
        assert_eq!(store.mark_counts(&old)?.total(), 0, "nothing is left under the old hash");

        let merged = store.all_notes(&new)?;
        assert_eq!(merged.len(), 2);
        let ids: Vec<NoteId> = merged.iter().map(|note| note.id).collect();
        assert!(ids.contains(&before_id) && ids.contains(&after_id), "both rows kept their own id");
        let bodies: Vec<&str> = merged.iter().map(|note| note.body.as_str()).collect();
        assert!(bodies.contains(&"from the first version") && bodies.contains(&"written on the second version"));
        Ok(())
    }

    #[test]
    fn corrupt_rect_and_image_rows_are_typed_errors() -> TestResult {
        let dir = TempDir::new("corrupt_layers")?;
        let db_path = dir.path().join("corruptlayers.notes.sqlite");
        let mut store = Store::open(&db_path)?;
        let hash = "9b".repeat(32);

        let rect_id = store.insert_rect(&hash, &make_rect(0, 1))?;
        store.conn.execute(
            "UPDATE rect_marks SET color = 'white' WHERE id = ?1",
            params![rect_id],
        )?;
        assert!(matches!(
            store.rects_for_page(&hash, 0),
            Err(StoreError::Marks(crate::marks::MarksError::Malformed(_)))
        ));

        let image_id = store.insert_image(&hash, &make_image(0, 1))?;
        store.conn.execute(
            "UPDATE image_marks SET data = X'00' WHERE id = ?1",
            params![image_id],
        )?;
        assert!(matches!(
            store.images_for_page(&hash, 0),
            Err(StoreError::Marks(crate::marks::MarksError::InvalidImage { .. }))
        ));
        Ok(())
    }
}
