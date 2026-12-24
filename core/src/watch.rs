//! Watching the handouts folder, so a file that appears or changes there reaches the
//! reader on its own.
//!
//! The folder is a Drive-synced one and a download writes through temporary names, so a
//! single save can produce a dozen filesystem events and half of them are noise. The
//! watcher therefore collects events for a quiet period and hands over one list: the
//! files that are actually part of the library, once, after the churn has stopped.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};

/// How long the folder has to be quiet before the collected changes are handed over.
/// Long enough to swallow a download's temporary files, short enough to feel immediate.
pub const QUIET: Duration = Duration::from_millis(400);

/// Extensions the app opens. Anything else in the folder is not the library's business.
const KINDS: [&str; 5] = ["pdf", "pptx", "ppsx", "ppt", "odp"];

/// Names a download or a sync writes before the real file exists.
const PARTIAL: [&str; 5] = ["tmp", "partial", "part", "crdownload", "download"];

/// A running watch. Dropping it stops the thread and the watcher.
pub struct FolderWatch {
    _watcher: RecommendedWatcher,
}

/// True for a path the library should hear about.
///
/// A file still being written has a temporary name or a lock prefix, and a hidden entry
/// is the sync client's own bookkeeping. Neither is a handout.
#[must_use]
pub fn is_library_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name.starts_with('.') || name.starts_with("~$") {
        return false;
    }
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if PARTIAL.contains(&extension.as_str()) {
        return false;
    }
    KINDS.contains(&extension.as_str())
}

/// Watches `root` and calls `on_change` once per burst with the files that changed.
///
/// The callback runs on the watcher's own thread, so it must not block for long: it
/// hands the list on and returns.
///
/// # Errors
///
/// Returns the platform watcher's error when the folder cannot be watched.
pub fn watch_folder<F>(
    root: &Path,
    quiet: Duration,
    on_change: F,
) -> Result<FolderWatch, notify::Error>
where
    F: Fn(Vec<PathBuf>) + Send + 'static,
{
    let (tx, rx) = channel();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event {
            let _ = tx.send(event);
        }
    })?;
    watcher.watch(root, RecursiveMode::Recursive)?;

    thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            let mut changed: Vec<PathBuf> = Vec::new();
            let mut add = |event: notify::Event| {
                for path in event.paths {
                    if is_library_file(&path) && !changed.contains(&path) {
                        changed.push(path);
                    }
                }
            };
            add(first);
            // Everything the same save produces arrives within a few milliseconds of the
            // last event; the quiet period is what turns that burst into one answer.
            loop {
                match rx.recv_timeout(quiet) {
                    Ok(event) => add(event),
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            if !changed.is_empty() {
                on_change(changed);
            }
        }
    });

    Ok(FolderWatch { _watcher: watcher })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel as test_channel, RecvTimeoutError as TestTimeout};
    use std::time::Instant;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!("rn_watch_{label}_{nanos}"));
        std::fs::create_dir_all(&path).expect("temp dir");
        path
    }

    #[test]
    fn a_new_handout_is_reported_once_and_temporary_files_are_not() {
        let dir = temp_dir("new");
        let (tx, rx) = test_channel();
        let _watch = watch_folder(&dir, Duration::from_millis(120), move |paths| {
            let _ = tx.send(paths);
        })
        .expect("watch the folder");

        // A download in progress: the name it is written under is not the library's.
        std::fs::write(dir.join("lecture.pdf.tmp"), b"partial").expect("write tmp");
        // The real file lands.
        std::fs::write(dir.join("lecture.pdf"), b"%PDF-1.4").expect("write pdf");

        let started = Instant::now();
        let mut reported: Vec<PathBuf> = Vec::new();
        while started.elapsed() < Duration::from_secs(5) {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(paths) => {
                    reported.extend(paths);
                    break;
                }
                Err(TestTimeout::Timeout) => continue,
                Err(TestTimeout::Disconnected) => break,
            }
        }

        assert!(
            reported.iter().any(|p| p.file_name().and_then(|n| n.to_str()) == Some("lecture.pdf")),
            "the new handout was not reported: {reported:?}"
        );
        assert!(
            !reported.iter().any(|p| p.to_string_lossy().ends_with(".tmp")),
            "a temporary file was reported as a handout: {reported:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_handout_kinds_are_library_files() {
        assert!(is_library_file(Path::new("/h/lecture 3.pdf")));
        assert!(is_library_file(Path::new("/h/deck.PPTX")));
        assert!(!is_library_file(Path::new("/h/lecture.pdf.tmp")));
        assert!(!is_library_file(Path::new("/h/.hidden.pdf")));
        assert!(!is_library_file(Path::new("/h/~$lock.pdf")));
        assert!(!is_library_file(Path::new("/h/notes.txt")));
        assert!(!is_library_file(Path::new("/h/photo.png")));
    }
}
