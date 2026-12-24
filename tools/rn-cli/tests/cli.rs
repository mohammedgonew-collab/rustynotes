//! Runs both subcommands against the checked-in fixture.
//!
//! The tests need the PDFium shared library, exactly as the binary does: either
//! `PDFIUM_DLL` points at it, or `libpdfium.so` sits next to the binary (see the
//! README). A test that cannot find it says so instead of failing obscurely.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_rn-cli")
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sample.pdf")
}

/// The library path the child should use, or a message saying how to provide it.
fn pdfium() -> String {
    if let Some(path) = std::env::var_os("PDFIUM_DLL") {
        return path.to_string_lossy().into_owned();
    }
    let exe = Path::new(binary());
    let beside = exe.with_file_name("libpdfium.so");
    if beside.exists() {
        return beside.to_string_lossy().into_owned();
    }
    panic!(
        "PDFium is not available to rn-cli.\n\
         Set PDFIUM_DLL=/path/to/libpdfium.so, or copy libpdfium.so next to {}.\n\
         See tools/rn-cli/README.md for the one-line download.",
        exe.display()
    );
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(args: &[&str]) -> Run {
    let output = Command::new(binary())
        .args(args)
        .env("PDFIUM_DLL", pdfium())
        .output()
        .expect("rn-cli should start");
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// A path in the temp directory that no other test is using.
fn scratch(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("rn-cli-{}-{name}.pdf", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn check_lists_the_runs_the_edit_path_can_and_cannot_serve() {
    let result = run(&["check", fixture().to_str().unwrap(), "--json"]);
    assert_eq!(result.code, 0, "check should succeed:\n{}", result.stderr);

    let report: Value = serde_json::from_str(&result.stdout).expect("check --json is JSON");
    let pages = report["pages"].as_array().expect("pages");
    assert_eq!(pages.len(), 3, "the fixture has three pages");

    // Page 0: two runs on one line, in two faces, both servable.
    assert_eq!(pages[0]["page"], 0);
    assert_eq!(pages[0]["runs"], 2);
    assert_eq!(pages[0]["editable"], true);
    assert_eq!(pages[0]["refusals"], 0);
    let texts: Vec<&str> = pages[0]["detail"]
        .as_array()
        .expect("detail")
        .iter()
        .map(|run| run["text"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(texts, vec!["Hello", "world"]);
    assert_eq!(pages[0]["detail"][0]["status"], "ok");
    assert_eq!(pages[0]["detail"][0]["font"], "NotoSansLatin");

    // Page 2 draws its text inside a Form XObject, which the in-place editor does
    // not follow, so the run is there in the text layer and refused by the path.
    assert_eq!(pages[2]["runs"], 1);
    assert_eq!(pages[2]["editable"], false);
    assert_eq!(pages[2]["refusals"], 1);
    assert_eq!(pages[2]["detail"][0]["status"], "refused");
    assert_eq!(pages[2]["detail"][0]["refusal"]["code"], "alignment");
    assert!(
        !pages[2]["detail"][0]["refusal"]["message"].as_str().unwrap_or("").is_empty(),
        "a refusal has to say why"
    );
}

#[test]
fn edit_writes_the_new_text_and_reports_its_measurements() {
    let out = scratch("fits");
    let result = run(&[
        "edit",
        fixture().to_str().unwrap(),
        "--page",
        "0",
        "--find",
        "Hello",
        "--replace",
        "Hi",
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(result.code, 0, "the edit should be applied:\n{}", result.stderr);
    assert!(out.exists(), "the edited PDF should be written");

    // The measured widths are what the edit path measured, and the shift says what
    // happened to the text that follows. Here nothing had to move.
    assert!(result.stdout.contains("width"), "stdout should report the widths: {}", result.stdout);
    assert!(result.stdout.contains("shift"), "stdout should report the shift: {}", result.stdout);

    // The saved file is a real PDF with the new text in its text layer.
    let reread = run(&["check", out.to_str().unwrap(), "--page", "0", "--json"]);
    assert_eq!(reread.code, 0, "the written file should open:\n{}", reread.stderr);
    let report: Value = serde_json::from_str(&reread.stdout).expect("check --json is JSON");
    assert_eq!(report["pages"][0]["detail"][0]["text"], "Hi");
    assert_eq!(report["pages"][0]["runs"], 2, "the rest of the line is untouched");
    assert_eq!(report["pages"][0]["detail"][1]["text"], "world");

    let _ = std::fs::remove_file(&out);
}

#[test]
fn a_refused_edit_prints_the_reason_and_writes_nothing() {
    // "Hello there" is longer than the room before the next run on the line, so the
    // path has to move text it was not asked to touch. This version refuses that
    // rather than shift the neighbour, and the refusal has to reach the user with
    // no file behind it.
    let out = scratch("refused");
    let result = run(&[
        "edit",
        fixture().to_str().unwrap(),
        "--page",
        "0",
        "--find",
        "Hello",
        "--replace",
        "Hello there",
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(result.code, 1, "a refusal exits 1:\n{}", result.stdout);
    assert!(
        result.stderr.contains("refused") && result.stderr.contains("unsupported_layout"),
        "stderr should carry the refusal kind and reason: {}",
        result.stderr
    );
    assert!(!out.exists(), "a refused edit must not write a file");

    // An empty replacement is refused by the path itself, before anything is read.
    let empty = scratch("empty");
    let result = run(&[
        "edit",
        fixture().to_str().unwrap(),
        "--page",
        "0",
        "--find",
        "Hello",
        "--replace",
        "",
        "--out",
        empty.to_str().unwrap(),
    ]);
    assert_eq!(result.code, 1);
    assert!(result.stderr.contains("empty_text"), "stderr: {}", result.stderr);
    assert!(!empty.exists(), "a refused edit must not write a file");
}
