//! The strip the editor draws behind a line, on a real page: how many dark pixels the
//! strip carries before and after the line is cut out of it.
//!
//! PDFIUM_DLL=... cargo run --example suppressed_probe -- <pdf> <page> "<phrase>" <out-dir>

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rustynotes_core::app::Session;
use rustynotes_core::pdf::TileRect;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 4 {
        eprintln!("usage: suppressed_probe <pdf> <page> <phrase> <out-dir>");
        return ExitCode::from(1);
    }
    let pdf = PathBuf::from(&args[0]);
    let page: usize = args[1].parse::<usize>().unwrap_or(1) - 1;
    let phrase = args[2].clone();
    let out = PathBuf::from(&args[3]);
    match run(&pdf, page, &phrase, &out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => { eprintln!("error: {e}"); ExitCode::from(1) }
    }
}

fn run(pdf: &Path, page: usize, phrase: &str, out: &Path) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let (session, _) = Session::open(pdf).map_err(|e| e.to_string())?;
    let chars = session.page_chars(page).map_err(|e| e.to_string())?;
    let joined: String = chars.iter().map(|c| c.text.as_str()).collect();
    let at = joined.find(phrase).ok_or_else(|| format!("phrase {phrase:?} not on page"))?;
    let start = joined[..at].chars().count();
    let end = start + phrase.chars().count();
    let size = session.page_sizes()[page];
    let width = 900u32;
    let scale = width as f32 / size.width;
    let line = chars[start..end].iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, c| {
        [b[0].min(c.bbox[0]), b[1].min(c.bbox[1]), b[2].max(c.bbox[2]), b[3].max(c.bbox[3])]
    });
    let pad = 2.0;
    let x = ((line[0] - pad) * scale).max(0.0) as u32;
    let y = ((size.height - line[3] - pad) * scale).max(0.0) as u32;
    let right = (((line[2] + pad) * scale) as u32).min(width);
    let tile = TileRect { x, y, width: right - x, height: ((line[3] - line[1] + 2.0 * pad) * scale) as u32 };
    let plain = session.page_tile_png(page, width, tile).map_err(|e| e.to_string())?.png;
    let cut = session.suppressed_tile_png(page, width, start, end, tile).map_err(|e| e.to_string())?.png;
    std::fs::write(out.join("strip-plain.png"), &plain).map_err(|e| e.to_string())?;
    std::fs::write(out.join("strip-cut.png"), &cut).map_err(|e| e.to_string())?;
    println!("page {}: {} dark pixels before, {} after, {} pixels changed", page + 1, dark(&plain), dark(&cut), differing(&plain, &cut));
    Ok(())
}

fn differing(a: &[u8], b: &[u8]) -> u32 {
    let (pa, pb) = (pixels(a), pixels(b));
    pa.iter().zip(pb.iter()).filter(|(x, y)| x != y).count() as u32
}

fn pixels(png: &[u8]) -> Vec<[u8; 3]> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().expect("png");
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).expect("frame");
    let channels = if info.color_type == png::ColorType::Rgba { 4 } else { 3 };
    buffer[..info.buffer_size()]
        .chunks_exact(channels)
        .map(|p| [p[0], p[1], p[2]])
        .collect()
}

fn dark(png: &[u8]) -> u32 {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().expect("png");
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).expect("frame");
    let channels = if info.color_type == png::ColorType::Rgba { 4 } else { 3 };
    buffer[..info.buffer_size()]
        .chunks_exact(channels)
        .filter(|p| p[0] < 128 && p[1] < 128 && p[2] < 128)
        .count() as u32
}
