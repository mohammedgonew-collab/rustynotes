//! A restorable copy of every file, taken before the app writes to it.
//!
//! Every operation that rewrites a handout - the text edits, the picture edits and
//! all six page tools - passes through [`commit_temp`] or [`replace_file`] on its way
//! to the disk. That one gate takes a copy of the file as it was, once per editing
//! session, before the first byte of the result replaces it. If the copy cannot be
//! made, the gate returns an error and the write does not happen: a file is never
//! changed without a copy of what it was.
//!
//! # Where the copies live
//!
//! In the app's own data folder, never beside the handouts: the folder he reads from
//! is a synced Drive folder and must not fill with stray files. The layout is
//!
//! ```text
//! <data>/versions/<stem>-<path digest>/source.txt
//!                                      /20261222T234107Z__0001__Cardio-Lecture-3.pdf
//!                                      /20261222T234107Z__0001__Cardio-Lecture-3.pdf.sha256
//! ```
//!
//! One folder per file, named after the file and a digest of its full path so two
//! handouts with the same name in different modules never collide. Each copy is named
//! after the moment it was taken (UTC) and the file it came from, so a folder listing
//! reads as a short history of that handout. `source.txt` holds the path the copies
//! belong to, which is how a handout that was deleted or moved can still be found.
//!
//! # How many are kept
//!
//! The newest [`Policy::keep_per_file`] copies of a file (five by default), and never
//! more than [`Policy::store_limit_bytes`] in total (256 MiB by default). Older copies
//! are deleted oldest first, across all files, to stay under the cap. The newest copy
//! of every file is always kept, even when it alone is bigger than the cap: dropping
//! it would leave that handout with no protection at all.
//!
//! # When the disk is full
//!
//! A copy is written to a temporary name in the store and only renamed into place once
//! it is complete and flushed to the disk. A write that fails part way - no space left,
//! a read-only folder, a file that vanished mid-copy - removes the partial copy and
//! fails the whole operation. The handout is left exactly as it was, and the error
//! names the reason.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

use crate::pdf::compress::Snapshot;

/// How many copies of one file are kept by default.
pub const DEFAULT_KEEP_PER_FILE: usize = 5;

/// How much room the whole store may take by default, in bytes (256 MiB).
pub const DEFAULT_STORE_LIMIT_BYTES: u64 = 256 * 1024 * 1024;

/// The longest original file name a copy carries, before the extension.
const MAX_NAME_CHARS: usize = 120;

/// What a copy of a notes database is called, so a folder listing tells the two
/// halves of a version apart.
const NOTES_SUFFIX: &str = ".notes.sqlite";

/// The environment variable that moves the store somewhere else, for tests and for
/// anyone who wants the copies on another disk.
const DATA_DIR_ENV: &str = "RUSTYNOTES_DATA_DIR";

/// How many copies of a file are kept, and how big the store may get.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// Copies kept per file, newest first. At least one is always kept.
    pub keep_per_file: usize,
    /// Total bytes the store may hold across every file.
    pub store_limit_bytes: u64,
}

impl Policy {
    /// Five copies per file, 256 MiB in total.
    pub const DEFAULT: Self = Self {
        keep_per_file: DEFAULT_KEEP_PER_FILE,
        store_limit_bytes: DEFAULT_STORE_LIMIT_BYTES,
    };
}

impl Default for Policy {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Why a copy could not be kept, or a copy could not be put back.
///
/// Every message ends with what happened to the file, because these strings are what
/// the window shows when an edit is refused.
#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    /// The copy could not be made, so the write did not happen.
    #[error(
        "could not keep a copy of \"{file}\" before changing it: {source}. \
         The file was not changed."
    )]
    Copy {
        /// The file that was about to be written.
        file: String,
        /// Why the copy failed.
        source: io::Error,
    },
    /// The result could not be put in place.
    #[error("could not write \"{file}\": {source}")]
    Write {
        /// The file that was being written.
        file: String,
        /// Why the write failed.
        source: io::Error,
    },
    /// A kept copy could not be read back.
    #[error("could not read the kept copy of \"{file}\": {source}")]
    Read {
        /// The file the copy belongs to.
        file: String,
        /// Why the copy could not be read.
        source: io::Error,
    },
    /// The named copy is not in the store for this file.
    #[error("\"{file}\" has no kept copy called \"{version}\"")]
    NoSuchVersion {
        /// The file the copy was asked for.
        file: String,
        /// The copy name that was asked for.
        version: String,
    },
    /// The copy was put back but does not match what was kept, so it was not used.
    ///
    /// Every one of these is raised before anything is written.
    #[error("the kept copy of \"{file}\" did not match ({problem}). The file was left as it was.")]
    Verification {
        /// The file the copy belongs to.
        file: String,
        /// What did not match.
        problem: String,
    },
    /// The copy was put in place, and the read-back disagrees with it.
    ///
    /// This is the one restore failure where the file has already changed: the copy
    /// replaced it and then failed a check. The state from before the restore was kept
    /// as its own version, so the restore can still be undone; the message says which
    /// version that is, because that id is the only way back.
    #[error(
        "the copy of \"{file}\" was put in place but did not read back correctly \
         ({problem}). The state before the restore is kept as version \"{previous}\"."
    )]
    VerificationAfterWrite {
        /// The file that was written.
        file: String,
        /// What did not match.
        problem: String,
        /// The version holding the state from before the restore.
        previous: String,
    },
    /// The same, for a file that was not there to keep a copy of.
    #[error(
        "the copy of \"{file}\" was put in place but did not read back correctly \
         ({problem}). There was no earlier state to keep."
    )]
    VerificationAfterWriteUnkept {
        /// The file that was written.
        file: String,
        /// What did not match.
        problem: String,
    },
}

/// One kept copy of a file.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Version {
    /// The copy's name in the store, which is what [`restore`] takes.
    pub id: String,
    /// The name of the file this is a copy of.
    pub file_name: String,
    /// The full path of the copy on disk.
    pub path: String,
    /// When the copy was taken, as `2026-12-22T23:41:07Z` (UTC).
    pub taken_at: String,
    /// The same moment in Unix seconds, for showing in local time.
    pub taken_at_unix: u64,
    /// How many bytes the copy holds.
    pub bytes: u64,
    /// The SHA-256 of the copy as recorded when it was taken, when that record is
    /// still there.
    pub digest: Option<String>,
    /// The copy of the notes database that belongs to this version, when the document
    /// had one at the moment the version was taken.
    ///
    /// A handout's notes, ink, text boxes, covers and placed pictures live in a
    /// database beside it. They are kept and put back with the PDF, so a version is
    /// always a whole document and not a page with its notes torn out.
    pub notes: Option<NotesCopy>,
    /// Pages in the document when the copy was taken, when the copy could be read as a
    /// PDF. `None` for a copy of something that is not a readable PDF, and for copies
    /// taken before this was recorded.
    pub pages: Option<u32>,
    /// Rows in the notes database when the copy was taken, when there was a database to
    /// count. `None` when the document had no notes, and for older copies.
    pub notes_count: Option<u32>,
}

/// The copy of a document's notes database that belongs to one version.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct NotesCopy {
    /// The copy's name in the store.
    pub id: String,
    /// The full path of the copy on disk.
    pub path: String,
    /// How many bytes the copy holds.
    pub bytes: u64,
    /// The SHA-256 recorded when it was taken, when that record is still there.
    pub digest: Option<String>,
}

/// What a restore did.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RestoreReport {
    /// The file that was put back.
    pub file: String,
    /// The copy that was put back.
    pub version: Version,
    /// A copy of what the file held before the restore, so the restore itself can be
    /// undone. `None` when there was no file to replace.
    pub previous: Option<Version>,
    /// Bytes written.
    pub bytes: u64,
    /// SHA-256 of the file as it now stands on disk.
    pub digest: String,
    /// What the restored file holds, in one line.
    pub structure: String,
    /// The notes database that went back with it, when the version had one.
    pub notes: Option<NotesCopy>,
    /// The checks that passed, in the order they ran.
    pub checks: Vec<String>,
}

/// The store's process-wide state: where it lives, what it keeps, and which files have
/// already been copied in this editing session.
struct State {
    root: Option<PathBuf>,
    policy: Policy,
    session: u64,
    /// Files already copied aside in this session, as absolute paths.
    taken: HashSet<PathBuf>,
}

impl State {
    fn new() -> Self {
        Self {
            root: None,
            policy: Policy::DEFAULT,
            session: 0,
            taken: HashSet::new(),
        }
    }
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn state() -> MutexGuard<'static, State> {
    let mutex = STATE.get_or_init(|| Mutex::new(State::new()));
    // A panic elsewhere must not disarm the safety net: take the state back rather
    // than turning every later write into a lock error.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Points the store at the app's own data folder.
///
/// The app calls this once at startup with its data folder plus `versions`. Nothing is
/// created here; the first copy makes the folder. A store that cannot be created shows
/// up as a refused write with the reason, never as a silent skip.
pub fn configure(root: impl Into<PathBuf>) {
    state().root = Some(root.into());
}

/// Replaces the retention rule. The app keeps [`Policy::DEFAULT`].
pub fn configure_policy(policy: Policy) {
    state().policy = policy;
}

/// The folder the copies live in: the configured one, or the platform's own place for
/// this app's data.
#[must_use]
pub fn root() -> PathBuf {
    if let Some(root) = state().root.clone() {
        return root;
    }
    default_root()
}

/// The retention rule in force.
#[must_use]
pub fn policy() -> Policy {
    state().policy
}

/// Starts a new editing session: the next write to a file takes a fresh copy of it,
/// even if that file was copied earlier in the previous session.
///
/// [`crate::app::Session::open`] calls this, so one session is one opened document.
pub fn begin_session() {
    let mut state = state();
    state.session = state.session.wrapping_add(1);
    state.taken.clear();
}

/// The number of the editing session in force.
#[must_use]
pub fn session() -> u64 {
    state().session
}

/// Keeps a copy of `target` unless one was already kept in this session.
///
/// Call this before writing a file in place. A file that does not exist yet has
/// nothing to lose, so it returns `Ok(None)` and the write goes ahead.
///
/// # Errors
///
/// Returns [`BackupError::Copy`] when the copy cannot be made. The caller must then
/// leave the file alone.
pub fn guard(target: &Path) -> Result<Option<Version>, BackupError> {
    if !target.is_file() {
        return Ok(None);
    }
    let absolute = absolute_path(target);
    let mut state = state();
    if state.taken.contains(&absolute) {
        return Ok(None);
    }
    let version = take_copy(&mut state, target, &absolute)?;
    state.taken.insert(absolute);
    Ok(Some(version))
}

/// Keeps a copy of `target` and then puts `temp` in its place with one rename.
///
/// This is the gate every page tool and every picture edit goes through: the copy is
/// made before the result replaces the original, and a copy that cannot be made fails
/// the operation with the temp file thrown away.
///
/// # Errors
///
/// Returns [`BackupError::Copy`] when the copy cannot be made (nothing is renamed), or
/// [`BackupError::Write`] when the rename fails.
pub fn commit_temp(temp: &Path, target: &Path) -> Result<Option<Version>, BackupError> {
    let kept = guard(target)?;
    fs::rename(temp, target).map_err(|source| BackupError::Write {
        file: display(target),
        source,
    })?;
    Ok(kept)
}

/// Keeps a copy of `target` and then writes `bytes` over it, through a temporary file
/// in the same folder so a half-written file is never left behind.
///
/// This is the gate the text edits go through: they build the new document in memory
/// and hand it here.
///
/// # Errors
///
/// Returns [`BackupError::Copy`] when the copy cannot be made (nothing is written), or
/// [`BackupError::Write`] when the write fails.
pub fn replace_file(target: &Path, bytes: &[u8]) -> Result<Option<Version>, BackupError> {
    let kept = guard(target)?;
    write_atomic(target, bytes).map_err(|source| BackupError::Write {
        file: display(target),
        source,
    })?;
    Ok(kept)
}

/// The copies kept for `path`, newest first.
///
/// # Errors
///
/// Returns [`BackupError::Read`] when the store cannot be listed.
pub fn versions_for(path: &Path) -> Result<Vec<Version>, BackupError> {
    let absolute = absolute_path(path);
    let root = root();
    let dir = locate(&root, &absolute).unwrap_or_else(|| dir_for(&root, &absolute));
    list_versions(&dir).map_err(|source| BackupError::Read {
        file: display(path),
        source,
    })
}

/// Puts a kept copy back over `path`, and proves it landed.
///
/// The file as it stands is copied aside first, so a restore can itself be undone. The
/// copy is checked against the digest recorded when it was taken, and the file is read
/// back afterwards and compared with the copy both byte for byte and with the same
/// structural check the compress module uses: page count, every page box and rotation,
/// the annotations on each page, the form fields, the fonts and the pictures.
///
/// A file that was deleted can be restored this way too; the copy carries the path it
/// came from.
///
/// The notes database that belongs to the version goes back with it, so the notes, ink,
/// boxes, covers and pictures the version was taken with are the ones the page comes
/// back with. That database is checked with SQLite's own `PRAGMA integrity_check`
/// instead of the structural check, before and after it is put in place. A version
/// taken before the document had a notes database leaves the one there now alone:
/// deleting notes to make a restore look tidy is worse than keeping notes that may not
/// match.
///
/// # Errors
///
/// Returns [`BackupError::NoSuchVersion`] when no such copy is kept,
/// [`BackupError::Read`] when a copy cannot be read, and [`BackupError::Verification`]
/// when the copy or the result does not match what was kept.
pub fn restore(path: &Path, version_id: &str) -> Result<RestoreReport, BackupError> {
    let absolute = absolute_path(path);
    let mut state = state();
    let root = state.root.clone().unwrap_or_else(default_root);
    let dir = locate(&root, &absolute).unwrap_or_else(|| dir_for(&root, &absolute));
    let version = find_version(&dir, version_id, path)?;

    // 1. The copy on disk is what was recorded when it was taken.
    let bytes = fs::read(&version.path).map_err(|source| BackupError::Read {
        file: display(path),
        source,
    })?;
    let mut checks = Vec::new();
    let recorded = match &version.digest {
        Some(digest) => {
            let actual = sha256_hex(&bytes);
            if actual != *digest {
                return Err(BackupError::Verification {
                    file: display(path),
                    problem: format!(
                        "the kept copy reads as {actual} but was recorded as {digest}, so it has \
                         been damaged since it was taken"
                    ),
                });
            }
            checks.push(format!(
                "the kept copy matches its recorded SHA-256 ({digest})"
            ));
            digest.clone()
        }
        None => {
            checks.push(
                "the kept copy has no recorded SHA-256, so it is checked by reading it back"
                    .to_string(),
            );
            sha256_hex(&bytes)
        }
    };

    // 2. The copy is a PDF this crate can read, and its structure is noted.
    let want = Snapshot::of_bytes(&bytes).map_err(|problem| BackupError::Verification {
        file: display(path),
        problem: format!("the kept copy could not be read as a PDF: {problem}"),
    })?;

    // 2b. The notes copy that belongs to this version is intact and readable.
    let notes_target = crate::store::sidecar_path(path).ok();
    let notes_bytes = match (&version.notes, &notes_target) {
        (Some(notes), Some(_)) => {
            let notes_bytes = fs::read(&notes.path).map_err(|source| BackupError::Read {
                file: display(Path::new(&notes.path)),
                source,
            })?;
            let recorded = match &notes.digest {
                Some(digest) => {
                    let actual = sha256_hex(&notes_bytes);
                    if actual != *digest {
                        return Err(BackupError::Verification {
                            file: display(path),
                            problem: format!(
                                "the kept copy of the notes reads as {actual} but was recorded \
                                 as {digest}, so it has been damaged since it was taken"
                            ),
                        });
                    }
                    digest.clone()
                }
                None => sha256_hex(&notes_bytes),
            };
            if let Err(problem) = check_database(Path::new(&notes.path)) {
                return Err(BackupError::Verification {
                    file: display(path),
                    problem: format!(
                        "the kept copy of the notes is not a sound database: {problem}"
                    ),
                });
            }
            checks.push(
                "the kept notes database matches its recorded SHA-256 and passes SQLite's \
                 integrity check"
                    .to_string(),
            );
            Some((notes_bytes, recorded))
        }
        _ => None,
    };

    // 3. Whatever is there now is copied aside first, so the restore is undoable.
    let previous = if path.is_file() {
        Some(take_copy(&mut state, path, &absolute)?)
    } else {
        None
    };

    // From here on the file has been replaced, so a failed check is not "nothing was
    // written": it says what was kept, and names it, because that version is the only
    // way back to the state the restore replaced.
    let kept = previous.as_ref().map(|version| version.id.clone());
    let after_write = |problem: String| match &kept {
        Some(previous) => BackupError::VerificationAfterWrite {
            file: display(path),
            problem,
            previous: previous.clone(),
        },
        None => BackupError::VerificationAfterWriteUnkept {
            file: display(path),
            problem,
        },
    };

    // 4. The copy goes in through a temporary file and one rename.
    write_atomic(path, &bytes).map_err(|source| BackupError::Write {
        file: display(path),
        source,
    })?;

    // 4b. The notes go back the same way, into the database beside the document.
    let mut notes_restored = None;
    if let (Some((notes_bytes, recorded)), Some(target)) = (&notes_bytes, &notes_target) {
        write_atomic(target, notes_bytes).map_err(|source| BackupError::Write {
            file: display(target),
            source,
        })?;
        // A journal left by the file this replaced must never be replayed onto it.
        clear_journal(target);
        let written = fs::read(target).map_err(|source| BackupError::Read {
            file: display(target),
            source,
        })?;
        let digest = sha256_hex(&written);
        if digest != *recorded {
            return Err(after_write(format!(
                "the notes on disk read as {digest} instead of {recorded}"
            )));
        }
        if let Err(problem) = check_database(target) {
            return Err(after_write(format!(
                "the restored notes database is not sound: {problem}"
            )));
        }
        checks.push(format!(
            "the notes database on disk matches the kept copy ({digest}) and passes \
             SQLite's integrity check"
        ));
        notes_restored = version.notes.clone();
    }

    // 5. Read it back and prove it landed.
    let written = fs::read(path).map_err(|source| BackupError::Read {
        file: display(path),
        source,
    })?;
    let digest = sha256_hex(&written);
    if digest != recorded {
        return Err(after_write(format!(
            "the file on disk reads as {digest} instead of {recorded}"
        )));
    }
    checks.push("the file on disk matches the kept copy byte for byte".to_string());
    let got = Snapshot::of_bytes(&written)
        .map_err(|problem| after_write(format!("the restored file could not be read as a PDF: {problem}")))?;
    if let Some(problem) = want.difference(&got) {
        return Err(after_write(problem));
    }
    checks.push(format!("the structure is the same: {}", got.summary()));

    // 6. An edit after the restore gets its own copy of the restored state.
    state.taken.remove(&absolute);

    Ok(RestoreReport {
        file: display(path),
        version,
        previous,
        bytes: bytes.len() as u64,
        digest,
        structure: got.summary(),
        notes: notes_restored,
        checks,
    })
}

// ---------------------------------------------------------------------------
// Taking a copy
// ---------------------------------------------------------------------------

/// Copies `source` into the store for `absolute` and enforces the retention rule.
fn take_copy(state: &mut State, source: &Path, absolute: &Path) -> Result<Version, BackupError> {
    let root = state.root.clone().unwrap_or_else(default_root);
    let dir = dir_for(&root, absolute);
    let name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document.pdf".to_string());

    // Make room in the store before the copy, so a full store does not stop a copy that
    // would fit once the oldest copies are gone.
    let _ = prune(state, &root, None);

    fs::create_dir_all(&dir).map_err(|source| BackupError::Copy {
        file: name.clone(),
        source,
    })?;
    write_source_note(&dir, absolute).map_err(|source| BackupError::Copy {
        file: name.clone(),
        source,
    })?;

    let taken_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let stamp = stamp_for(taken_at);
    let seq = next_sequence(&dir, &stamp).map_err(|source| BackupError::Copy {
        file: name.clone(),
        source,
    })?;
    let id = format!("{stamp}__{seq:04}__{}", shorten(&name));

    let (path, digest) = copy_streaming(source, &dir, &id).map_err(|source| BackupError::Copy {
        file: name.clone(),
        source,
    })?;
    let bytes = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    let pages = page_count_of(&path);

    // The notes travel with the page: a copy of the document that leaves the notes
    // behind would put back a page whose annotations belong to another version.
    //
    // This copy is of the database file as it lies between statements, with no
    // transaction open, and it is complete only because the app runs SQLite in its
    // rollback-journal mode (`delete`). If the notes database is ever moved to WAL,
    // this must checkpoint first: a WAL database's committed rows can still be sitting
    // in the `-wal` file, so copying the database file alone would keep a version of a
    // state that never existed, and restoring it would lose notes the user had saved.
    // That is the failure this comment exists to stop, not the cost of a checkpoint.
    let notes = match notes_database(absolute) {
        Some(database) => {
            let notes_name = database
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| format!("document{NOTES_SUFFIX}"));
            let notes_id = format!("{stamp}__{seq:04}__{}", shorten(&notes_name));
            let (notes_path, notes_digest) =
                copy_streaming(&database, &dir, &notes_id).map_err(|source| BackupError::Copy {
                    file: notes_name.clone(),
                    source,
                })?;
            let notes_bytes = fs::metadata(&notes_path)
                .map(|meta| meta.len())
                .unwrap_or(0);
            Some(NotesCopy {
                id: notes_id,
                path: notes_path.to_string_lossy().into_owned(),
                bytes: notes_bytes,
                digest: Some(notes_digest),
            })
        }
        None => None,
    };

    let notes_count = notes
        .as_ref()
        .and_then(|notes| notes_count_of(Path::new(&notes.path)));

    // What the version holds, written beside it so a list can show it without
    // opening the copies. A store that cannot record this has not kept the version
    // properly, so the write it was protecting does not happen either.
    write_meta(&dir, &id, pages, notes_count).map_err(|source| BackupError::Copy {
        file: name.clone(),
        source,
    })?;

    let _ = prune(state, &root, None);

    Ok(Version {
        id,
        file_name: name,
        path: path.to_string_lossy().into_owned(),
        taken_at: iso_for(taken_at),
        taken_at_unix: taken_at,
        bytes,
        digest: Some(digest),
        notes,
        pages,
        notes_count,
    })
}

/// Pages in a copied document, when the copy can be read as a PDF.
fn page_count_of(path: &Path) -> Option<u32> {
    let bytes = fs::read(path).ok()?;
    let snapshot = Snapshot::of_bytes(&bytes).ok()?;
    u32::try_from(snapshot.pages()).ok()
}

/// Rows in a copied notes database, when there is a database to count.
fn notes_count_of(path: &Path) -> Option<u32> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let count: i64 = conn
        .query_row("SELECT count(*) FROM notes", [], |row| row.get(0))
        .ok()?;
    u32::try_from(count).ok()
}

/// Records what a version holds, beside the copy: `pages=` and `notes=`, one per line.
///
/// A plain file rather than a field in the name: the name is the one thing a person
/// reads in a folder listing, and it is already carrying a stamp, a sequence and the
/// original name. A version without this file still lists and still restores; it just
/// says nothing about its size in pages.
fn write_meta(dir: &Path, id: &str, pages: Option<u32>, notes: Option<u32>) -> io::Result<()> {
    let mut text = String::new();
    if let Some(pages) = pages {
        text.push_str(&format!("pages={pages}\n"));
    }
    if let Some(notes) = notes {
        text.push_str(&format!("notes={notes}\n"));
    }
    let part = dir.join(format!(".{id}.meta.part"));
    let result = (|| {
        let mut file = File::create(&part)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&part, dir.join(format!("{id}.meta")))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// Reads back what [`write_meta`] recorded, when it is there.
fn read_meta(dir: &Path, id: &str) -> (Option<u32>, Option<u32>) {
    let text = fs::read_to_string(dir.join(format!("{id}.meta"))).unwrap_or_default();
    let mut pages = None;
    let mut notes = None;
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("pages=") {
            pages = value.trim().parse().ok();
        }
        if let Some(value) = line.strip_prefix("notes=") {
            notes = value.trim().parse().ok();
        }
    }
    (pages, notes)
}

/// The notes database that sits beside `pdf`, when there is one.
///
/// The rule for where it lives is the store's, not this module's: one function, so a
/// copy can never be filed under a name the app would not look for.
fn notes_database(pdf: &Path) -> Option<PathBuf> {
    crate::store::sidecar_path(pdf)
        .ok()
        .filter(|path| path.is_file())
}

/// Runs SQLite's own integrity check over a database file.
///
/// This is to the notes what the structural comparison is to the page: proof that what
/// is about to be used, or what was just written, is a sound database and not a
/// truncated file that happens to have the right name.
fn check_database(path: &Path) -> Result<(), String> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|err| err.to_string())?;
    let verdict: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|err| err.to_string())?;
    if verdict == "ok" {
        Ok(())
    } else {
        Err(verdict)
    }
}

/// Deletes a rollback journal or write-ahead log left beside a database that was just
/// replaced. Replaying one onto a different file is how a restore would corrupt the
/// thing it was meant to save.
fn clear_journal(database: &Path) {
    for suffix in ["-journal", "-wal", "-shm"] {
        let mut name = database.as_os_str().to_os_string();
        name.push(suffix);
        let _ = fs::remove_file(PathBuf::from(name));
    }
}

/// Copies `source` to `<dir>/<id>`, flushing it to the disk, and writes the digest
/// beside it. Both arrive through a temporary name, so a half copy is never listed.
fn copy_streaming(source: &Path, dir: &Path, id: &str) -> io::Result<(PathBuf, String)> {
    let part = dir.join(format!(".{id}.part"));
    let digest_part = dir.join(format!(".{id}.sha256.part"));
    let result = (|| {
        let mut input = File::open(source)?;
        let mut output = File::create(&part)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0_u8; 256 * 1024];
        loop {
            let read = input.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            output.write_all(&buffer[..read])?;
        }
        output.sync_all()?;
        let digest = hex(&hasher.finalize());
        let mut note = File::create(&digest_part)?;
        note.write_all(digest.as_bytes())?;
        note.write_all(b"\n")?;
        note.sync_all()?;
        // The digest goes first: a copy is never listed without the record of what it
        // should read as.
        fs::rename(&digest_part, dir.join(format!("{id}.sha256")))?;
        fs::rename(&part, dir.join(id))?;
        Ok((dir.join(id), digest))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&digest_part);
    }
    result
}

/// Writes `bytes` to `target` through a temporary file in the same folder, keeping the
/// permissions the file already had.
fn write_atomic(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = target.parent().unwrap_or_else(|| Path::new("."));
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document.pdf".to_string());
    let part = dir.join(format!(
        ".{name}.rn-write-{}-{}.tmp",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let result = (|| {
        let mut file = File::create(&part)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Ok(meta) = fs::metadata(target) {
            let _ = fs::set_permissions(&part, meta.permissions());
        }
        drop(file);
        fs::rename(&part, target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

// ---------------------------------------------------------------------------
// Listing and finding copies
// ---------------------------------------------------------------------------

fn list_versions(dir: &Path) -> io::Result<Vec<Version>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };

    // Both halves of a version share the moment and sequence in their names, so they
    // are grouped back together here: one document, one version.
    let mut groups: BTreeMap<String, (Option<Stored>, Option<Stored>)> = BTreeMap::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.')
            || name.ends_with(".sha256")
            || name.ends_with(".meta")
            || name == "source.txt"
        {
            continue;
        }
        let Some((stamp, rest)) = name.split_once("__") else {
            continue;
        };
        let Some((seq, file_name)) = rest.split_once("__") else {
            continue;
        };
        if stamp.len() != 16 || seq.len() != 4 {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        if !meta.is_file() {
            continue;
        }
        let taken_at_unix = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or_else(|| unix_from_stamp(stamp).unwrap_or(0));
        let digest = fs::read_to_string(dir.join(format!("{name}.sha256")))
            .ok()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty());
        let is_notes = file_name.ends_with(NOTES_SUFFIX);
        let file_name = file_name.to_string();
        let key = format!("{stamp}__{seq}");
        let stored = Stored {
            id: name,
            file_name,
            path: entry.path(),
            taken_at_unix,
            bytes: meta.len(),
            digest,
        };
        let slot = groups.entry(key).or_insert((None, None));
        if is_notes {
            slot.1 = Some(stored);
        } else {
            slot.0 = Some(stored);
        }
    }

    let mut versions = Vec::new();
    for (_, (document, notes)) in groups {
        // A notes copy with no document beside it protects nothing: the page it
        // belongs to is gone.
        let Some(document) = document else {
            continue;
        };
        let (pages, notes_count) = read_meta(dir, &document.id);
        versions.push(Version {
            id: document.id,
            file_name: document.file_name,
            path: document.path.to_string_lossy().into_owned(),
            taken_at: iso_for(document.taken_at_unix),
            taken_at_unix: document.taken_at_unix,
            bytes: document.bytes,
            digest: document.digest,
            notes: notes.map(|notes| NotesCopy {
                id: notes.id,
                path: notes.path.to_string_lossy().into_owned(),
                bytes: notes.bytes,
                digest: notes.digest,
            }),
            pages,
            notes_count,
        });
    }
    versions.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(versions)
}

/// One file in a version folder, before the two halves are paired up.
struct Stored {
    id: String,
    file_name: String,
    path: PathBuf,
    taken_at_unix: u64,
    bytes: u64,
    digest: Option<String>,
}

fn find_version(dir: &Path, id: &str, asked_for: &Path) -> Result<Version, BackupError> {
    let versions = list_versions(dir).map_err(|source| BackupError::Read {
        file: display(asked_for),
        source,
    })?;
    versions
        .into_iter()
        .find(|version| version.id == id)
        .ok_or_else(|| BackupError::NoSuchVersion {
            file: display(asked_for),
            version: id.to_string(),
        })
}

/// The folder holding the copies of `absolute`: the one named after it, or one whose
/// `source.txt` names it (which is how a deleted or moved file is still found).
fn locate(root: &Path, absolute: &Path) -> Option<PathBuf> {
    let named = dir_for(root, absolute);
    if named.is_dir() {
        return Some(named);
    }
    let wanted = absolute.to_string_lossy().into_owned();
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        let note = fs::read_to_string(entry.path().join("source.txt")).unwrap_or_default();
        if note.trim() == wanted {
            return Some(entry.path());
        }
    }
    None
}

fn write_source_note(dir: &Path, absolute: &Path) -> io::Result<()> {
    let note = dir.join("source.txt");
    if note.is_file() {
        return Ok(());
    }
    let part = dir.join(".source.txt.part");
    let mut file = File::create(&part)?;
    file.write_all(absolute.to_string_lossy().as_bytes())?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    drop(file);
    fs::rename(&part, &note)
}

/// The next unused sequence number for copies taken in the same second.
fn next_sequence(dir: &Path, stamp: &str) -> io::Result<u32> {
    let mut highest = 0;
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(1),
        Err(err) => return Err(err),
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix(stamp) else {
            continue;
        };
        let Some(rest) = rest.strip_prefix("__") else {
            continue;
        };
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(seq) = digits.parse::<u32>() {
            highest = highest.max(seq);
        }
    }
    Ok(highest + 1)
}

// ---------------------------------------------------------------------------
// Retention
// ---------------------------------------------------------------------------

/// Deletes copies until the policy holds: the newest `keep_per_file` of every file, and
/// the whole store under the size cap. `protect` names a copy that must survive this
/// pass.
fn prune(state: &mut State, root: &Path, protect: Option<&Path>) -> io::Result<()> {
    let policy = state.policy;
    let keep = policy.keep_per_file.max(1);
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };

    let mut all: Vec<(Version, bool)> = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let versions = list_versions(&dir)?;
        let newest = versions.first().map(|version| version.id.clone());
        for (index, version) in versions.into_iter().enumerate() {
            let protected = protect == Some(Path::new(&version.path));
            if index >= keep && !protected {
                remove_version(&version);
                continue;
            }
            let is_newest = newest.as_deref() == Some(version.id.as_str());
            all.push((version, is_newest));
        }
    }

    // Oldest first: the name starts with the moment it was taken.
    all.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    let mut total: u64 = all.iter().map(|(version, _)| stored_bytes(version)).sum();
    for (version, is_newest) in &all {
        if total <= policy.store_limit_bytes {
            break;
        }
        // The newest copy of a file is what stands between that handout and a lost
        // edit, so the cap gives way rather than the protection.
        if *is_newest {
            continue;
        }
        let freed = stored_bytes(version);
        remove_version(version);
        total = total.saturating_sub(freed);
    }
    Ok(())
}

/// Every byte a version takes up, the notes database included.
fn stored_bytes(version: &Version) -> u64 {
    version.bytes + version.notes.as_ref().map_or(0, |notes| notes.bytes)
}

/// Deletes a version: the document, the notes database that belongs to it, and both
/// records of what they should read as. Half a version is worse than none.
fn remove_version(version: &Version) {
    remove_stored(Path::new(&version.path));
    if let Some(notes) = &version.notes {
        remove_stored(Path::new(&notes.path));
    }
}

fn remove_stored(path: &Path) {
    let _ = fs::remove_file(path);
    for suffix in [".sha256", ".meta"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        let _ = fs::remove_file(PathBuf::from(sidecar));
    }
}

// ---------------------------------------------------------------------------
// Paths and names
// ---------------------------------------------------------------------------

fn default_root() -> PathBuf {
    #[cfg(test)]
    isolate_test_store();
    if let Some(dir) = std::env::var_os(DATA_DIR_ENV) {
        return PathBuf::from(dir).join("versions");
    }
    let base = if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
    };
    base.unwrap_or_else(std::env::temp_dir)
        .join("rustynotes")
        .join("versions")
}

/// Points the store at a throwaway folder for the whole of a test run.
///
/// A suite that writes into the real store leaves copies of its fixtures in the app's
/// data folder, and a test tidying up after itself can then delete a version of a real
/// handout. Under `cfg(test)` the store is sent to a per-process folder in the temp
/// directory before anything reads the variable, so no test can reach the real one by
/// forgetting to. Tests that want a folder of their own still call [`configure`], which
/// takes precedence over this.
#[cfg(test)]
fn isolate_test_store() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        if std::env::var_os(DATA_DIR_ENV).is_none() {
            let dir = std::env::temp_dir()
                .join(format!("rustynotes-test-data-{}", std::process::id()));
            let _ = fs::create_dir_all(&dir);
            std::env::set_var(DATA_DIR_ENV, dir);
        }
    });
}

/// The absolute path of `path`, resolved as far as the file system allows.
///
/// The store folder for a file is named from a digest of this string, so the string has
/// to be the same before and after the file is deleted: that is what lets a copy of a
/// deleted handout still be found. Canonicalising the file itself does not give that. On
/// Windows an existing file canonicalises to the `\\?\C:\...` form while a missing one
/// falls back to the plain path, and on any system a folder that is a symlink resolves
/// while the file is there and not once it is gone; either way the digest changes and the
/// copies look like they belong to another file. So the deepest part of the path that
/// still exists is canonicalised and the missing tail is put back on unchanged.
fn absolute_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(dir) => dir.join(path),
            Err(_) => return path.to_path_buf(),
        }
    };

    let mut tail: Vec<&OsStr> = Vec::new();
    let mut head: &Path = &absolute;
    loop {
        if let Ok(canonical) = fs::canonicalize(head) {
            let mut resolved = canonical;
            for part in tail.iter().rev() {
                if *part == OsStr::new(".") {
                    continue;
                }
                if *part == OsStr::new("..") {
                    resolved.pop();
                    continue;
                }
                resolved.push(part);
            }
            return resolved;
        }
        match (head.parent(), head.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name);
                head = parent;
            }
            // Nothing of the path exists, not even its root: the best that can be said
            // about it is what the caller wrote.
            _ => return absolute,
        }
    }
}

/// The store folder for `absolute`: the file's stem, then a digest of its full path.
fn dir_for(root: &Path, absolute: &Path) -> PathBuf {
    let stem = absolute
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".to_string());
    let mut safe = String::new();
    for character in stem.chars() {
        if safe.chars().count() >= 40 {
            break;
        }
        if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
            safe.push(character);
        } else {
            safe.push('_');
        }
    }
    if safe.is_empty() {
        safe.push_str("document");
    }
    let digest = sha256_hex(absolute.to_string_lossy().as_bytes());
    root.join(format!("{safe}-{}", &digest[..12]))
}

/// Shortens an original file name so a copy's name stays well inside the limit.
fn shorten(name: &str) -> String {
    let characters: Vec<char> = name.chars().collect();
    if characters.len() <= MAX_NAME_CHARS {
        return name.to_string();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if extension.len() <= 8 => {
            (stem.to_string(), format!(".{extension}"))
        }
        _ => (name.to_string(), String::new()),
    };
    let keep = MAX_NAME_CHARS.saturating_sub(extension.chars().count());
    let mut short: String = stem.chars().take(keep).collect();
    short.push_str(&extension);
    short
}

fn display(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex(&hasher.finalize())
}

fn hex(digest: &[u8]) -> String {
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// `20261222T234107Z`, which sorts as it reads.
fn stamp_for(unix: u64) -> String {
    let (year, month, day, hour, minute, second) = parts(unix);
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

/// `2026-12-22T23:41:07Z`, for a report.
fn iso_for(unix: u64) -> String {
    let (year, month, day, hour, minute, second) = parts(unix);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn unix_from_stamp(stamp: &str) -> Option<u64> {
    let year: i64 = stamp.get(0..4)?.parse().ok()?;
    let month: u32 = stamp.get(4..6)?.parse().ok()?;
    let day: u32 = stamp.get(6..8)?.parse().ok()?;
    let hour: u64 = stamp.get(9..11)?.parse().ok()?;
    let minute: u64 = stamp.get(11..13)?.parse().ok()?;
    let second: u64 = stamp.get(13..15)?.parse().ok()?;
    let days = days_from_civil(year, month, day);
    let seconds = u64::try_from(days).ok()?.checked_mul(86_400)?;
    Some(seconds + hour * 3_600 + minute * 60 + second)
}

/// The UTC calendar parts of a Unix time.
fn parts(unix: u64) -> (i64, u32, u32, u64, u64, u64) {
    let days = (unix / 86_400) as i64;
    let rest = unix % 86_400;
    let (year, month, day) = civil_from_days(days);
    (
        year,
        month,
        day,
        rest / 3_600,
        (rest % 3_600) / 60,
        rest % 60,
    )
}

/// Days since 1970-01-01 to a calendar date, after Howard Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month as u32, day as u32)
}

/// A calendar date to days since 1970-01-01, after Howard Hinnant's `days_from_civil`.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let month = i64::from(month);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests;
