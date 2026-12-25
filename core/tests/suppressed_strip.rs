//! The strip the editor draws behind the line it is editing has no glyphs of that line.
//!
//! Entering edit mode used to leave the page's own glyphs visible under the editor, so
//! the line was drawn twice on one baseline. The editor now covers the box with the page
//! rendered again from a scratch copy that has the line's characters cut out. This reads
//! the pixels back: the strip must carry fewer dark pixels than the same strip of the
//! untouched page.

mod common;

use common::{build_page, page_on_disk};
use rustynotes_core::app::Session;
use rustynotes_core::pdf::TileRect;

const LINE: &str = "Rejoin the rest of the bowel so food continues as normal.";

fn dark_pixels(png: &[u8]) -> u32 {
    let decoder = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = decoder.read_info().expect("the strip is a PNG");
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).expect("the strip decodes");
    let channels = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        other => panic!("unexpected colour type {other:?}"),
    };
    let mut dark = 0;
    for pixel in buffer[..info.buffer_size()].chunks_exact(channels) {
        if pixel[0] < 128 && pixel[1] < 128 && pixel[2] < 128 {
            dark += 1;
        }
    }
    dark
}

#[test]
fn the_strip_behind_the_editor_has_no_glyphs_of_the_line() {
    let path = page_on_disk("suppressed", build_page(Some((LINE, 72.0, 660.0))));
    let (session, _) = Session::open(&path).expect("open the page");
    let chars = session.page_chars(0).expect("page chars");
    let text: String = chars.iter().map(|c| c.text.as_str()).collect();
    let at = text.find("Rejoin").expect("the word is on the page");
    let (start, end) = (at, at + "Rejoin".chars().count());

    let width = 900u32;
    let size = session.page_sizes()[0];
    let (page_w, page_h) = (size.width, size.height);
    let scale = width as f32 / page_w;
    let line = chars
        .iter()
        .filter(|c| (c.bbox[1] - chars[at].bbox[1]).abs() < 2.0)
        .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, c| {
            [b[0].min(c.bbox[0]), b[1].min(c.bbox[1]), b[2].max(c.bbox[2]), b[3].max(c.bbox[3])]
        });
    let pad = 2.0;
    let x = ((line[0] - pad) * scale).max(0.0) as u32;
    let y = ((page_h - line[3] - pad) * scale).max(0.0) as u32;
    let right = (((line[2] + pad) * scale) as u32).min(width);
    let tile = TileRect {
        x,
        y,
        width: right - x,
        height: ((line[3] - line[1] + 2.0 * pad) * scale) as u32,
    };

    let plain = session.page_tile_png(0, width, tile).expect("the page's own strip").png;
    let cut = session
        .suppressed_tile_png(0, width, start, end, tile)
        .expect("the strip with the line cut out")
        .png;

    let before = dark_pixels(&plain);
    let after = dark_pixels(&cut);
    assert!(before > 0, "the untouched strip has no glyphs at all, so the test proves nothing");
    assert!(
        after < before,
        "the strip still carries the line's glyphs: {before} dark pixels before, {after} after"
    );
}
