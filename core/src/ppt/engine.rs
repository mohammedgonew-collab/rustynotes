//! The headless converter: finding it, and running one conversion.
//!
//! Everything here is chosen so that a deck cannot reach the machine beyond the page
//! it draws: a throwaway user profile per run, macros off, links never updated, no
//! update check, no first-run wizard, and a wall-clock limit after which the whole
//! process tree is killed rather than left holding the file.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::PptError;

/// How long one conversion may take. A 43-slide deck takes about eight seconds on one
/// core, so this is not a normal case: it is the stop for a deck that hangs the
/// importer, and it has to be long enough that a slow laptop with a large deck still
/// finishes.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(180);

/// The converter's entry point inside its package.
pub const EXECUTABLE_NAME: &str = if cfg!(windows) { "soffice.exe" } else { "soffice" };

/// The PDF export filter for presentations.
const EXPORT_FILTER: &str = "pdf:impress_pdf_Export";

/// A LibreOffice tree the app may run.
#[derive(Debug, Clone)]
pub struct Engine {
    root: PathBuf,
}

impl Engine {
    /// The engine rooted at `root`, when that directory holds the program.
    ///
    /// `root` is the package's own folder (the one that contains `program/`).
    pub fn at(root: &Path) -> Option<Self> {
        let executable = root.join("program").join(EXECUTABLE_NAME);
        executable.is_file().then(|| Self {
            root: root.to_path_buf(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn executable(&self) -> PathBuf {
        self.root.join("program").join(EXECUTABLE_NAME)
    }

    /// The version string the tree reports, when it can be asked.
    ///
    /// Used to tell a half-extracted package from a working one; nothing depends on the
    /// exact text.
    pub fn version(&self) -> Option<String> {
        let output = Command::new(self.executable())
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let line = text.lines().next().unwrap_or("").trim().to_string();
        (!line.is_empty()).then_some(line)
    }

    /// Converts `source` into `out_dir` and returns the PDF it wrote.
    ///
    /// The returned path is only produced when the file starts with `%PDF-`: LibreOffice
    /// exits 0 when it cannot load the source at all ("source file could not be loaded"),
    /// so an exit code says nothing about the result.
    pub fn convert(
        &self,
        source: &Path,
        out_dir: &Path,
        timeout: Duration,
    ) -> Result<PathBuf, PptError> {
        fs::create_dir_all(out_dir)?;
        let profile = out_dir.join("profile");
        write_profile(&profile)?;

        let log_path = out_dir.join("soffice.log");
        let log = fs::File::create(&log_path)?;
        let log_err = log.try_clone()?;

        let mut command = Command::new(self.executable());
        command
            .arg("--headless")
            .arg("--norestore")
            .arg("--invisible")
            .arg("--nologo")
            .arg("--nodefault")
            .arg("--nolockcheck")
            .arg("--nofirststartwizard")
            .arg(format!(
                "-env:UserInstallation={}",
                file_url(&profile)
            ))
            .arg("--convert-to")
            .arg(EXPORT_FILTER)
            .arg("--outdir")
            .arg(out_dir)
            .arg(source)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log_err));

        /* Its own process group, so the stop below takes the helper processes with it
           rather than leaving one behind to hold the profile open. */
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }

        let mut child = command
            .spawn()
            .map_err(|err| PptError::Start(err.to_string()))?;
        wait_with_timeout(&mut child, timeout)?;

        let expected = out_dir.join(format!("{}.pdf", stem(source)));
        if !super::is_pdf(&expected) {
            let detail = first_line(&log_path).unwrap_or_default();
            return Err(if expected.exists() {
                PptError::NotPdf
            } else if detail.is_empty() {
                PptError::NoOutput
            } else {
                PptError::Failed(detail)
            });
        }
        Ok(expected)
    }
}

/// Waits for the conversion, and stops the whole tree when the limit passes.
fn wait_with_timeout(child: &mut Child, timeout: Duration) -> Result<(), PptError> {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err(PptError::Failed(status.to_string()))
                };
            }
            Ok(None) => {
                if started.elapsed() >= timeout {
                    kill_tree(child);
                    let _ = child.wait();
                    return Err(PptError::Timeout(timeout.as_secs()));
                }
                sleep(Duration::from_millis(50));
            }
            Err(err) => return Err(PptError::Start(err.to_string())),
        }
    }
}

/// Ends the converter and every process it started.
///
/// On Windows the converter's own children are the ones that keep the output open, so
/// the tree is ended through `taskkill /T`; on Unix the run was given its own process
/// group, so the group is signalled. `Child::kill` stays as the fallback for the case
/// where neither tool is there.
fn kill_tree(child: &mut Child) {
    let pid = child.id().to_string();
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .arg("/PID")
            .arg(&pid)
            .arg("/T")
            .arg("/F")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .arg("-KILL")
            .arg(format!("-{pid}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// Writes the profile the run starts from.
///
/// A fresh profile per run is what keeps one deck's settings out of the next, and it is
/// where the restrictions live: macros from anywhere but a trusted location never run,
/// links are never refreshed, and the update check is off before it can be asked for.
/// The file is written before the first start so the settings are in place on that
/// first start, not one run later.
fn write_profile(profile: &Path) -> Result<(), PptError> {
    let user = profile.join("user");
    fs::create_dir_all(&user)?;
    let mut file = fs::File::create(user.join("registrymodifications.xcu"))?;
    file.write_all(PROFILE_SETTINGS.as_bytes())?;
    Ok(())
}

const PROFILE_SETTINGS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Edit/Link"><prop oor:name="UpdateMode" oor:op="fuse"><value>0</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Edit/Link"><prop oor:name="AlwaysUpdateLinks" oor:op="fuse"><value>false</value></prop></item>
<item oor:path="/org.openoffice.Office.Jobs/Jobs/org.openoffice.Office.Jobs:Job['UpdateCheck']/Arguments"><prop oor:name="AutoCheckEnabled" oor:op="fuse"><value>false</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Misc"><prop oor:name="FirstRun" oor:op="fuse"><value>false</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Misc"><prop oor:name="UseSystemFileDialog" oor:op="fuse"><value>false</value></prop></item>
</oor:items>
"#;

/// The `file:` URL for a local path, as the converter's `-env` argument wants it.
fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut url = String::from("file:///");
    if let Some(rest) = text.strip_prefix('/') {
        url.push_str(&encode(rest));
    } else {
        /* A Windows path: C:/Users/... keeps its drive letter in the authority slot. */
        url.push_str(&encode(&text));
    }
    url
}

fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '%' => out.push_str("%25"),
            ' ' => out.push_str("%20"),
            '#' => out.push_str("%23"),
            '?' => out.push_str("%3F"),
            other => out.push(other),
        }
    }
    out
}

/// The file name without its extension, which is the name the converter writes.
fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "presentation".to_owned())
}

fn first_line(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let line = text.lines().find(|line| !line.trim().is_empty())?;
    Some(line.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_url_keeps_the_drive_letter_and_escapes_what_it_must() {
        assert_eq!(
            file_url(Path::new("/tmp/work profile")),
            "file:///tmp/work%20profile"
        );
        assert_eq!(
            file_url(Path::new("C:\\Users\\you\\AppData\\Local\\Temp\\p 1")),
            "file:///C:/Users/you/AppData/Local/Temp/p%201"
        );
    }

    #[test]
    fn the_output_name_is_the_source_stem() {
        assert_eq!(stem(Path::new("/deck/Cardio W1.pptx")), "Cardio W1");
        assert_eq!(stem(Path::new("no-extension")), "no-extension");
    }

    #[test]
    fn an_engine_is_only_found_where_the_program_is() {
        let dir = std::env::temp_dir().join(format!("rustynotes_engine_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("program")).expect("dir");
        assert!(Engine::at(&dir).is_none(), "an empty program folder is not an engine");
        fs::write(dir.join("program").join(EXECUTABLE_NAME), b"").expect("stub");
        assert!(Engine::at(&dir).is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_profile_turns_macros_links_and_updates_off() {
        let dir = std::env::temp_dir().join(format!("rustynotes_profile_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write_profile(&dir).expect("profile");
        let text = fs::read_to_string(dir.join("user").join("registrymodifications.xcu"))
            .expect("settings");
        assert!(text.contains("MacroSecurityLevel"));
        assert!(text.contains("<value>3</value>"));
        assert!(text.contains("AutoCheckEnabled"));
        let _ = fs::remove_dir_all(&dir);
    }
}
