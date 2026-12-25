//! Shared harness for the wrap tests: a page built inside the test, and the page read
//! back through the library.
//!
//! Each scenario is its own test binary, because the library is bound once per process
//! and opening several documents in one process is what made a single suite hang.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use rustynotes_core::pdf::edit;
use rustynotes_core::pdf::Document as OpenDocument;

/// The face the page carries. Liberation Sans is metric-compatible with Arial, and it
/// ships with the app.
pub const FACE: &[u8] = include_bytes!("../../assets/LiberationSans-Regular.ttf");
pub const SIZE: i64 = 20;
/// The page's own line pitch.
pub const PITCH: f64 = 30.24;

/// Advances for the ASCII range, in thousandths of an em, read from the face itself so
/// the page's `/Widths` are the widths the reader will draw with.
pub fn widths() -> Vec<Object> {
    let face = ttf_parser::Face::parse(FACE, 0).expect("the bundled face parses");
    let upem = f32::from(face.units_per_em());
    (32..=255)
        .map(|code| {
            let advance = u8::try_from(code)
                .ok()
                .and_then(|b| face.glyph_index(char::from(b)))
                .and_then(|gid| face.glyph_hor_advance(gid))
                .map(|a| f32::from(a) / upem * 1000.0)
                .unwrap_or(600.0);
            Object::Integer(i64::from(advance.round() as i32))
        })
        .collect()
}

/// `/ToUnicode` for the page: every code 32..255 stands for the character of the same
/// number, which is what WinAnsi does for ASCII.
pub fn to_unicode() -> Vec<u8> {
    let mut cmap = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<00> <FF>\nendcodespacerange\n",
    );
    let mut lines = String::new();
    let mut count = 0;
    for code in 32..=255u16 {
        lines.push_str(&format!("<{:02X}> <{:04X}>\n", code, code));
        count += 1;
        if count % 100 == 0 {
            cmap.push_str(&format!("{count} beginbfchar\n{lines}endbfchar\n"));
            lines.clear();
        }
    }
    if !lines.is_empty() {
        let n = lines.lines().count();
        cmap.push_str(&format!("{n} beginbfchar\n{lines}endbfchar\n"));
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    cmap.into_bytes()
}

/// One sheet: the box's own line, and a second line placed by the caller.
pub fn build_page(second: Option<(&str, f64, f64)>) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();

    let program_id = doc.add_object(Stream::new(dictionary! {}, FACE.to_vec()));
    if let Ok(Object::Stream(stream)) = doc.get_object_mut(program_id) {
        let _ = stream.compress();
    }
    let descriptor_id = doc.add_object(dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => "LiberationSans",
        "Flags" => 32,
        "FontBBox" => vec![(-500).into(), (-300).into(), 1200.into(), 1000.into()],
        "ItalicAngle" => 0,
        "Ascent" => 905,
        "Descent" => -212,
        "CapHeight" => 729,
        "StemV" => 80,
        "FontFile2" => program_id,
    });
    let to_unicode_id = doc.add_object(Stream::new(dictionary! {}, to_unicode()));
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "TrueType",
        "BaseFont" => "LiberationSans",
        "Encoding" => "WinAnsiEncoding",
        "FirstChar" => 32,
        "LastChar" => 255,
        "Widths" => widths(),
        "FontDescriptor" => descriptor_id,
        "ToUnicode" => to_unicode_id,
    });

    let mut operations = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), SIZE.into()]),
        Operation::new("Td", vec![72.into(), 700.into()]),
        Operation::new("Tj", vec![Object::string_literal("Enhance the health and")]),
    ];
    if let Some((text, x, y)) = second {
        operations.push(Operation::new(
            "Tm",
            vec![1.into(), 0.into(), 0.into(), 1.into(), x.into(), y.into()],
        ));
        operations.push(Operation::new("Tj", vec![Object::string_literal(text)]));
    }
    operations.push(Operation::new("ET", vec![]));

    let content = Content { operations };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap_or_default()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
        "Contents" => content_id,
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);

    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).expect("serialise the page");
    bytes
}

pub fn page_on_disk(tag: &str, bytes: Vec<u8>) -> PathBuf {
    let path = std::env::temp_dir().join(format!("rn-added-line-{tag}-{}.pdf", std::process::id()));
    std::fs::write(&path, bytes).expect("write the page");
    path
}

pub fn sha(path: &Path) -> String {
    use sha2::Digest;
    let bytes = std::fs::read(path).expect("read the file");
    format!("{:x}", sha2::Sha256::digest(&bytes))
}

/// The page as the reader sees it, read once.
pub struct Page {
    pub chars: Vec<(char, [f32; 4])>,
}

impl Page {
    pub fn read(path: &Path) -> Self {
        let document = OpenDocument::open(path).expect("open the page");
        let chars = edit::page_chars(document.pdfium_document(), 0)
            .expect("page chars")
            .into_iter()
            .filter_map(|c| c.text.chars().next().map(|ch| (ch, c.bbox)))
            .collect();
        Self { chars }
    }

    pub fn text(&self) -> String {
        self.chars.iter().map(|(c, _)| *c).collect()
    }

    /// The page's words, in reading order, with the line breaks taken out.
    pub fn words(&self) -> Vec<String> {
        self.text()
            .split_whitespace()
            .map(std::string::ToString::to_string)
            .collect()
    }

    /// Every character of `needle`, in order.
    pub fn boxes(&self, needle: &str) -> Vec<[f32; 4]> {
        let (from, to) = self.range(needle);
        self.chars[from..to].iter().map(|(_, bbox)| *bbox).collect()
    }

    pub fn range(&self, needle: &str) -> (usize, usize) {
        let text = self.text();
        let at = text
            .find(needle)
            .unwrap_or_else(|| panic!("{needle:?} is not on the page: {text:?}"));
        let start = text[..at].chars().count();
        (start, start + needle.chars().count())
    }
}

/// The lowest box's bottom, so a line's baseline can be read back without trusting
/// anything the writer said.
pub fn baseline_of(boxes: &[[f32; 4]]) -> f32 {
    boxes.iter().map(|b| b[1]).fold(f32::MAX, f32::min)
}
