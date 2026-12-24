// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod drive_smoke;
mod ocr_smoke;

fn main() {
    // `--ocr-smoke` is the only thing that runs before Tauri: it recognises one
    // page, prints what it found and exits, so a build can be proved without a
    // window. Everything else goes straight to the app.
    if let Some(request) = ocr_smoke::request(std::env::args().skip(1)) {
        std::process::exit(ocr_smoke::run(request));
    }
    // `--drive-smoke` is the same idea for the cloud side: list a shared Drive
    // folder, download one PDF from it and print a checksum, so a build can be
    // proved against the real Drive API without a window and without a person.
    if let Some(request) = drive_smoke::request(std::env::args().skip(1)) {
        std::process::exit(drive_smoke::run(request));
    }
    rustynotes_lib::run()
}
