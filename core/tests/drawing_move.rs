//! Moving one drawing by editing the content stream. Every page here is synthetic.
use rustynotes_core::app::Session;
use rustynotes_core::pdf::drawing_move::{check_candidate, drawings_on_page, move_drawing, Drawing, DrawingKind};

const RICH: &[u8] = include_bytes!("fixtures/rewrite_damage.pdf");

/// Numbered objects, object 1 the catalog, with a correct xref.
fn pdf(objects: &[(usize, String)]) -> Vec<u8> {
    let size = objects.iter().map(|o| o.0).max().unwrap() + 1;
    let (mut out, mut at) = (b"%PDF-1.6\n".to_vec(), vec![None; size]);
    for (n, body) in objects {
        at[*n] = Some(out.len());
        out.extend(format!("{n} 0 obj\n{body}\nendobj\n").bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").bytes());
    for entry in &at[1..] {
        out.extend(entry.map_or("0000000000 00000 f \n".into(), |o| format!("{o:010} 00000 n \n")).bytes());
    }
    out.extend(format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes());
    out
}

fn stream(dict: &str, data: &str) -> String {
    format!("<< {dict} /Length {} >>\nstream\n{data}\nendstream", data.len())
}

fn one_page(page_extra: &str, content: &str) -> Vec<u8> {
    pdf(&[
        (1, "<< /Type /Catalog /Pages 2 0 R >>".into()),
        (2, "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".into()),
        (3, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R {page_extra} /Resources << /Pattern << /P0 5 0 R >> /XObject << /Fm0 6 0 R /Im0 7 0 R >> >> >>")),
        (4, stream("", content)),
        (5, stream("/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 8 8] /XStep 8 /YStep 8 /Resources << >>", "0 0 4 4 re f")),
        (6, stream("/Type /XObject /Subtype /Form /BBox [0 0 10 10]", "0 0 10 10 re f")),
        (7, stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /ASCIIHexDecode", "ff0000>")),
    ])
}

fn content(bytes: &[u8], page: u32) -> String {
    let doc = lopdf::Document::load_mem(bytes).unwrap();
    String::from_utf8_lossy(&doc.get_page_content(doc.get_pages()[&page])).trim_end().to_string()
}

fn last(bytes: &[u8], kind: DrawingKind) -> Drawing {
    drawings_on_page(bytes, 0).unwrap().into_iter().rev().find(|d| d.kind == kind).unwrap()
}

fn moved_by(a: &Drawing, b: &Drawing, x: f32, y: f32) {
    let near = |p: f32, q: f32| (p - q).abs() < 0.01;
    assert!(near(b.bbox.x0 - a.bbox.x0, x) && near(b.bbox.y0 - a.bbox.y0, y), "{:?} -> {:?}", a.bbox, b.bbox);
}

#[test]
fn only_the_wrapper_is_added_and_repeated_moves_never_nest() {
    let bar = last(RICH, DrawingKind::Path);
    let (once, report) = move_drawing(RICH, 0, &bar, 300.0, 0.0).unwrap();
    if let Ok(dir) = std::env::var("DAMAGE_OUT") {
        std::fs::write(format!("{dir}/moved.pdf"), &once).unwrap();
    }
    let wrapped = "q 1 0 0 1 300 0 cm\n40 80 100 30 re f\nQ";
    assert_eq!(content(&once, 1), content(RICH, 1).replace("40 80 100 30 re f", wrapped));
    assert_eq!(content(&once, 2), content(RICH, 2));
    moved_by(&bar, &report.drawing, 300.0, 0.0);
    let (twice, second) = move_drawing(&once, 0, &report.drawing, 10.0, 5.0).unwrap();
    assert!(content(&twice, 1).contains("q 1 0 0 1 310 5 cm\n40 80 100 30 re f\nQ"));
    let (back, _) = move_drawing(&twice, 0, &second.drawing, -310.0, -5.0).unwrap();
    assert_eq!(content(&back, 1), content(RICH, 1));
    assert!(move_drawing(&once, 0, &bar, 1.0, 0.0).unwrap_err().to_string().contains("[stale]"));
}

#[test]
fn a_small_nudge_on_a_wide_picture_is_not_dropped() {
    // the picture's own unit is 500 points wide, so 0.3 points is 0.0006 of it
    let file = one_page("", "q 500 0 0 400 50 50 cm /Im0 Do Q");
    let picture = last(&file, DrawingKind::Image);
    let (once, report) = move_drawing(&file, 0, &picture, 0.3, 0.0).unwrap();
    moved_by(&picture, &report.drawing, 0.3, 0.0);
    let (back, _) = move_drawing(&once, 0, &report.drawing, -0.3, 0.0).unwrap();
    assert_eq!(content(&back, 1), content(&file, 1));
}

#[test]
fn shared_streams_and_inherited_resources_are_left_alone() {
    let page = "<< /Type /Page /Parent 2 0 R /Contents [5 0 R 6 0 R] >>";
    let file = pdf(&[
        (1, "<< /Type /Catalog /Pages 2 0 R >>".into()),
        (2, "<< /Type /Pages /Count 2 /Kids [3 0 R 4 0 R] /MediaBox [0 0 612 792] /Resources << /XObject << /Im0 7 0 R >> >> >>".into()),
        (3, page.into()),
        (4, page.into()),
        // the first stream leaves a transform in force for the second
        (5, stream("", "q 2 0 0 2 0 0 cm")),
        (6, stream("", "q 60 0 0 40 100 100 cm /Im0 Do Q Q")),
        (7, stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask 8 0 R /Filter /ASCIIHexDecode", "00ff00>")),
        (8, stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /ASCIIHexDecode", "80>")),
    ]);
    let picture = last(&file, DrawingKind::Image);
    let (out, report) = move_drawing(&file, 0, &picture, 30.0, -10.0).unwrap();
    moved_by(&picture, &report.drawing, 30.0, -10.0);
    assert!(content(&out, 1).contains("q 1 0 0 1 0.25 -0.125 cm\n/Im0 Do\nQ"));
    assert_eq!(content(&out, 2), content(&file, 2));
}

#[test]
fn a_rotated_cropped_page_moves_by_what_is_on_screen() {
    for (rotate, x, y) in [(90, -25.0, 15.0), (180, -15.0, -25.0), (270, 25.0, -15.0)] {
        // mirrored, then turned 45 degrees
        let file = one_page(
            &format!("/Rotate {rotate} /CropBox [20 30 600 760]"),
            "q 1 0 0 -1 0 800 cm 0.7 0.7 -0.7 0.7 300 200 cm 0 0 50 30 re f Q",
        );
        let shape = last(&file, DrawingKind::Path);
        let (_, report) = move_drawing(&file, 0, &shape, 15.0, 25.0).unwrap();
        moved_by(&shape, &report.drawing, x, y);
    }
}

#[test]
fn a_file_with_object_streams_moves_too() {
    let mut doc = lopdf::Document::load_mem(RICH).unwrap();
    let mut packed = Vec::new();
    doc.save_modern(&mut packed).unwrap();
    assert!(packed.windows(6).any(|w| w == b"ObjStm"));
    move_drawing(&packed, 0, &last(&packed, DrawingKind::Path), 300.0, 0.0).unwrap();
}

#[test]
fn every_refusal_is_named_and_overhang_only_warns() {
    let refusal = |content: &str, kind, dx: f32| {
        let file = one_page("", content);
        move_drawing(&file, 0, &last(&file, kind), dx, 0.0).unwrap_err().to_string()
    };
    use DrawingKind::{Form, Image, Path};
    for (content, kind, dx, tag) in [
        ("10 10 50 20 re f", Path, 700.0, "[off_page]"),
        ("10 10 50 20 re W f", Path, 5.0, "[clip_path]"),
        ("/Pattern cs /P0 scn 10 10 50 20 re f", Path, 5.0, "[pattern]"),
        ("q /Fm0 Do Q", Form, 5.0, "[form]"),
        ("q 100 100 80 60 re W n q 80 0 0 60 100 100 cm /Im0 Do Q Q", Image, 5.0, "[clipped]"),
        ("q 100 100 m 200 100 l 150 200 l h W n 120 110 20 20 re f Q", Path, 5.0, "[clip_unknown]"),
    ] {
        let why = refusal(content, kind, dx);
        assert!(why.contains(tag), "{tag}: {why}");
    }
    let file = one_page("", "10 10 50 20 re f");
    let (_, report) = move_drawing(&file, 0, &last(&file, Path), -30.0, 0.0).unwrap();
    assert!(report.warnings.iter().any(|w| w.contains("[overhang]")), "{:?}", report.warnings);
    let signed = one_page("/Sig << /ByteRange [0 1 2 3] >>", "10 10 50 20 re f");
    let mut doc = lopdf::Document::load_mem(&signed).unwrap();
    doc.add_object(lopdf::dictionary! { "Type" => "Sig", "ByteRange" => vec![0.into()] });
    let mut signed = Vec::new();
    doc.save_to(&mut signed).unwrap();
    assert!(move_drawing(&signed, 0, &last(&signed, Path), 5.0, 0.0).unwrap_err().to_string().contains("[signed]"));
}

#[test]
fn the_gate_catches_a_recolour_that_counts_miss() {
    let mut doc = lopdf::Document::load_mem(RICH).unwrap();
    let page = doc.get_pages()[&1];
    let black = content(RICH, 1).replace("0.1 0.9 0.2 0.05 k", "0 0 0 1 k");
    let id = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), black.into_bytes()));
    doc.get_object_mut(page).unwrap().as_dict_mut().unwrap().set("Contents", id);
    let mut candidate = Vec::new();
    doc.save_to(&mut candidate).unwrap();
    let elsewhere = last(RICH, DrawingKind::Path).bbox;
    let why = check_candidate(RICH, &candidate, 0, &[elsewhere]).unwrap_err().to_string();
    assert!(why.contains("[pixels]"), "{why}");
}

#[test]
fn one_move_one_undo_one_redo_through_the_app() {
    let dir = std::env::temp_dir().join(format!("rn-drawing-move-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("page.pdf");
    std::fs::write(&path, RICH).unwrap();
    let (mut session, _) = Session::open(&path).unwrap();
    let read = |session: &Session| (content(&std::fs::read(&path).unwrap(), 1), last_of(session));
    fn last_of(session: &Session) -> Drawing {
        session.page_drawings(0).unwrap().into_iter().rev().find(|d| d.kind == DrawingKind::Path).unwrap()
    }
    let (original, bar) = read(&session);

    let (_, mut first) = session.move_drawing(0, &bar, 100.0, 0.0).unwrap();
    let (moved, at) = read(&session);
    moved_by(&bar, &at, 100.0, 0.0);

    let file = std::fs::read(&path).unwrap();
    assert!(session.move_drawing(0, &at, 5000.0, 0.0).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), file, "a refused move wrote something");

    session.undo_drawing_move(&mut first).unwrap();
    assert_eq!(read(&session).0, original);
    assert!(session.undo_drawing_move(&mut first).is_err(), "undone twice");
    session.redo_drawing_move(&mut first).unwrap();
    assert_eq!(read(&session).0, moved);

    // a later move of the same drawing has to be undone first
    let (_, mut second) = session.move_drawing(0, &read(&session).1, 0.0, 20.0).unwrap();
    assert!(session.undo_drawing_move(&mut first).unwrap_err().to_string().contains("[stale]"));
    session.undo_drawing_move(&mut second).unwrap();
    session.undo_drawing_move(&mut first).unwrap();
    assert_eq!(read(&session).0, original);
    std::fs::remove_dir_all(&dir).ok();
}
