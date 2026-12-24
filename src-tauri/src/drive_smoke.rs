//! `--drive-smoke <folder-link> [--drive-smoke-report <file>]`: read a shared
//! Drive folder from the shipped binary and download one file from it.
//!
//! This exists so CI can prove the Drive path with a real call instead of a
//! mock: the same link parsing, the same listing, the same byte check and the
//! same cache write the app uses, run headless against a folder he actually
//! shares. It is not reachable from the app: `main` checks for the flag before
//! Tauri starts, and everything else in this module is dead code to the normal
//! path.
//!
//! It only ever reads: a listing is a `files.list` and a download is a
//! `files.get` with `alt=media`. Nothing is written back to Drive, and the file
//! it fetches is written to the process's own temp folder.
//!
//! Exit codes: 0 listed the folder and wrote a PDF, 1 the folder could not be
//! read or the download was refused, 2 no API key is available to the build.

use std::io::Write;
use std::path::PathBuf;

use rustynotes_core::drive::{self, DriveError, UreqFetch};

/// A parsed smoke request.
pub struct Request {
    folder: String,
    report: Option<PathBuf>,
}

/// Returns a request when the arguments ask for a smoke run.
pub fn request(args: impl Iterator<Item = String>) -> Option<Request> {
    let args: Vec<String> = args.collect();
    let at = args.iter().position(|arg| arg == "--drive-smoke")?;
    let report = args
        .iter()
        .position(|arg| arg == "--drive-smoke-report")
        .and_then(|index| args.get(index + 1))
        .map(PathBuf::from);
    Some(Request {
        folder: args.get(at + 1).cloned().unwrap_or_default(),
        report,
    })
}

/// The key this run talks to Drive with: `RUSTYNOTES_DRIVE_API_KEY`, since a
/// smoke run has no saved setting and no key is compiled in.
fn smoke_key() -> String {
    std::env::var("RUSTYNOTES_DRIVE_API_KEY")
        .ok()
        .map(|key| key.trim().to_owned())
        .filter(|key| !key.is_empty())
        .unwrap_or_default()
}

/// Runs the smoke test and returns the process exit code.
pub fn run(request: Request) -> i32 {
    if request.folder.is_empty() {
        eprintln!("usage: rustynotes.exe --drive-smoke <folder-link> [--drive-smoke-report <file>]");
        return 1;
    }
    let mut lines: Vec<String> = Vec::new();
    let code = read_folder(&request, &mut lines);
    for line in &lines {
        println!("{line}");
    }
    if let Some(path) = &request.report {
        let mut body = lines.join("\n");
        body.push('\n');
        if let Err(err) = std::fs::write(path, body) {
            eprintln!("could not write {}: {err}", path.display());
            return if code == 0 { 1 } else { code };
        }
    }
    let _ = std::io::stdout().flush();
    code
}

fn read_folder(request: &Request, lines: &mut Vec<String>) -> i32 {
    let key = smoke_key();
    if key.is_empty() {
        lines.push("key: FAILED, this build carries no Drive API key".to_string());
        lines.push("result: FAILED".to_string());
        return 2;
    }
    lines.push(format!("key: {} characters", key.len()));

    let folder = match drive::folder_id_from_link(&request.folder) {
        Ok(id) => id,
        Err(err) => {
            lines.push(format!("folder: FAILED, {err}"));
            lines.push("result: FAILED".to_string());
            return 1;
        }
    };
    lines.push(format!("folder: {folder}"));

    let fetch = UreqFetch;
    let listing = match drive::list_folder(&fetch, &folder, &key) {
        Ok(listing) => listing,
        Err(err) => {
            lines.push(format!("list: FAILED, {}", drive_error_line(&err)));
            lines.push("result: FAILED".to_string());
            return 1;
        }
    };
    let pdfs: Vec<&drive::CloudFile> = listing.files.iter().filter(|file| file.is_pdf).collect();
    lines.push(format!(
        "listed: {} files, {} of them PDFs{}",
        listing.files.len(),
        pdfs.len(),
        if listing.truncated { " (listing truncated)" } else { "" }
    ));
    if pdfs.is_empty() {
        lines.push("result: FAILED, the folder has no PDF to download".to_string());
        return 1;
    }

    // The smallest PDF, so the run costs the least quota and the least time.
    let chosen = pdfs
        .iter()
        .min_by_key(|file| file.size.unwrap_or(u64::MAX))
        .copied()
        .expect("a PDF was found above");
    lines.push(format!(
        "chosen: {} ({} bytes)",
        chosen.name,
        chosen.size.map_or_else(|| "unknown".to_string(), |size| size.to_string())
    ));

    let bytes = match drive::fetch_pdf(&fetch, &chosen.id, &key) {
        Ok(bytes) => bytes,
        Err(err) => {
            lines.push(format!("download: FAILED, {}", drive_error_line(&err)));
            lines.push("result: FAILED".to_string());
            return 1;
        }
    };

    // Written where the app writes its own copies would be, but under the temp
    // folder: a smoke run must not disturb the cache a person is using.
    let dir = std::env::temp_dir().join("rustynotes-drive-smoke");
    let path = match drive::save_download(&dir, &chosen.id, &bytes) {
        Ok(path) => path,
        Err(err) => {
            lines.push(format!("write: FAILED, {err}"));
            lines.push("result: FAILED".to_string());
            return 1;
        }
    };
    let sha = drive::sha256_hex(&bytes);
    lines.push(format!("downloaded: {} bytes", bytes.len()));
    lines.push(format!("sha256: {sha}"));
    lines.push(format!("written: {}", path.display()));
    lines.push("result: OK".to_string());
    0
}

/// One sentence for a Drive failure, in words a CI log can carry.
fn drive_error_line(err: &DriveError) -> String {
    match err {
        DriveError::Api { code, message } => format!("Drive answered {code}: {message}"),
        other => other.to_string(),
    }
}

