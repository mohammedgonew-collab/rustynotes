# Opening PowerPoint files

A `.pptx` is not a PDF, so RustyNotes turns it into one and shows the PDF. The
conversion is done by a headless LibreOffice that is **not** in the installer: it is a
one-time download the app offers the first time a deck is opened, after which it works
offline.

The original file is only ever read. Notes, marks, versions and the recent list stay
keyed to the deck; every write path refuses a converted document; the converted PDF
lives in the app's cache, keyed by the source path, its length and its modification
time.

## Where the converter comes from

Three realistic routes were weighed. The numbers below were measured on this tree's
build machine, from the official LibreOffice 26.8.4 debs, applying the trim list in
[The trimmed tree](#the-trimmed-tree).

| Route | Download | Hosting | Licence | Verdict |
| --- | --- | --- | --- | --- |
| GitHub release asset on a pack repository | 98 MB | ours (free CDN, anonymous, versioned) | MPL-2.0, redistribution allowed with notice + source pointer | **chosen** |
| Public file host (archive.org, SourceForge, a CDN) | 98 MB | someone else's, with their own retention and rate limits | same | no advantage over GitHub, less control |
| Official TDF build, trimmed on the person's machine | 359 MB (the Windows MSI) | none | none: the person downloads from TDF | fallback, not the default |

**Chosen: a GitHub release asset.** The archive is a trimmed tree zipped by
`scripts/pack-libreoffice.ps1`, published once per LibreOffice version at
`github.com/rustynotes/lo-pack/releases/download/<version>/...`. Anonymous downloads
work without credentials (verified: a `GET` on a public release asset answers `302` to
a signed URL and then `200` with the full body). The pin is a SHA-256 in
`core/src/ppt/pack.rs`; a download that does not match is deleted and the install
fails, so a swapped or truncated asset cannot reach the app.

**Why not the TDF download-and-trim route, honestly.** It is the most defensible
option legally - nothing is redistributed, the person fetches LibreOffice from the
Document Foundation themselves - and it needs no hosting at all. Two facts work against
it as the default:

1. There is no official portable build. TDF publishes a `.msi` (359 MB) and nothing
   else for Windows; "portable LibreOffice" is a community repackaging. So the app would
   download the MSI and run `msiexec /a` to extract it without installing, which works
   but needs ~1.6 GB free while the full tree is expanded before trimming.
2. 359 MB against 98 MB. For the people this app is for - students on metered mobile
   data in Egypt - that is the difference between a download they will accept once and
   one they will abandon.

It stays the designed fallback: `pack.rs` holds a URL and a hash, and the TDF route is
the same code path with a different URL once a build has done the extraction step.

**Licence.** LibreOffice is MPL-2.0. Redistributing a modified binary tree is allowed;
the pack ships `LICENSE` and `NOTICE` from the tree, and `source_url` in the manifest
points at the exact TDF release the tree was built from, which is the written offer for
the source. Nothing is relicensed and no branding is changed.

## The flow

1. He opens a `.pptx` (dialog, recent list, or a tab). The frontend calls
   `open_document`.
2. `commands::renderable` sees the extension. If the converter is missing it answers
   `ppt-needs-engine`; the app opens `PptxSheet`, which says what is needed, how big it
   is, that it is one-time, and what the licence is - before anything is fetched.
3. `ppt_install` starts a thread, returns at once, and emits `ppt://install` with
   `phase`, `received` and `total`. The sheet draws the bar; `ppt_cancel` stops the
   download between chunks and keeps the `.part` file, so the next attempt resumes with
   a `Range` request.
4. When the archive matches its hash it is unpacked beside the live tree and renamed
   into place. The sheet closes and the deck that asked opens by itself.
5. The conversion runs off the main thread (`open_document` is `async` +
   `spawn_blocking`), the PDF opens through the ordinary PDFium path, and the deck is
   never touched.
6. Any failure - declined, offline, checksum, timeout - is reported in the sheet and
   leaves the app exactly as it was: PDFs still open, nothing half-installed.

## The conversion

`soffice --headless --norestore --invisible --nologo --nodefault --nolockcheck
--nofirststartwizard -env:UserInstallation=file:///<per-run profile> --convert-to
pdf:impress_pdf_Export --outdir <temp> <deck>`

- **Per-run profile**: a fresh `UserInstallation` for every conversion, deleted
  afterwards, so one deck's settings never reach the next.
- **No macros, no links, no update check**: written into that profile before the first
  start (`MacroSecurityLevel=3`, `Link/UpdateMode=0`, `AlwaysUpdateLinks=false`,
  `UpdateCheck/AutoCheckEnabled=false`).
- **Hard timeout** of 180 s, then the whole process tree is killed (`taskkill /T /F` on
  Windows; the run gets its own process group on Unix and the group is signalled).
- **Success is the bytes, not the exit code.** LibreOffice exits 0 on a file it could
  not load ("source file could not be loaded" goes to stdout, exit 0 - measured). The
  conversion counts only when the output starts with `%PDF-`.
- **Cache**: `<app data>/ppt/cache/<key>.pdf`, key = SHA-256 of source path + length +
  mtime + package version. A second open is a file read; a saved-over deck gets a new
  key and is converted again. Results land via a `.part` file and a rename.

## The trimmed tree

Removed, keeping Impress and what it draws with:

- **program/**: the other modules (`libswlo`, `libsclo`, `libsmlo`, `libdbulo` and their
  UI/filter libs), Base drivers (MySQL, PostgreSQL, Firebird, JDBC, ODBC), the report
  builder, Python/pyuno, Java bindings, LibreOfficeKit, spell-check dictionaries, the
  presenter console, and the import filters for formats this route never sees
  (WordPerfect, StarOffice, AbiWord, Hangul, MS Works, legacy Word).
- **share/**: `gallery`, `template`, `wizards`, `basic` macros, `xslt`, `Scripts`,
  `wordbook`, `numbertext`, `labels`, `glade`, `dtd`, `psprint`, `xdg`, `prereg`,
  `emojiconfig`, `extensions`, `uno_packages`, `toolbarmode`, `tipoftheday`,
  `theme_definitions`, `classification`, `fingerprint`, the `*.ui` dialog files and the
  UI icon zips.
- **Kept**: `share/registry` (main.xcd), `share/filter`, `share/fonts`, `share/theme(s)`,
  `share/palette`, `share/autocorr`, `share/autotext`, `share/svx`, and
  `share/config/soffice.cfg` minus its `*.ui`.

Measured on LibreOffice 26.8.4 (Linux tree, same content as the Windows one):
**470 MB → 269 MB unpacked, 98 MB as a zip.** Removing `share/config` entirely breaks
the Impress import (it dies inside `libsdlo` during filter detection); removing only its
`*.ui` files does not.

### Proof the removal changes nothing

Two trees of the same LibreOffice 7.3.7.2 - untouched, and with the list above applied -
converted the same decks, and every page was rendered at 72 dpi and compared pixel by
pixel:

| Deck | Slides | Pages identical | Worst page (mean / max channel difference) |
| --- | --- | --- | --- |
| `cardio W1- Sk lab arrythmia-1.pptx` (his, from Drive) | 43 | 43 / 43 | 0 / 0 |
| `MED411 RESTART - merged v3.pptx` (his) | 14 | 14 / 14 | 0 / 0 |
| Arabic deck (5 slides, RTL, table, mixed Latin) | 5 | 5 / 5 | 0 / 0 |

The PDF bytes differ (each export carries its own document ID), the rendered pages do
not: 62 of 62 pages are byte-identical as images.

### Fonts

`share/fonts` is kept whole - 52 MB of the 269 MB - because font substitution is the one
part of a conversion that silently changes layout. The tree carries the metric-compatible
families (Liberation, Carlito/Caladea), OpenSymbol for bullets, and the Arabic faces
(Amiri, Alef, Noto Naskh). On Windows the system's own fonts are found first, so Arial,
Calibri, Times New Roman and Segoe UI resolve natively; the bundled families are the
fallback for everything else.

When a deck asks for a font nobody has, LibreOffice does not fail: fontconfig picks the
closest family, the text keeps its size and position from the substitute's metrics, and
characters the substitute lacks fall back glyph by glyph. A missing Latin font usually
shifts lines slightly; a missing Arabic font is the case that matters, and it is covered
because every Arabic face in the tree is kept and the two the deck is most likely to name
(`Arial`, `Times New Roman`) exist on Windows with Arabic coverage.

## What is not done here

- `pack.rs` carries an empty `sha256` until the first pack build fills it in; an unpinned
  package is never offered (`is_pinned` gates both the sheet and the installer). This
  follows the same rule as the OCR pins in `scripts/fetch-ocr-runtime.ps1`.
- The trim was proved on Linux 7.3 because that is the only build this machine can run;
  the 26.8.4 sizes above are measured from the real 26.8.4 tree. The Windows tree has
  the same layout, and the pack script applies the same list.
