//! Fetching and installing the converter.
//!
//! One archive, pinned by SHA-256, downloaded to a `.part` file that survives a cancel
//! or a dropped connection and is resumed with a range request next time. Nothing is
//! unpacked until the whole file matches its hash, and nothing replaces a working tree
//! until the unpack has produced a folder with the program in it.
//!
//! The swap at the end is what makes a half-finished install harmless: the tree is
//! unpacked beside the live one and renamed into place, so an install that dies at any
//! point leaves either the old tree or the new one, never a mixture.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::pack::Package;
use super::{zip, Engine};

/// Which part of the install is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallPhase {
    Downloading,
    Verifying,
    Extracting,
    Done,
}

impl InstallPhase {
    /// The name the interface knows this phase by.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Downloading => "downloading",
            Self::Verifying => "verifying",
            Self::Extracting => "extracting",
            Self::Done => "done",
        }
    }
}

/// How far along one install is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallProgress {
    pub phase: InstallPhase,
    /// Bytes written so far, across resumes.
    pub received: u64,
    /// The archive's size, or 0 when the server did not say.
    pub total: u64,
}

/// Everything that can stop an install.
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("this build has no pinned converter package to download")]
    NotPinned,
    #[error("the download was stopped")]
    Cancelled,
    #[error("the download failed: {0}")]
    Network(String),
    #[error("the download does not match its pinned checksum: expected {expected}, got {actual}")]
    Checksum { expected: String, actual: String },
    #[error("the package did not unpack into a working converter")]
    NoProgram,
    #[error("the package could not be unpacked: {0}")]
    Archive(#[from] zip::ZipError),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

/// The converter's home inside the app's data folder.
pub struct Installer {
    root: PathBuf,
}

impl Installer {
    /// An installer whose files live under `root`.
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    /// Where the live tree is kept.
    pub fn runtime_dir(&self) -> PathBuf {
        self.root.join("runtime").join("current")
    }

    fn download_dir(&self) -> PathBuf {
        self.root.join("download")
    }

    /// The archive's path, whether or not it is complete.
    pub fn archive_path(&self, package: &Package) -> PathBuf {
        self.download_dir().join(package.file_name())
    }

    /// The installed converter, when there is a working one.
    pub fn installed(&self) -> Option<Engine> {
        Engine::at(&self.runtime_dir())
    }

    /// Bytes already downloaded for this package, so the offer can say "resume".
    pub fn partial_bytes(&self, package: &Package) -> u64 {
        fs::metadata(self.archive_path(package))
            .map(|meta| meta.len())
            .unwrap_or(0)
    }

    /// Removes the installed tree and any partial download.
    pub fn remove(&self) -> Result<(), InstallError> {
        let runtime = self.root.join("runtime");
        if runtime.exists() {
            fs::remove_dir_all(&runtime)?;
        }
        let download = self.download_dir();
        if download.exists() {
            fs::remove_dir_all(&download)?;
        }
        Ok(())
    }

    /// Downloads, checks and installs the package.
    ///
    /// `progress` is called as the download moves; `cancelled` is checked between
    /// chunks, and a cancel leaves the `.part` file in place so the next attempt
    /// resumes instead of starting over.
    pub fn install(
        &self,
        package: &Package,
        progress: &mut dyn FnMut(InstallProgress),
        cancelled: &AtomicBool,
    ) -> Result<Engine, InstallError> {
        if !package.is_pinned() {
            return Err(InstallError::NotPinned);
        }

        fs::create_dir_all(self.download_dir())?;
        let archive = self.archive_path(package);

        /* A complete archive from an earlier attempt (a crash between the download and
           the unpack) is reused when its hash still matches, so the person does not pay
           for the same bytes twice. */
        if archive.is_file() && sha256_file(&archive)? == package.sha256 {
            progress(InstallProgress {
                phase: InstallPhase::Verifying,
                received: package.compressed_bytes,
                total: package.compressed_bytes,
            });
        } else {
            self.download(package, &archive, progress, cancelled)?;
        }

        if cancelled.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }

        progress(InstallProgress {
            phase: InstallPhase::Verifying,
            received: package.compressed_bytes,
            total: package.compressed_bytes,
        });
        self.verify_archive(package)?;

        progress(InstallProgress {
            phase: InstallPhase::Extracting,
            received: 0,
            total: 0,
        });
        let staging = self.root.join("runtime").join("staging");
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        fs::create_dir_all(&staging)?;
        zip::extract(&archive, &staging)?;

        /* The archive holds the tree at its top level; a package that put it one folder
           down is still accepted, because what matters is where `program/` ended up. */
        let staged_root = if Engine::at(&staging).is_some() {
            staging.clone()
        } else {
            find_tree(&staging).ok_or(InstallError::NoProgram)?
        };
        if Engine::at(&staged_root).is_none() {
            return Err(InstallError::NoProgram);
        }

        let live = self.runtime_dir();
        if let Some(parent) = live.parent() {
            fs::create_dir_all(parent)?;
        }
        let retired = live.with_file_name("previous");
        if retired.exists() {
            let _ = fs::remove_dir_all(&retired);
        }
        if live.exists() {
            fs::rename(&live, &retired)?;
        }
        match fs::rename(&staged_root, &live) {
            Ok(()) => {
                let _ = fs::remove_dir_all(&staging);
                let _ = fs::remove_dir_all(&retired);
            }
            Err(err) => {
                /* Put the old tree back rather than leave nothing installed. */
                if retired.exists() {
                    let _ = fs::rename(&retired, &live);
                }
                return Err(InstallError::Io(err));
            }
        }

        let _ = fs::remove_file(&archive);
        progress(InstallProgress {
            phase: InstallPhase::Done,
            received: package.compressed_bytes,
            total: package.compressed_bytes,
        });
        Engine::at(&live).ok_or(InstallError::NoProgram)
    }

    /// Checks the downloaded archive against its pin.
    ///
    /// Bytes that do not match are deleted rather than kept: a resumed download from
    /// them would fail the same way forever, and a wrong archive that stayed on disk is
    /// the one state that would make every later attempt fail without a reason.
    pub fn verify_archive(&self, package: &Package) -> Result<(), InstallError> {
        let archive = self.archive_path(package);
        let actual = sha256_file(&archive)?;
        if actual != package.sha256 {
            let _ = fs::remove_file(&archive);
            return Err(InstallError::Checksum {
                expected: package.sha256.to_owned(),
                actual,
            });
        }
        Ok(())
    }

    fn download(
        &self,
        package: &Package,
        archive: &Path,
        progress: &mut dyn FnMut(InstallProgress),
        cancelled: &AtomicBool,
    ) -> Result<(), InstallError> {
        let mut offset = fs::metadata(archive).map(|meta| meta.len()).unwrap_or(0);
        if offset > 0 && package.compressed_bytes > 0 && offset >= package.compressed_bytes {
            /* A file as large as the archive but with the wrong hash: it cannot be
               resumed, so it starts again from zero. */
            fs::remove_file(archive)?;
            offset = 0;
        }

        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(30))
            .build();
        let mut request = agent.get(&package.url);
        if offset > 0 {
            request = request.set("Range", &format!("bytes={offset}-"));
        }

        let response = match request.call() {
            Ok(response) => response,
            Err(ureq::Error::Status(416, _)) if offset > 0 => {
                fs::remove_file(archive)?;
                return self.download(package, archive, progress, cancelled);
            }
            Err(ureq::Error::Status(code, _)) => {
                return Err(InstallError::Network(format!("the server answered {code}")));
            }
            Err(ureq::Error::Transport(transport)) => {
                return Err(InstallError::Network(transport.to_string()));
            }
        };

        /* A server that ignores the range sends the whole file, and appending it would
           corrupt the archive; in that case the partial file is dropped first. */
        let mut mode = fs::OpenOptions::new();
        mode.create(true).write(true);
        if offset > 0 && response.status() == 206 {
            mode.append(true);
        } else {
            if offset > 0 {
                offset = 0;
            }
            mode.truncate(true);
        }
        let mut file = mode.open(archive)?;

        let total = if package.compressed_bytes > 0 {
            package.compressed_bytes
        } else {
            response
                .header("Content-Length")
                .and_then(|value| value.parse::<u64>().ok())
                .map(|length| length + offset)
                .unwrap_or(0)
        };

        let mut reader = response.into_reader();
        let mut buffer = vec![0u8; 64 * 1024];
        let mut received = offset;
        progress(InstallProgress {
            phase: InstallPhase::Downloading,
            received,
            total,
        });
        loop {
            if cancelled.load(Ordering::Relaxed) {
                let _ = file.flush();
                return Err(InstallError::Cancelled);
            }
            let read = reader.read(&mut buffer).map_err(|err| InstallError::Network(err.to_string()))?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read])?;
            received += read as u64;
            progress(InstallProgress {
                phase: InstallPhase::Downloading,
                received,
                total,
            });
        }
        file.flush()?;
        Ok(())
    }
}

/// The folder inside `staging` that holds `program/`, when it is one level down.
fn find_tree(staging: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(staging).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && Engine::at(&path).is_some() {
            return Some(path);
        }
    }
    None
}

/// SHA-256 of a file, lowercase hex.
pub fn sha256_file(path: &Path) -> Result<String, InstallError> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut text = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(text, "{byte:02x}");
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unpinned_package_is_never_downloaded() {
        let dir = std::env::temp_dir().join(format!("rustynotes_fetch_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let installer = Installer::new(&dir);
        let package = Package {
            sha256: "",
            ..super::super::pack::PACKAGE
        };
        let mut calls = 0;
        match installer.install(&package, &mut |_| calls += 1, &AtomicBool::new(false)) {
            Err(InstallError::NotPinned) => {}
            other => panic!("expected NotPinned, got {other:?}"),
        }
        assert_eq!(calls, 0, "nothing should have been attempted");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_hash_mismatch_leaves_nothing_installed_and_nothing_cached() {
        let dir = std::env::temp_dir().join(format!("rustynotes_fetch2_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let installer = Installer::new(&dir);
        let package = Package {
            /* A well-formed hash that no file has. */
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            compressed_bytes: 4,
            ..super::super::pack::PACKAGE
        };
        fs::create_dir_all(installer.download_dir()).expect("dir");
        fs::write(installer.archive_path(&package), b"junk").expect("write");
        /* The check itself, not `install`: a complete archive whose hash is wrong is
           downloaded again once by `install`, which is the right recovery on a real
           network and would need a server here. What this pins down is that the wrong
           bytes are refused and not left behind. */
        match installer.verify_archive(&package) {
            Err(InstallError::Checksum { .. }) => {}
            other => panic!("expected a checksum failure, got {other:?}"),
        }
        assert!(!installer.archive_path(&package).exists(), "bad bytes must not be kept");
        assert!(installer.installed().is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
