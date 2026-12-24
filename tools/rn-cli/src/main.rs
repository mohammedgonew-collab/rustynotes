//! `rn-cli`: a headless window into the text-edit path the desktop app uses.
//!
//! Three subcommands, and none of them decides anything about what can be
//! edited. `check` finds the runs on a page and asks the real edit path whether
//! it can serve each one; `edit` applies one replacement through that same path;
//! `delete` removes one run through the path the app's delete uses. Every
//! decision - the refusals, the measurement, the fit, the shift - comes out of
//! `rustynotes_core::pdf::edit`, the functions `Session` calls for the app's own
//! edits. This binary only finds runs, prints, and writes a file.

#![warn(clippy::all)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rustynotes_core::pdf::edit::{self, EditError, EditStyle, PageChar, RunTarget};
use rustynotes_core::pdf::Document;

const USAGE: &str = "\
rn-cli - check and edit PDF text through the RustyNotes core

  rn-cli check <file.pdf> [--page N] [--json]
      List, page by page, the text runs the edit path can serve and the ones it
      refuses, with the reason for each refusal and the run's text and font.

  rn-cli edit <file.pdf> --page N --find \"old text\" --replace \"new text\" --out out.pdf [--reemit] [--json]
      Apply one text edit through the same core path the app uses and write the
      result to --out. On a refusal the reason is printed, no file is written and
      the exit code is 1.

  rn-cli delete <file.pdf> --page N --find \"text to remove\" --out out.pdf [--json]
      Remove one run through the path the app's delete uses and write the result
      to --out. On a refusal the reason is printed, no file is written and the
      exit code is 1.

Options:
  --page N        Zero-based page index. `check` defaults to every page.
  --reemit        Rewrite the run even when --replace is the text it already has,
                  so the run is drawn again and the file really changes. Without
                  it such an edit writes nothing and says so.
  --json          Machine-readable output on stdout.
  -h, --help      This text.

Exit codes: 0 done, 1 the edit path refused the edit, 2 usage or I/O error.

The PDFium shared library is loaded from $PDFIUM_DLL when that is set, and from
next to this binary otherwise (libpdfium.so on Linux, pdfium.dll on Windows).
";

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match run(&argv) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Fail::Help) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Err(Fail::Refused(message)) => {
            // The edit path said no. Nothing was written; say why and stop.
            eprintln!("refused: {message}");
            ExitCode::from(1)
        }
        Err(Fail::Error(message)) => {
            eprintln!("rn-cli: {message}");
            ExitCode::from(2)
        }
    }
}

/// Why a command did not finish.
enum Fail {
    /// The edit path refused the edit. Exit code 1, nothing written.
    Refused(String),
    /// Bad arguments, an unreadable file, or a document the library cannot open.
    Error(String),
    /// `--help`, or no arguments at all.
    Help,
}

fn run(argv: &[String]) -> Result<(), Fail> {
    let command = parse(argv)?;
    match command {
        Command::Check { file, page, json } => check(&file, page, json),
        Command::Edit { file, page, find, replace, out, json, reemit } => {
            edit_one(&file, page, &find, &replace, &out, json, reemit)
        }
        Command::Delete { file, page, find, out, json } => delete_one(&file, page, &find, &out, json),
    }
}

// ---------------------------------------------------------------------------
// Arguments
// ---------------------------------------------------------------------------

enum Command {
    Check { file: PathBuf, page: Option<usize>, json: bool },
    Edit { file: PathBuf, page: usize, find: String, replace: String, out: PathBuf, json: bool, reemit: bool },
    Delete { file: PathBuf, page: usize, find: String, out: PathBuf, json: bool },
}

/// What the user typed, before any default is applied.
#[derive(Default)]
struct Flags {
    page: Option<usize>,
    find: Option<String>,
    replace: Option<String>,
    out: Option<PathBuf>,
    json: bool,
    reemit: bool,
}

fn parse(argv: &[String]) -> Result<Command, Fail> {
    let Some(subcommand) = argv.first() else {
        return Err(Fail::Help);
    };
    if subcommand == "-h" || subcommand == "--help" || subcommand == "help" {
        return Err(Fail::Help);
    }
    if subcommand != "check" && subcommand != "edit" && subcommand != "delete" {
        return Err(Fail::Error(format!(
            "unknown subcommand `{subcommand}`; expected `check`, `edit` or `delete`\n\n{USAGE}"
        )));
    }

    let mut file: Option<PathBuf> = None;
    let mut flags = Flags::default();
    let mut index = 1;
    while index < argv.len() {
        let arg = argv[index].as_str();
        match arg {
            "-h" | "--help" => return Err(Fail::Help),
            "--json" => flags.json = true,
            "--reemit" => flags.reemit = true,
            "--page" => {
                let value = value_of(argv, &mut index, "--page")?;
                let page = value.parse::<usize>().map_err(|_| {
                    Fail::Error(format!("--page wants a zero-based page number, not `{value}`"))
                })?;
                flags.page = Some(page);
            }
            "--find" => flags.find = Some(value_of(argv, &mut index, "--find")?),
            "--replace" => flags.replace = Some(value_of(argv, &mut index, "--replace")?),
            "--out" => flags.out = Some(PathBuf::from(value_of(argv, &mut index, "--out")?)),
            other if other.starts_with('-') && other != "-" => {
                return Err(Fail::Error(format!("unknown option `{other}`\n\n{USAGE}")));
            }
            path => {
                if file.is_some() {
                    return Err(Fail::Error(format!(
                        "one PDF per run, but two paths were given: `{}` and `{path}`",
                        file.unwrap().display()
                    )));
                }
                file = Some(PathBuf::from(path));
            }
        }
        index += 1;
    }

    let Some(file) = file else {
        return Err(Fail::Error(format!("no PDF given\n\n{USAGE}")));
    };

    match subcommand.as_str() {
        "check" => Ok(Command::Check { file, page: flags.page, json: flags.json }),
        "delete" => {
            let Some(page) = flags.page else {
                return Err(Fail::Error("`delete` needs --page N".to_string()));
            };
            let Some(find) = flags.find else {
                return Err(Fail::Error("`delete` needs --find \"the text to remove\"".to_string()));
            };
            let Some(out) = flags.out else {
                return Err(Fail::Error("`delete` needs --out <file.pdf>".to_string()));
            };
            Ok(Command::Delete { file, page, find, out, json: flags.json })
        }
        _ => {
            let Some(page) = flags.page else {
                return Err(Fail::Error("`edit` needs --page N".to_string()));
            };
            let Some(find) = flags.find else {
                return Err(Fail::Error("`edit` needs --find \"the text to replace\"".to_string()));
            };
            let Some(replace) = flags.replace else {
                return Err(Fail::Error("`edit` needs --replace \"the new text\"".to_string()));
            };
            let Some(out) = flags.out else {
                return Err(Fail::Error("`edit` needs --out <file.pdf>".to_string()));
            };
            Ok(Command::Edit { file, page, find, replace, out, json: flags.json, reemit: flags.reemit })
        }
    }
}

/// The value after `--flag`, which may itself be the empty string.
fn value_of(argv: &[String], index: &mut usize, flag: &str) -> Result<String, Fail> {
    *index += 1;
    argv.get(*index)
        .cloned()
        .ok_or_else(|| Fail::Error(format!("{flag} needs a value")))
}

// ---------------------------------------------------------------------------
// Finding runs
// ---------------------------------------------------------------------------

/// One stretch of one line drawn in one font: the unit the app's click turns into
/// a [`RunTarget`].
///
/// The app builds this from the page's characters in `selection.ts`; the rule here
/// is the same one, expressed against [`PageChar`] so the character indices are
/// PDFium's own.
struct Run {
    /// First character index, as PDFium numbers them.
    start: usize,
    /// One past the last character index.
    end: usize,
    /// The run's text, as the text layer spells it.
    text: String,
    /// Base font name PDFium reports for the run, e.g. `Helvetica`.
    font: String,
    /// Point size PDFium reports for the run.
    font_size: f32,
}

/// Splits a page's characters into runs.
///
/// A run ends when the font, the point size or the line changes, when the
/// character indices stop being contiguous (PDFium skipped something), or when
/// the next character starts more than three ems away - another column, or a
/// different run of the same line.
fn runs_of_page(chars: &[PageChar]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let mut current: Vec<&PageChar> = Vec::new();
    for character in chars {
        if character.text.is_empty() {
            flush(&mut runs, &mut current);
            continue;
        }
        if let Some(previous) = current.last() {
            let same_font = previous.font == character.font;
            let same_size = (previous.font_size - character.font_size).abs() <= 0.05;
            let contiguous = character.index == previous.index + 1;
            let (previous_y, previous_height) = centre_and_height(previous.bbox);
            let (this_y, this_height) = centre_and_height(character.bbox);
            let same_line =
                (this_y - previous_y).abs() <= 0.5 * previous_height.max(this_height).max(0.01);
            let gap = character.bbox[0] - previous.bbox[2];
            let joined = gap <= 3.0 * character.font_size.max(1.0);
            if same_font && same_size && contiguous && same_line && joined {
                current.push(character);
                continue;
            }
            flush(&mut runs, &mut current);
        }
        current.push(character);
    }
    flush(&mut runs, &mut current);
    runs
}

fn centre_and_height(bbox: [f32; 4]) -> (f32, f32) {
    ((bbox[1] + bbox[3]) / 2.0, (bbox[3] - bbox[1]).abs())
}

/// Closes the run being collected, minus any space at either end.
///
/// The edit path resolves a run to the glyphs its showing operator draws, which
/// never include the space in front of it. A run that kept that space would be
/// probed with text the path does not agree with, and would look refused when it
/// is not.
fn flush(runs: &mut Vec<Run>, current: &mut Vec<&PageChar>) {
    if current.is_empty() {
        return;
    }
    let mut first = 0;
    let mut last = current.len();
    while first < last && current[first].text.trim().is_empty() {
        first += 1;
    }
    while last > first && current[last - 1].text.trim().is_empty() {
        last -= 1;
    }
    if first < last {
        let slice = &current[first..last];
        runs.push(Run {
            start: slice[0].index,
            end: slice[slice.len() - 1].index + 1,
            text: slice.iter().map(|c| c.text.as_str()).collect(),
            font: slice[0].font.clone(),
            font_size: slice[0].font_size,
        });
    }
    current.clear();
}

// ---------------------------------------------------------------------------
// check
// ---------------------------------------------------------------------------

/// What the edit path said about one run.
enum Verdict {
    /// The path resolved the run and would rewrite it.
    Served { font_resource: String, font_base: String, width_old: f32, available: f32, fallback: bool },
    /// The path refused the run, for this reason.
    Refused { code: String, message: String },
    /// The path could not get far enough to have an opinion.
    Failed { message: String },
}

struct CheckedRun {
    run: Run,
    verdict: Verdict,
}

struct PageCheck {
    page: usize,
    runs: usize,
    refusals: usize,
    editable: bool,
    /// Set when the page could not be read at all, e.g. it has no text layer.
    note: Option<String>,
    detail: Vec<CheckedRun>,
}

fn check(file: &Path, only_page: Option<usize>, json: bool) -> Result<(), Fail> {
    let document = open(file)?;
    let page_count = document.page_count();
    let pages: Vec<usize> = match only_page {
        Some(page) => {
            if page >= page_count {
                return Err(Fail::Error(format!(
                    "page {page} is past the end of {} (it has {page_count} pages, numbered from 0)",
                    file.display()
                )));
            }
            vec![page]
        }
        None => (0..page_count).collect(),
    };

    let mut checks = Vec::with_capacity(pages.len());
    for page in pages {
        checks.push(check_page(&document, file, page)?);
    }

    if json {
        print_check_json(file, page_count, &checks);
    } else {
        print_check_text(file, page_count, &checks);
    }
    Ok(())
}

fn check_page(document: &Document, file: &Path, page: usize) -> Result<PageCheck, Fail> {
    let chars = match edit::page_chars(document.pdfium_document(), page) {
        Ok(chars) => chars,
        // A page with no text layer is not an error: it is a page with nothing the
        // edit path can serve, which is exactly what `check` is asked to report.
        Err(EditError::Pdfium(message)) => {
            return Ok(PageCheck {
                page,
                runs: 0,
                refusals: 0,
                editable: false,
                note: Some(format!("no text layer ({message})")),
                detail: Vec::new(),
            });
        }
        Err(other) => return Err(Fail::Error(format!("page {page}: {other}"))),
    };

    let runs = runs_of_page(&chars);
    let mut detail = Vec::with_capacity(runs.len());
    let mut refusals = 0;
    for run in runs {
        let verdict = probe(document, file, page, &run);
        if !matches!(verdict, Verdict::Served { .. }) {
            refusals += 1;
        }
        detail.push(CheckedRun { run, verdict });
    }
    let runs = detail.len();
    Ok(PageCheck {
        page,
        runs,
        refusals,
        // A page with no runs at all has nothing to edit, so it is not "fully
        // editable"; it is a page the edit path has nothing to serve on.
        editable: runs > 0 && refusals == 0,
        note: None,
        detail,
    })
}

/// Asks the edit path what it would do with this run.
///
/// The run is offered back to the path as its own text. That is not a real edit:
/// it is the question "can you resolve this run at all", answered by the same
/// code that resolves a real one - the alignment between the text layer and the
/// content stream, the font, the block layout, the room on the line. An identity
/// edit rewrites nothing, so nothing is written anywhere and the file is never
/// touched.
fn probe(document: &Document, file: &Path, page: usize, run: &Run) -> Verdict {
    let target = RunTarget { page_index: page, start: run.start, end: run.end };
    match edit::edit_text_with_style(
        document.pdfium_document(),
        file,
        target,
        &run.text,
        EditStyle::default(),
    ) {
        Ok(outcome) => Verdict::Served {
            font_resource: outcome.report.font.clone(),
            font_base: outcome.report.font_base.clone(),
            width_old: outcome.report.width_old,
            available: outcome.report.available,
            fallback: outcome.report.used_fallback,
        },
        Err(EditError::Refused(refusal)) => Verdict::Refused {
            code: refusal.kind.code().to_string(),
            message: refusal.message.clone(),
        },
        Err(other) => Verdict::Failed { message: other.to_string() },
    }
}

fn print_check_text(file: &Path, page_count: usize, checks: &[PageCheck]) {
    println!("{}: {page_count} page{}", file.display(), plural(page_count));
    let mut total_runs = 0;
    let mut total_refusals = 0;
    let mut editable_pages = 0;
    for check in checks {
        total_runs += check.runs;
        total_refusals += check.refusals;
        if check.editable {
            editable_pages += 1;
        }
        let headline = if let Some(note) = &check.note {
            note.clone()
        } else if check.editable {
            "fully editable".to_string()
        } else if check.runs == 0 {
            "nothing to edit".to_string()
        } else {
            format!("NOT fully editable: {} refusal{}", check.refusals, plural(check.refusals))
        };
        println!();
        println!(
            "page {}  {} run{}  {headline}",
            check.page,
            check.runs,
            plural(check.runs)
        );
        for entry in &check.detail {
            let text = short(&entry.run.text, 34);
            let font = match &entry.verdict {
                Verdict::Served { font_base, font_resource, .. } => {
                    format!("{font_base} ({font_resource})")
                }
                _ => entry.run.font.clone(),
            };
            let status = match &entry.verdict {
                Verdict::Served { fallback, .. } => {
                    if *fallback {
                        "ok*"
                    } else {
                        "ok"
                    }
                }
                Verdict::Refused { .. } => "REFUSED",
                Verdict::Failed { .. } => "ERROR",
            };
            let note = match &entry.verdict {
                Verdict::Served { width_old, available, .. } => {
                    format!("width {width_old:.2}pt  free {available:.2}pt")
                }
                Verdict::Refused { code, message } => format!("[{code}] {message}"),
                Verdict::Failed { message } => message.clone(),
            };
            println!(
                "  {status:<8} {text:<36} {} {:.1}pt  {note}",
                font, entry.run.font_size
            );
        }
    }
    println!();
    let checked = checks.len();
    if checked == page_count {
        println!(
            "summary: {page_count} page{}, {editable_pages} fully editable, {total_refusals} refusal{} in {total_runs} run{}",
            plural(page_count),
            plural(total_refusals),
            plural(total_runs)
        );
    } else {
        println!(
            "summary: {checked} of {page_count} pages checked, {editable_pages} fully editable, {total_refusals} refusal{} in {total_runs} run{}",
            plural(total_refusals),
            plural(total_runs)
        );
    }
    if checks.iter().any(|c| {
        c.detail.iter().any(|d| matches!(d.verdict, Verdict::Served { fallback: true, .. }))
    }) {
        println!("ok* = the page font cannot draw this text, so the edit would use the bundled fallback font");
    }
}

fn print_check_json(file: &Path, page_count: usize, checks: &[PageCheck]) {
    let pages: Vec<serde_json::Value> = checks
        .iter()
        .map(|check| {
            let detail: Vec<serde_json::Value> = check
                .detail
                .iter()
                .map(|entry| {
                    let (status, refusal, width_old, available, fallback) = match &entry.verdict {
                        Verdict::Served { width_old, available, fallback, .. } => {
                            ("ok", serde_json::Value::Null, Some(*width_old), Some(*available), *fallback)
                        }
                        Verdict::Refused { code, message } => (
                            "refused",
                            serde_json::json!({ "code": code, "message": message }),
                            None,
                            None,
                            false,
                        ),
                        Verdict::Failed { message } => (
                            "error",
                            serde_json::json!({ "code": "error", "message": message }),
                            None,
                            None,
                            false,
                        ),
                    };
                    let font_base = match &entry.verdict {
                        Verdict::Served { font_base, .. } => font_base.clone(),
                        _ => entry.run.font.clone(),
                    };
                    let font_resource = match &entry.verdict {
                        Verdict::Served { font_resource, .. } => {
                            serde_json::Value::String(font_resource.clone())
                        }
                        _ => serde_json::Value::Null,
                    };
                    serde_json::json!({
                        "start": entry.run.start,
                        "end": entry.run.end,
                        "text": entry.run.text,
                        "font": font_base,
                        "font_resource": font_resource,
                        "font_size": entry.run.font_size,
                        "status": status,
                        "refusal": refusal,
                        "width_old": width_old,
                        "available": available,
                        "used_fallback": fallback,
                    })
                })
                .collect();
            serde_json::json!({
                "page": check.page,
                "runs": check.runs,
                "refusals": check.refusals,
                "editable": check.editable,
                "note": check.note,
                "detail": detail,
            })
        })
        .collect();

    let document = serde_json::json!({
        "file": file.display().to_string(),
        "pages": pages,
        "summary": {
            "pages": page_count,
            "checked_pages": checks.len(),
            "runs": checks.iter().map(|c| c.runs).sum::<usize>(),
            "refusals": checks.iter().map(|c| c.refusals).sum::<usize>(),
            "editable_pages": checks.iter().filter(|c| c.editable).count(),
        },
    });
    println!("{}", serde_json::to_string_pretty(&document).unwrap_or_default());
}

// ---------------------------------------------------------------------------
// edit
// ---------------------------------------------------------------------------

fn edit_one(
    file: &Path,
    page: usize,
    find: &str,
    replace: &str,
    out: &Path,
    json: bool,
    reemit: bool,
) -> Result<(), Fail> {
    if find.is_empty() {
        return Err(Fail::Error("--find is empty; there is nothing to look for".to_string()));
    }
    if same_file(file, out) {
        return Err(Fail::Error(format!(
            "{} would be both read and written; give --out another path",
            file.display()
        )));
    }

    let document = open(file)?;
    if page >= document.page_count() {
        return Err(Fail::Error(format!(
            "page {page} is past the end of {} (it has {} pages, numbered from 0)",
            file.display(),
            document.page_count()
        )));
    }

    let chars = edit::page_chars(document.pdfium_document(), page)
        .map_err(|err| Fail::Error(format!("page {page}: {err}")))?;
    let (start, end) = locate(&chars, find)?;

    let target = RunTarget { page_index: page, start, end };
    let outcome = match edit::edit_text_with_style(
        document.pdfium_document(),
        file,
        target,
        replace,
        EditStyle { reemit, ..EditStyle::default() },
    ) {
        Ok(outcome) => outcome,
        // The edit path refused: nothing has been written and nothing will be.
        Err(EditError::Refused(refusal)) => {
            return Err(Fail::Refused(format!("[{}] {}", refusal.kind.code(), refusal.message)));
        }
        Err(other) => return Err(Fail::Error(other.to_string())),
    };

    /* The edit path hands the file back untouched when nothing was rewritten, so
       "wrote" has to be checked, not assumed: a run of bytes identical to the input
       is a file that did not change, and saying otherwise is the one thing a writer
       must never do. */
    let before = std::fs::read(file).map_err(|err| Fail::Error(format!("could not read {}: {err}", file.display())))?;
    let changed = before != outcome.bytes;
    std::fs::write(out, &outcome.bytes)
        .map_err(|err| Fail::Error(format!("could not write {}: {err}", out.display())))?;

    let report = &outcome.report;
    if json {
        let document = serde_json::json!({
            "file": file.display().to_string(),
            "out": out.display().to_string(),
            "page": page,
            "find": find,
            "replace": replace,
            "start": start,
            "end": end,
            "font": report.font,
            "font_base": report.font_base,
            "font_size": report.font_size,
            "width_old": report.width_old,
            "width_new": report.width_new,
            "available": report.available,
            "shift": report.shift_next,
            "overrun": report.overrun,
            "used_fallback": report.used_fallback,
            "missing_char": report.missing_char.map(|c| c.to_string()),
            "alignment_divergences": report.alignment_divergences,
            "bytes_written": outcome.bytes.len(),
            "reemit": reemit,
            "changed": changed,
        });
        println!("{}", serde_json::to_string_pretty(&document).unwrap_or_default());
        return Ok(());
    }

    println!("edited page {page} of {}: {find:?} -> {replace:?}", file.display());
    println!("  font    {} ({}), {:.1}pt", report.font_base, report.font, report.font_size);
    println!("  width   {:.2}pt -> {:.2}pt", report.width_old, report.width_new);
    if report.shift_next > 0.0 {
        println!("  shift   +{:.2}pt to the text that follows it", report.shift_next);
    } else if report.overrun > 0.0 {
        println!(
            "  shift   none: nothing followed on the line, and the new text runs {:.2}pt past the free space",
            report.overrun
        );
    } else {
        println!("  shift   none: the new text fits in the space the old text left");
    }
    if report.used_fallback {
        match report.missing_char {
            Some(character) => println!(
                "  face    the page font cannot draw {character:?}, so the bundled fallback font was used"
            ),
            None => println!("  face    the bundled fallback font was used"),
        }
    }
    if report.alignment_divergences > 0 {
        println!(
            "  drift   {} character{} of the text layer did not line up with the content stream",
            report.alignment_divergences,
            plural(report.alignment_divergences)
        );
    }
    if changed {
        println!("  wrote   {} ({} bytes)", out.display(), outcome.bytes.len());
    } else {
        println!(
            "  wrote   nothing: {} is byte-identical to the input, so nothing was rewritten ({} bytes copied)",
            out.display(),
            outcome.bytes.len()
        );
        if !reemit {
            println!("          pass --reemit to draw the run again even though its text is the same");
        }
    }
    Ok(())
}

/// Finds `needle` in the page's text and returns the character range it covers.
///
/// The range is what the app passes to the edit path, so a needle that straddles
/// two runs is handed over as it is: whether that can be served is the edit
/// path's decision, not this tool's.
// ---------------------------------------------------------------------------
// delete
// ---------------------------------------------------------------------------

/// Removes one run through the same core path the app's delete uses.
///
/// The file is written only when the delete succeeded. A refusal prints its reason
/// and writes nothing, which is the whole point: a delete that cannot find its
/// glyphs must never leave a rectangle painted over the page.
fn delete_one(
    file: &Path,
    page: usize,
    find: &str,
    out: &Path,
    json: bool,
) -> Result<(), Fail> {
    if find.is_empty() {
        return Err(Fail::Error("--find is empty; there is nothing to remove".to_string()));
    }
    if same_file(file, out) {
        return Err(Fail::Error(format!(
            "{} would be both read and written; give --out another path",
            file.display()
        )));
    }

    let document = open(file)?;
    if page >= document.page_count() {
        return Err(Fail::Error(format!(
            "page {page} is past the end of {} (it has {} pages, numbered from 0)",
            file.display(),
            document.page_count()
        )));
    }

    let chars = edit::page_chars(document.pdfium_document(), page)
        .map_err(|err| Fail::Error(format!("page {page}: {err}")))?;
    let (start, end) = locate(&chars, find)?;

    let target = RunTarget { page_index: page, start, end };
    let (bytes, reports) = match edit::delete_ranges(document.pdfium_document(), file, page, &[target]) {
        Ok(done) => done,
        Err(EditError::Refused(refusal)) => {
            return Err(Fail::Refused(format!("[{}] {}", refusal.kind.code(), refusal.message)));
        }
        Err(other) => return Err(Fail::Error(other.to_string())),
    };

    std::fs::write(out, &bytes)
        .map_err(|err| Fail::Error(format!("could not write {}: {err}", out.display())))?;

    let report = match reports.first() {
        Some(report) => report,
        None => return Err(Fail::Error("the delete path reported nothing".to_string())),
    };
    if json {
        let document = serde_json::json!({
            "file": file.display().to_string(),
            "out": out.display().to_string(),
            "page": page,
            "find": find,
            "start": start,
            "end": end,
            "old_text": report.old_text,
            "rect": report.rect,
            "covered": report.covered,
            "shift": report.shift,
            "lines_shifted": report.lines_shifted,
            "reason": report.reason,
            "bytes_written": bytes.len(),
        });
        println!("{}", serde_json::to_string_pretty(&document).unwrap_or_default());
        return Ok(());
    }

    println!("deleted page {page} of {}: {find:?}", file.display());
    println!("  text    {:?}", report.old_text);
    println!(
        "  box     [{:.1}, {:.1}, {:.1}, {:.1}]",
        report.rect[0], report.rect[1], report.rect[2], report.rect[3]
    );
    println!("  painted over  {}", if report.covered { "yes" } else { "no" });
    if report.shift > 0.0 {
        println!("  shift   -{:.2}pt to {} line(s) below", report.shift, report.lines_shifted);
    }
    if let Some(reason) = &report.reason {
        println!("  reason  {reason}");
    }
    Ok(())
}

fn locate(chars: &[PageChar], needle: &str) -> Result<(usize, usize), Fail> {
    let text: String = chars.iter().map(|c| c.text.as_str()).collect();
    let haystack: Vec<char> = text.chars().collect();
    let wanted: Vec<char> = needle.chars().collect();
    let mut hits: Vec<usize> = Vec::new();
    if wanted.len() <= haystack.len() {
        for index in 0..=haystack.len() - wanted.len() {
            if haystack[index..index + wanted.len()] == wanted[..] {
                hits.push(index);
            }
        }
    }
    match hits.len() {
        0 => Err(Fail::Error(format!(
            "the text {needle:?} is not on this page; `rn-cli check` lists what is"
        ))),
        1 => {
            let first = hits[0];
            let last = first + wanted.len() - 1;
            Ok((chars[first].index, chars[last].index + 1))
        }
        many => {
            let shown: Vec<String> = hits
                .iter()
                .take(3)
                .map(|hit| {
                    let from = hit.saturating_sub(20);
                    let to = (hit + wanted.len() + 20).min(haystack.len());
                    format!("...{}...", haystack[from..to].iter().collect::<String>())
                })
                .collect();
            Err(Fail::Error(format!(
                "{needle:?} appears {many} times on this page, so it is not one edit: {}",
                shown.join(" | ")
            )))
        }
    }
}

// ---------------------------------------------------------------------------
// Shared
// ---------------------------------------------------------------------------

fn open(file: &Path) -> Result<Document, Fail> {
    Document::open(file).map_err(|err| Fail::Error(format!("{}: {err}", file.display())))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        // `--out` need not exist yet, so a failed canonicalise means "not the same
        // file we opened" as far as this guard is concerned; the open of the input
        // already proved that one exists.
        _ => a == b,
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

/// Cuts a run's text down for a one-line table, keeping the quotes honest.
fn short(text: &str, width: usize) -> String {
    let cleaned: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if cleaned.chars().count() <= width {
        return format!("{cleaned:?}");
    }
    let head: String = cleaned.chars().take(width.saturating_sub(3)).collect();
    format!("{head}...\"")
}