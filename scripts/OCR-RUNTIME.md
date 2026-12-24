# OCR runtime: what ships, where it comes from, what it costs

RustyNotes recognises pages with tesseract, loaded at runtime from beside the
executable (`core/src/ocr/engine.rs`). The app itself links nothing OCR-related,
so the installer carries the engine as data.

## Pinned inputs

The engine is built from source by vcpkg, at the baseline pinned in `vcpkg.json`.
That is what keeps the payload inside the 25 MB budget: the prebuilt installers we
tried are 100+ MB because they link archives, ICU and a full codec set.

| Piece | Version | Source | Licence |
| --- | --- | --- | --- |
| tesseract | 5.5.6 | vcpkg port `tesseract`, default features off (no curl, no libarchive, no training tools) | Apache-2.0 |
| leptonica | 1.87.0#1 | vcpkg port `leptonica`, default features (gif, openjpeg, webp) | BSD-2-Clause |
| codecs | libjpeg-turbo, libpng, tiff, zlib, giflib, openjpeg, webp | vcpkg ports, pulled by leptonica | BSD/zlib-style, see each port |
| vcpkg baseline | `d0ea64a3e4df914ed4c7338015edfee54def1a87` | `builtin-baseline` in `vcpkg.json` | MIT (vcpkg) |
| English model, tessdata_fast | commit `923915d4ced2a7235221788285785a29c4a42d4a` | https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/923915d4ced2a7235221788285785a29c4a42d4a/eng.traineddata | Apache-2.0 |
| Arabic model, tessdata_fast | same commit | https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/923915d4ced2a7235221788285785a29c4a42d4a/ara.traineddata | Apache-2.0 |
| Arabic text-layer face | Noto Naskh Arabic Regular | `core/assets/NotoNaskhArabic-Regular.ttf` (embedded into PDFs, not the installer) | SIL OFL 1.1 |

Model checksums: eng `7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2`,
ara `e3206d3dc87fd50c24a0fb9f01838615911d25168f4e64415244b67d2bb3e729`.

### The installer source, kept but not shipped

`-Source installer` still fetches the UB Mannheim 5.4.0 build
(`c885fff6998e0608ba4bb8ab51436e1c6775c2bafc2559a19b423e18678b60c9`) and its
26-file import closure, for comparison when a static build misbehaves. Its engine
DLL is `libtesseract-5.dll`, 101,471,336 bytes, 119,823,773 bytes with its
dependencies. It is not shippable and the workflow does not use it.

## Which DLLs ship, and why

The engine library in the pinned build is `libtesseract-5.dll`, not `tesseract.dll`.
That was checked by extracting the installer: 57 DLLs, none named `tesseract.dll`.

Only the engine's import closure is copied, computed from the pinned build by
following its PE import tables:

- `libtesseract-5.dll` - the engine.
- `libleptonica-6.dll` - the image library tesseract is built on.
- image codecs leptonica loads: `libpng16-16`, `libjpeg-8`, `libtiff-6`, `libwebp-7`,
  `libwebpmux-3`, `libsharpyuv-0`, `libgif-7`, `libopenjp2-7`, `libjbig-0`,
  `libLerc`, `libdeflate`.
- tesseract's own reader: `libarchive-13`, `libb2-1`, `libbz2-1`, `libcrypto-3-x64`,
  `libexpat-1`, `libiconv-2`, `liblz4`, `liblzma-5`, `libzstd`, `zlib1`.
- the MinGW runtime: `libgcc_s_seh-1`, `libstdc++-6`, `libwinpthread-1`.

Windows resolves every import at load time, so a missing one of these is a load
failure, not a degraded feature. The NSIS plugin DLLs in the installer
(`INetC`, `LangDLL`, `StartMenu`, `System`, `UserInfo`, `nsDialogs`) are installer
machinery and are never copied.

## Language data policy: pinned files only

The installer carries its own `tessdata` (`eng`, `osd`, plus Java tools). None of it
is used. `src-tauri/resources/tessdata` is built solely from the pinned
tessdata_fast files for `eng` and `ara`, so the models in the installer are exactly
the ones in the table above and nothing else. `osd` is not shipped because the app
always recognises upright pages with page segmentation mode 3.

## Layout in the build

`scripts/fetch-ocr-runtime.ps1` writes:

```
src-tauri/resources/tesseract/*.dll      -> beside rustynotes.exe
src-tauri/resources/tessdata/eng.traineddata
src-tauri/resources/tessdata/ara.traineddata   -> <exe>/tessdata/
```

`src-tauri/tauri.conf.json` maps them there (`bundle.resources` object form):
DLLs to the resource root, which on Windows is the executable's folder, and the
models to a `tessdata` subfolder, which is where `Engine::open_default` looks.
`pdfium.dll` keeps its existing root placement.

## Size

Budget: 25 MB for the staged payload (engine DLLs + both models), enforced by
`-MaxOcrBytes 26214400` in the workflow. The models are 5.5 MB of that, so the
engine and its dependencies have about 19 MB to live in. The previous source spent
114 MB on the engine alone.

Measured for the vcpkg build: filled in from the first green run. If it lands over
budget the fetch fails with the number, and the next move is to trim leptonica's
default features (openjpeg and webp) rather than raise the budget.

## Updating

Bump the `builtin-baseline` in `vcpkg.json` and the vcpkg `ref` in the workflow
together, and the tessdata commit plus checksums in `fetch-ocr-runtime.ps1`. Update
the table above and let CI prove it. Never fetch an unpinned URL: a floating
`latest` would change the shipped bytes without a commit.
