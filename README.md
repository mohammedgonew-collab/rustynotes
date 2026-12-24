# RustyNotes

A desktop PDF annotator for lecture handouts. Click a word in the text layer, attach a note to that
exact place, and export the notes as real PDF annotations.

## Layout

- `core/` — the Rust core: model, SQLite sidecar store, PDF text and rendering, export, and `app.rs`
  (the session layer the UI talks to). No Tauri and no UI framework in here, so it is testable on its
  own: `cd core && cargo test`.
- `src-tauri/` — the Tauri 2 shell: commands and the `rnpage://` page-image protocol.
- `src/` — the React + TypeScript frontend. `bridge.ts` is the only place that calls into Rust.

## Running it on Windows

Prerequisites: Node 20+, Rust (stable, MSVC toolchain), and the Microsoft C++ Build Tools
("Desktop development with C++"). WebView2 is already on Windows 10/11.

    npm install
    npm run tauri dev

The first build compiles Tauri and takes several minutes; later builds are fast.

## Notes

- Notes live in a sidecar SQLite file next to the PDF: `<name>.notes.sqlite`. The PDF itself is never
  modified until you export.
- If the PDF changes, the stored hash no longer matches. The app says so and still opens your notes.
- `npm run dev` alone runs the frontend in a browser with a mock backend (one real rendered page), for
  design work without Rust.

## Turning on the Drive folder

The app can list and download the PDFs of a Drive folder that is shared by link. It is off until it has a
Google API key of its own; none ships with the app.

1. In the Google Cloud console, create a project (or pick one) and enable the **Google Drive API** for it.
2. Under **APIs & Services -> Credentials**, create an **API key**.
3. In the app, open **Settings**, expand **Advanced**, and paste the key into the **Drive API key** field.
   It is saved on that machine and used from then on.
4. To supply the key without pasting it, set `RUSTYNOTES_DRIVE_API_KEY` in the environment before launching
   the app. A key saved in Settings wins over the variable.

With no key the Drive panel says it needs one; the rest of the app is unaffected.

## Building the Windows installer

The installer is built on GitHub Actions (`.github/workflows/build-windows.yml`): Actions → **build-windows** → **Run workflow**.
It produces `RustyNotes_<version>_x64_en-US.msi` and `RustyNotes_<version>_x64-setup.exe`, where `<version>`
is `version` in `src-tauri/tauri.conf.json` (the same number the app shows in About), and uploads them as the
`rustynotes-windows-installers` artifact of the run.

The app renders pages with PDFium, which is a separate native library. The workflow downloads `pdfium.dll` and
`src-tauri/tauri.conf.json` bundles it next to the executable. For a local `npm run tauri build`, put the same
`pdfium.dll` in `src-tauri/` first, or set the `PDFIUM_DLL` environment variable to its full path.
