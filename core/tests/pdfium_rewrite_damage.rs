//! The page damage `PDFium`'s content rewrite does on move and delete.
//! See `docs/pdfium-rewrite-damage.md`. Synthetic fixture only.
use rustynotes_core::pdf::{object_edit::{self, ObjectKind}, Document};
use std::path::Path;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rewrite_damage.pdf");

fn shipped(op: &str) -> Vec<u8> {
    let doc = Document::open(Path::new(FIXTURE)).unwrap();
    let pd = doc.pdfium_document();
    let objects = object_edit::objects_on_page(pd, 0).unwrap();
    // the orange bar: last path on the page, painted after everything else
    let t = objects.iter().rev().find(|o| o.kind == ObjectKind::Path).unwrap();
    let anchor = ((t.bbox.x0 + t.bbox.x1) / 2.0, (t.bbox.y0 + t.bbox.y1) / 2.0);
    let bytes = match op {
        "move" => object_edit::move_object(pd, 0, t.index, anchor, 300.0, 0.0, false),
        _ => object_edit::delete_object(pd, 0, t.index, anchor),
    }
    .unwrap();
    if let Ok(dir) = std::env::var("DAMAGE_OUT") {
        std::fs::write(Path::new(&dir).join(format!("shipped_{op}.pdf")), &bytes).unwrap();
    }
    bytes
}

fn content(bytes: &[u8]) -> String {
    let doc = lopdf::Document::load_mem(bytes).unwrap();
    let page = doc.get_pages()[&1];
    String::from_utf8_lossy(&doc.get_page_content(page)).into_owned()
}

/// Passes today. Fails on the day move and delete stop damaging the page.
#[test]
fn shipped_move_and_delete_still_damage_the_page() {
    for op in ["move", "delete"] {
        let after = content(&shipped(op));
        for lost in [" sh", "BI ", " k ", " scn", " Tc", " Tw"] {
            assert!(!after.contains(lost), "{op} kept {lost:?}");
        }
    }
}

/// The proof of a fix: run with `--ignored`. Fails today.
#[test]
#[ignore = "move and delete still go through PDFium's rewrite"]
fn move_and_delete_keep_the_rest_of_the_page() {
    for op in ["move", "delete"] {
        let after = content(&shipped(op));
        for kept in ["sh", "BI ", " k ", "scn", "Tc", "Tw"] {
            assert!(after.contains(kept), "{op} lost {kept:?}");
        }
    }
}
