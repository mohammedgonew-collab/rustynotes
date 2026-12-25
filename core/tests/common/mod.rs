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
/// A second face, so a page can carry two runs of different type on one baseline.
pub const FACE_BOLD: &[u8] = include_bytes!("../../assets/LiberationSans-Bold.ttf");
/// A third face, so a sheet can carry three runs of different type on one baseline.
pub const SERIF: &[u8] = include_bytes!("../../assets/LiberationSerif-Regular.ttf");
pub const SIZE: i64 = 20;
/// The page's own line pitch.
pub const PITCH: f64 = 30.24;

/// Advances for the ASCII range, in thousandths of an em, read from the face itself so
/// the page's `/Widths` are the widths the reader will draw with.
pub fn widths() -> Vec<Object> {
    widths_of(FACE)
}

/// Advances for the ASCII range of a given face, in thousandths of an em.
pub fn widths_of(program: &[u8]) -> Vec<Object> {
    let face = ttf_parser::Face::parse(program, 0).expect("the bundled face parses");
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

/// Adds one embedded TrueType font to a document and returns its resource id.
pub fn add_face(doc: &mut Document, name: &str, program: &[u8]) -> lopdf::ObjectId {
    let program_id = doc.add_object(Stream::new(dictionary! {}, program.to_vec()));
    if let Ok(Object::Stream(stream)) = doc.get_object_mut(program_id) {
        let _ = stream.compress();
    }
    let descriptor_id = doc.add_object(dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => name,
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
    doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "TrueType",
        "BaseFont" => name,
        "Encoding" => "WinAnsiEncoding",
        "FirstChar" => 32,
        "LastChar" => 255,
        "Widths" => widths_of(program),
        "FontDescriptor" => descriptor_id,
        "ToUnicode" => to_unicode_id,
    })
}

/// A sheet whose one line is drawn by two runs: the first words in one face, the rest
/// in another, on the same baseline. That is the case a box that spans both runs has to
/// put back together.
pub fn build_two_run_page() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let regular = add_face(&mut doc, "LiberationSans", FACE);
    let bold = add_face(&mut doc, "LiberationSans-Bold", FACE_BOLD);

    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), SIZE.into()]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 72.into(), 700.into()]),
            Operation::new("Tj", vec![Object::string_literal("Enhance the")]),
            Operation::new("Tf", vec!["F2".into(), SIZE.into()]),
            /* The second run states its own place, as a typesetter's run does: a page
               that only changes the font mid-line leaves the reader to guess where the
               pen is, which is not what the files this feature serves look like. */
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 183.into(), 700.into()]),
            Operation::new("Tj", vec![Object::string_literal(" health")]),
            /* A line below, off to the right: the page's own pitch is measured from it,
               so the test does not have to assume one. */
            Operation::new("Tf", vec!["F1".into(), SIZE.into()]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 400.into(), Object::Real(700.0 - PITCH)]),
            Operation::new("Tj", vec![Object::string_literal("Reference")]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap_or_default()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => regular, "F2" => bold } },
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

/// One run on a sheet: which resource draws it, at what size and place, and its text.
pub struct Run {
    pub resource: &'static str,
    pub face: &'static str,
    pub program: &'static [u8],
    pub size: f64,
    pub x: f64,
    pub y: f64,
    pub text: &'static str,
}

/// A sheet built from a list of runs, each stating its own place, with a line below so
/// the page's pitch can be measured. Every resource the runs name is embedded.
pub fn build_runs_page(runs: &[Run]) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut fonts = lopdf::Dictionary::new();
    let mut seen: Vec<&str> = Vec::new();
    for run in runs {
        if seen.contains(&run.resource) {
            continue;
        }
        seen.push(run.resource);
        let id = add_face(&mut doc, run.face, run.program);
        fonts.set(run.resource, id);
    }
    let mut operations = vec![Operation::new("BT", vec![])];
    for run in runs {
        operations.push(Operation::new("Tf", vec![run.resource.into(), Object::Real(run.size)]));
        operations.push(Operation::new(
            "Tm",
            vec![
                1.into(),
                0.into(),
                0.into(),
                1.into(),
                Object::Real(run.x),
                Object::Real(run.y),
            ],
        ));
        operations.push(Operation::new("Tj", vec![Object::string_literal(run.text)]));
    }
    operations.push(Operation::new("ET", vec![]));
    let content = Content { operations };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap_or_default()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Resources" => dictionary! { "Font" => fonts },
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

/// The line below, off to the right, so the pitch is measured and not assumed.
pub fn reference_run() -> Run {
    Run { resource: "F1", face: "LiberationSans", program: FACE, size: 20.0, x: 400.0, y: 700.0 - PITCH, text: "Reference" }
}

/// The same line, placed by the caller so it cannot stand where an added line will go.
pub fn reference_at(x: f64) -> Run {
    Run { resource: "F1", face: "LiberationSans", program: FACE, size: 20.0, x, y: 700.0 - PITCH, text: "Reference" }
}
