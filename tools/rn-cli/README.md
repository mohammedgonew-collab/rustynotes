# rn-cli

A headless command-line window into RustyNotes' text-edit path, for running
experiments on real PDFs on a Linux box with no display.

It does not reimplement anything. Both subcommands call the same
`rustynotes_core::pdf::edit` functions the desktop app calls through `Session`:
`page_chars` to read a page, and `edit_text_with_style` to rewrite a run. Every
decision - which run can be resolved, whether the font can draw the new text,
whether the new text fits, what is refused and why - is made by that code. This
crate finds runs, prints what came back, and writes the bytes.

No Tauri, no GTK, no windowing system, no display.

## What it does

```
rn-cli check <file.pdf> [--page N] [--json]
```

For each page: how many text runs the edit path can see, whether the page is
fully editable, and for every run the path refuses, the reason with the run's
text and font. A run is one stretch of one line drawn in one face - the unit the
app's click turns into an edit.

`check` asks the path a question rather than performing an edit: each run is
offered back to it as its own text. That exercises the resolution, the font, the
block layout and the room on the line, and rewrites nothing, so the file on disk
is never touched.

```
rn-cli edit <file.pdf> --page N --find "old text" --replace "new text" --out out.pdf [--json]
```

Applies one edit through that same path and writes the result to `--out`. On
success it prints the measured old width, the new width, and what happened to the
text that follows. On a refusal it prints the reason, writes no file, and exits
non-zero.

Exit codes: `0` done, `1` the edit path refused the edit, `2` usage or I/O error.

## Building it on a fresh Linux box

Needs Rust stable (1.75 or newer) and a C compiler. Debian/Ubuntu:

```sh
sudo apt-get update
sudo apt-get install -y build-essential curl git
```

`build-essential` is for `rusqlite`, which compiles SQLite from source. Nothing
else is needed for the GUI: there is none to need.

PDFium is a shared library, loaded at run time, and it is not part of the
repository. Get the prebuilt Linux build:

```sh
curl -L -o /tmp/pdfium.tgz \
  https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-linux-x64.tgz
mkdir -p /tmp/pdfium && tar -xzf /tmp/pdfium.tgz -C /tmp/pdfium
export PDFIUM_DLL=/tmp/pdfium/lib/libpdfium.so
```

`libpdfium.so` is built against nothing but glibc, libm, libpthread and libgcc,
so no extra system packages are involved. `rn-cli` looks for the library in
`$PDFIUM_DLL` first and next to its own binary second, so this also works:

```sh
cp /tmp/pdfium/lib/libpdfium.so target/debug/
```

Then, from the repository root:

```sh
cargo build -p rn-cli
cargo test -p rn-cli
```

`cargo test -p rn-cli` needs the same `PDFIUM_DLL` (or the copy next to the
binary), because the tests run the real binary against the real library.

## Running it

```sh
# Everything the edit path can and cannot serve, page by page
target/debug/rn-cli check handout.pdf

# One page, machine-readable
target/debug/rn-cli check handout.pdf --page 3 --json

# One edit, written to a new file
target/debug/rn-cli edit handout.pdf --page 0 \
  --find "Hello" --replace "Hi" --out edited.pdf
```

`check` on the fixture that ships with the tests:

```
tools/rn-cli/tests/fixtures/sample.pdf: 3 pages

page 0  2 runs  fully editable
  ok       "Hello"                              NotoSansLatin (F1) 12.0pt  width 29.11pt  free 38.00pt
  ok       "world"                              LiberationSerifLatin (F2) 12.0pt  width 28.00pt  free 502.00pt

page 1  1 run  fully editable
  ok       "Second page of the fixture"         NotoSansLatin (F1) 12.0pt  width 148.86pt  free 540.00pt

page 2  1 run  NOT fully editable: 1 refusal
  REFUSED  "Inside a form"                      NotoSansLatin 12.0pt  [alignment] the selected run could not be located in the content stream

summary: 3 pages, 2 fully editable, 1 refusal in 4 runs
```

The last line is the one to quote: total pages, how many are fully editable,
and how many refusals the path raised across how many runs. With `--page N` it
says how many of the document's pages were checked, so a scoped run cannot be
mistaken for a whole-file verdict.

`free` is the room the edit path found between the run and the next text on its
line. `ok*` marks a run whose text the page font cannot draw, so an edit there
would be set in the bundled fallback font.

The refusal codes are the path's own: `empty_text`, `no_printable_chars`,
`alignment`, `multi_run`, `no_room`, `unsupported_layout`.

## Which numbers depend on the fonts

Two kinds of answer come out of `check`, and they do not age the same way.

Structural, and the same on any checkout: the run count per page, the text and
font of each run, whether a page is fully editable, and every refusal code and
message. These follow the page's content stream and its text layer, nothing else.

Font-dependent: `width`, `free`, and whether a run is marked `ok*`. These are
the advances the file's own font gives, so they move if the font does - a
subset, a different cut of the same family, or the bundled fallback face. The
numbers in the sample above come from the fixture's embedded subsets, not from
`core/assets`; if a checkout carries different subsets there, the widths in a
fallback edit move with them while every status stays put.

That distinction is why the tests assert statuses, texts and refusal codes, and
not the width figures.

## What it is not

It is a window, not a change. Nothing here decides anything the app would decide
differently, and the app's own behaviour is untouched. The two additions to the
repository are this crate and the workspace manifest that lets
`cargo build -p rn-cli` run from the root (`src-tauri` is excluded from that
workspace so a GUI toolchain is never required).

The one field added to `core` is `shift_next` / `overrun` on `EditReport`: the
edit path already computed both, and without them the CLI would have had to
recompute a number the path had in hand. They are extra fields on a report the
app already serialises; nothing reads them unless they are asked for.

## The fixture

`tests/fixtures/sample.pdf` is checked in: three pages, one of which draws its
text inside a Form XObject so the edit path refuses it, and one with two runs on
one line in two faces. Its two fonts are subsets of `core/assets/NotoSans-Latin.ttf`
and `core/assets/LiberationSerif-Latin.ttf`, embedded so the edit path reuses the
page's own face instead of falling back - a run measured in the fallback face does
not have the width the page draws, which changes what the fit check decides.

`tests/fixtures/make_fixture.py` regenerates it (needs `pip install fonttools`) and
documents what each page is for. It reads the advances out of those two assets, so
a fixture rebuilt on a checkout with different subsets carries those subsets'
widths.
