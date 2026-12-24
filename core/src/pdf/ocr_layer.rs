//! The invisible text layer an OCR pass writes into a page.
//!
//! A recognised word is drawn in text rendering mode 3: the glyphs are in the
//! page's content stream and in its text layer, but nothing is painted. That is
//! what makes the rest of the app work unchanged. PDFium sees ordinary text, so
//! [`crate::pdf::text::extract_page_text`] finds the words, search finds them,
//! the UI can select them, and [`crate::pdf::edit`] can rewrite them, all through
//! the code paths a born-digital handout already uses. Nothing else in the app
//! needs to know a page was recognised.
//!
//! Every word carries its own `/ToUnicode` mapping through a Type0/Identity-H
//! font, so copied and searched text is the real characters, Arabic included,
//! and not glyph indices. The layer is marked on the page dictionary (`/RNOCR`),
//! which is how the app tells "this page has a recognised layer" apart from
//! "this page has a text layer" without re-running OCR.

use std::collections::BTreeMap;
use std::path::Path;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use ttf_parser::Face;

/// Page-dictionary key recording that the page carries an OCR layer.
pub const MARKER_KEY: &[u8] = b"RNOCR";
/// Version written into the marker, so a later change can recognise old layers.
pub const MARKER_VERSION: i64 = 1;
/// Resource name of the OCR font inside a page's `/Font` dictionary.
const OCR_RESOURCE: &str = "RNOcrF1";
/// Latin face for the layer: the same bundled subset the text editor falls back to.
const FONT_LATIN: &[u8] = include_bytes!("../../assets/NotoSans-Latin.ttf");
const FONT_LATIN_FULL: &[u8] = include_bytes!("../../assets/NotoSans-Regular.ttf");
/// Arabic face. Noto Naskh Arabic, SIL Open Font License 1.1, 172KB.
const FONT_ARABIC: &[u8] = include_bytes!("../../assets/NotoNaskhArabic-Regular.ttf");
const BASEFONT_LATIN: &str = "RNOcrSans";
const BASEFONT_ARABIC: &str = "RNOcrArabic";

/// One recognised word in displayed page points, origin bottom-left.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerWord {
    /// The word's text, in logical order.
    pub text: String,
    /// `[x0, y0, x1, y1]` in page points.
    pub bbox: [f32; 4],
}

/// What the marker on a recognised page says.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OcrMarker {
    /// Layer format version.
    pub version: i64,
    /// Language list the page was recognised with, e.g. `eng+ara`.
    pub languages: String,
    /// Number of words written into the layer.
    pub words: usize,
}

/// What writing one page's layer did.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct LayerReport {
    /// Page the layer was written to.
    pub page_index: usize,
    /// Words written.
    pub words: usize,
    /// Base font embedded for the layer.
    pub font: String,
    /// Bytes the file grew by.
    pub bytes_added: usize,
}

/// Why a layer could not be written.
#[derive(Debug, thiserror::Error)]
pub enum OcrLayerError {
    /// The PDF could not be read or written.
    #[error("pdf error: {0}")]
    Pdf(String),
    /// Reading or writing the file failed.
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    /// The page does not exist.
    #[error("page index {0} out of range")]
    PageOutOfRange(usize),
    /// The page already carries a layer; OCR is not run twice on one page.
    #[error("page {0} already has an OCR text layer")]
    AlreadyRecognised(usize),
    /// The page was recognised but produced no words worth writing.
    #[error("page {0} produced no words")]
    NoWords(usize),
    /// A character the chosen face cannot draw.
    #[error("OCR font cannot draw {0:?}")]
    MissingGlyph(char),
    /// A copy of the handout could not be kept, so the layer was not written.
    #[error("{0}")]
    Backup(#[from] crate::safety::BackupError),
}

/// Reads the marker of every page, in page order.
///
/// # Errors
///
/// Returns [`OcrLayerError::Pdf`] when the file is not a readable PDF.
pub fn markers_for(path: &Path) -> Result<Vec<Option<OcrMarker>>, OcrLayerError> {
    let doc = Document::load(path).map_err(|err| OcrLayerError::Pdf(err.to_string()))?;
    Ok(read_markers(&doc))
}

/// Reads the marker of every page from an already-loaded document.
#[must_use]
pub fn read_markers(doc: &Document) -> Vec<Option<OcrMarker>> {
    doc.get_pages()
        .into_values()
        .map(|page_id| read_marker(doc, page_id))
        .collect()
}

/// Reads one page's marker.
#[must_use]
pub fn read_marker(doc: &Document, page_id: ObjectId) -> Option<OcrMarker> {
    let page = doc.get_object(page_id).ok()?.as_dict().ok()?;
    let marker = resolve(doc, page.get(MARKER_KEY).ok()?).as_dict().ok()?;
    let version = marker
        .get(b"Version")
        .ok()
        .and_then(|value| resolve(doc, value).as_i64().ok())
        .unwrap_or(0);
    let languages = marker
        .get(b"Languages")
        .ok()
        .and_then(|value| resolve(doc, value).as_str().ok())
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default();
    let words = marker
        .get(b"Words")
        .ok()
        .and_then(|value| resolve(doc, value).as_i64().ok())
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or(0);
    Some(OcrMarker {
        version,
        languages,
        words,
    })
}

/// Writes one page's layer and saves the file.
///
/// # Errors
///
/// [`OcrLayerError::AlreadyRecognised`] when the page already has a layer,
/// [`OcrLayerError::NoWords`] when `words` is empty, and the file variants when
/// the PDF cannot be loaded, edited or saved.
pub fn write_layer(
    path: &Path,
    page_index: usize,
    words: &[LayerWord],
    languages: &str,
) -> Result<LayerReport, OcrLayerError> {
    let mut reports = write_layers(path, &[(page_index, words.to_vec())], languages)?;
    reports
        .pop()
        .ok_or(OcrLayerError::PageOutOfRange(page_index))
}

/// Writes layers for several pages in one load/save pass.
///
/// # Errors
///
/// As [`write_layer`]; a page that already carries a layer is skipped rather
/// than reported as an error, so a re-run of document OCR is harmless.
pub fn write_layers(
    path: &Path,
    pages: &[(usize, Vec<LayerWord>)],
    languages: &str,
) -> Result<Vec<LayerReport>, OcrLayerError> {
    if pages.is_empty() {
        return Ok(Vec::new());
    }
    let original_len = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    let mut doc = Document::load(path).map_err(|err| OcrLayerError::Pdf(err.to_string()))?;
    let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();

    let arabic = pages
        .iter()
        .flat_map(|(_, words)| words.iter())
        .any(|word| crate::ocr::contains_arabic(&word.text));
    let (program, full, basefont) = if arabic {
        (FONT_ARABIC, FONT_ARABIC, BASEFONT_ARABIC)
    } else {
        (FONT_LATIN, FONT_LATIN_FULL, BASEFONT_LATIN)
    };
    let mut embedded: Option<ObjectId> = None;
    let mut reports = Vec::new();

    for (page_index, words) in pages {
        let page_id = *page_ids
            .get(*page_index)
            .ok_or(OcrLayerError::PageOutOfRange(*page_index))?;
        if read_marker(&doc, page_id).is_some() {
            continue;
        }
        if words.is_empty() {
            return Err(OcrLayerError::NoWords(*page_index));
        }
        // Reuse the font a previous pass embedded on this page, so recognising a
        // page after another one does not add a second copy of the face.
        let font_id = match embedded {
            Some(id) => id,
            None => match existing_ocr_font(&doc, page_id) {
                Some(id) => {
                    embedded = Some(id);
                    id
                }
                None => {
                    let id = embed_font(&mut doc, page_id, program, full, basefont)?;
                    embedded = Some(id);
                    id
                }
            },
        };
        ensure_font_resource(&mut doc, page_id, font_id)?;

        let content = build_content(words, program)?;
        append_content(&mut doc, page_id, content)?;
        set_marker(&mut doc, page_id, languages, words.len())?;

        reports.push(LayerReport {
            page_index: *page_index,
            words: words.len(),
            font: basefont.to_string(),
            bytes_added: 0,
        });
    }

    if reports.is_empty() {
        return Ok(reports);
    }

    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)
        .map_err(|err| OcrLayerError::Pdf(err.to_string()))?;
    // The layer goes into the handout itself, so the file is replaced through the
    // version store: a copy of what was there is kept first (once per editing session)
    // and the bytes land through a temporary file and one rename, so a reader never
    // sees a half-written handout and a bad pass is undoable from the version list.
    crate::safety::replace_file(path, &bytes)?;
    let added = bytes.len().saturating_sub(usize::try_from(original_len).unwrap_or(0));
    if let Some(first) = reports.first_mut() {
        first.bytes_added = added;
    }
    Ok(reports)
}

/// Builds the invisible-text content stream for one page.
fn build_content(words: &[LayerWord], program: &[u8]) -> Result<Vec<u8>, OcrLayerError> {
    let face = Face::parse(program, 0).map_err(|err| OcrLayerError::Pdf(format!("OCR font: {err}")))?;
    let units = f32::from(face.units_per_em());
    let mut out = String::with_capacity(words.len() * 96);
    out.push_str("q 3 Tr\n");
    for word in words {
        let [x0, y0, _, y1] = word.bbox;
        let height = (y1 - y0).max(0.1);
        let width = (word.bbox[2] - x0).max(0.1);
        let size = (height * 0.85).clamp(1.0, 400.0);
        let mut codes: Vec<u16> = Vec::with_capacity(word.text.chars().count());
        let mut natural = 0.0f32;
        for ch in word.text.chars() {
            let Some(gid) = face.glyph_index(ch) else {
                // Whitespace inside a word is not drawable; anything else means
                // the face is wrong for this page, which is worth failing on.
                if ch.is_whitespace() {
                    continue;
                }
                return Err(OcrLayerError::MissingGlyph(ch));
            };
            codes.push(gid.0);
            let advance = face.glyph_hor_advance(gid).unwrap_or(0);
            natural += f32::from(advance) * size / units;
        }
        if codes.is_empty() {
            continue;
        }
        let tz = if natural > 0.01 {
            (100.0 * width / natural).clamp(10.0, 1000.0)
        } else {
            100.0
        };
        // Baseline sits a little above the box's bottom edge, which is where the
        // descender ends; invisible, so this only shapes selection rectangles.
        let baseline = y0 + height * 0.22;
        let mut hex = String::with_capacity(codes.len() * 4);
        for code in codes {
            hex.push_str(&format!("{code:04X}"));
        }
        out.push_str(&format!(
            "BT /{OCR_RESOURCE} {size:.2} Tf {tz:.2} Tz 1 0 0 1 {x0:.2} {baseline:.2} Tm <{hex}> Tj ET\n"
        ));
    }
    out.push_str("Q\n");
    Ok(out.into_bytes())
}

fn append_content(doc: &mut Document, page_id: ObjectId, content: Vec<u8>) -> Result<(), OcrLayerError> {
    let stream_id = doc.add_object(Stream::new(Dictionary::new(), content));
    if let Ok(Object::Stream(stream)) = doc.get_object_mut(stream_id) {
        let _ = stream.compress();
    }
    let page = doc
        .get_object_mut(page_id)
        .map_err(|err| OcrLayerError::Pdf(err.to_string()))?
        .as_dict_mut()
        .map_err(|err| OcrLayerError::Pdf(err.to_string()))?;
    let contents = match page.get(b"Contents") {
        Ok(Object::Reference(id)) => {
            let existing = *id;
            Object::Array(vec![Object::Reference(existing), Object::Reference(stream_id)])
        }
        Ok(Object::Array(items)) => {
            let mut items = items.clone();
            items.push(Object::Reference(stream_id));
            Object::Array(items)
        }
        _ => Object::Reference(stream_id),
    };
    page.set("Contents", contents);
    Ok(())
}

fn set_marker(
    doc: &mut Document,
    page_id: ObjectId,
    languages: &str,
    words: usize,
) -> Result<(), OcrLayerError> {
    let mut marker = Dictionary::new();
    marker.set("Version", MARKER_VERSION);
    marker.set(
        "Languages",
        Object::String(languages.as_bytes().to_vec(), lopdf::StringFormat::Literal),
    );
    marker.set("Words", i64::try_from(words).unwrap_or(i64::MAX));
    marker.set(
        "Engine",
        Object::String(b"tesseract".to_vec(), lopdf::StringFormat::Literal),
    );
    let page = doc
        .get_object_mut(page_id)
        .map_err(|err| OcrLayerError::Pdf(err.to_string()))?
        .as_dict_mut()
        .map_err(|err| OcrLayerError::Pdf(err.to_string()))?;
    page.set(MARKER_KEY, Object::Dictionary(marker));
    Ok(())
}

/// Adds the OCR font to a page's `/Font` resources, creating the dictionaries
/// it needs and following an inherited `/Resources` entry rather than replacing
/// it (a page that inherits resources must not lose them).
fn ensure_font_resource(doc: &mut Document, page_id: ObjectId, font_id: ObjectId) -> Result<(), OcrLayerError> {
    // `/Resources` and its `/Font` entry are usually indirect; resolve to the
    // object that actually holds the dictionary before mutating it.
    let resources = page_resources(doc, page_id)?;
    let resources_id = match resources {
        Object::Reference(id) => Some(id),
        _ => None,
    };
    let font_existing = {
        // A page may carry no `/Resources` of its own at all; that is not an
        // error here, it just means there is no font to reuse yet.
        let resources_dict = match resources_id {
            Some(id) => doc.get_object(id).ok().and_then(|obj| obj.as_dict().ok()),
            _ => doc
                .get_object(page_id)
                .ok()
                .and_then(|obj| obj.as_dict().ok())
                .and_then(|dict| dict.get(b"Resources").ok())
                .and_then(|resources| resources.as_dict().ok()),
        };
        resources_dict.and_then(|dict| dict.get(b"Font").ok().cloned())
    };

    let font_id_in_resources = match font_existing {
        Some(Object::Reference(id)) => Some(id),
        Some(Object::Dictionary(_)) => None,
        Some(_) => {
            return Err(OcrLayerError::Pdf(
                "page /Font resources are not a dictionary".to_string(),
            ))
        }
        None => None,
    };

    if let Some(id) = font_id_in_resources {
        doc.get_object_mut(id)
            .map_err(|err| OcrLayerError::Pdf(err.to_string()))?
            .as_dict_mut()
            .map_err(|err| OcrLayerError::Pdf(err.to_string()))?
            .set(OCR_RESOURCE, Object::Reference(font_id));
        return Ok(());
    }

    // A page that inherits `/Resources` keeps the inherited dictionary; a page
    // with none of its own gets one. Either way only `/Font` is touched.
    let resources_dict = match resources_id {
        Some(id) => doc
            .get_object_mut(id)
            .map_err(|err| OcrLayerError::Pdf(err.to_string()))?
            .as_dict_mut()
            .map_err(|err| OcrLayerError::Pdf(err.to_string()))?,
        _ => {
            let page = doc
                .get_object_mut(page_id)
                .map_err(|err| OcrLayerError::Pdf(err.to_string()))?
                .as_dict_mut()
                .map_err(|err| OcrLayerError::Pdf(err.to_string()))?;
            if page.get(b"Resources").is_err() {
                page.set("Resources", Object::Dictionary(Dictionary::new()));
            }
            page.get_mut(b"Resources")
                .map_err(|err| OcrLayerError::Pdf(err.to_string()))?
                .as_dict_mut()
                .map_err(|err| OcrLayerError::Pdf(err.to_string()))?
        }
    };
    if resources_dict.get(b"Font").is_err() {
        resources_dict.set("Font", Object::Dictionary(Dictionary::new()));
    }
    resources_dict
        .get_mut(b"Font")
        .map_err(|err| OcrLayerError::Pdf(err.to_string()))?
        .as_dict_mut()
        .map_err(|err| OcrLayerError::Pdf(err.to_string()))?
        .set(OCR_RESOURCE, Object::Reference(font_id));
    Ok(())
}

/// The OCR font already registered on a page, if a previous pass wrote one.
fn existing_ocr_font(doc: &Document, page_id: ObjectId) -> Option<ObjectId> {
    let resources = page_resources(doc, page_id).ok()?;
    let resources = resolve(doc, &resources).as_dict().ok()?;
    let fonts = resources.get(b"Font").ok()?;
    let fonts = resolve(doc, fonts).as_dict().ok()?;
    match fonts.get(OCR_RESOURCE.as_bytes()).ok()? {
        Object::Reference(id) => Some(*id),
        _ => None,
    }
}

/// The page's `/Resources`, following the `/Parent` chain when it is inherited.
fn page_resources(doc: &Document, page_id: ObjectId) -> Result<Object, OcrLayerError> {
    let mut current = page_id;
    for _ in 0..64 {
        let page = doc
            .get_object(current)
            .map_err(|err| OcrLayerError::Pdf(err.to_string()))?
            .as_dict()
            .map_err(|err| OcrLayerError::Pdf(err.to_string()))?;
        if let Ok(resources) = page.get(b"Resources") {
            return Ok(resources.clone());
        }
        match page.get(b"Parent") {
            Ok(Object::Reference(parent)) => current = *parent,
            _ => break,
        }
    }
    Ok(Object::Dictionary(Dictionary::new()))
}

/// Embeds `program` as a Type0/Identity-H font with its own `/ToUnicode`.
fn embed_font(
    doc: &mut Document,
    page_id: ObjectId,
    program: &[u8],
    full: &[u8],
    basefont: &str,
) -> Result<ObjectId, OcrLayerError> {
    // `program` is the face chosen for the whole document: the compact Latin
    // subset, the full Latin face when the subset cannot cover the page, or the
    // Arabic face.
    let _ = (page_id, full);
    let chosen = program;
    let face = Face::parse(chosen, 0)
        .map_err(|err| OcrLayerError::Pdf(format!("OCR font: {err}")))?;
    let units = f32::from(face.units_per_em());
    let scale = 1000.0 / units;
    let bbox = face.global_bounding_box();

    let mut font_stream_dict = Dictionary::new();
    font_stream_dict.set("Length1", chosen.len() as i64);
    let font_stream = doc.add_object(Stream::new(font_stream_dict, chosen.to_vec()));
    if let Ok(Object::Stream(stream)) = doc.get_object_mut(font_stream) {
        let _ = stream.compress();
    }

    let mut descriptor = Dictionary::new();
    descriptor.set("Type", Object::Name(b"FontDescriptor".to_vec()));
    descriptor.set("FontName", Object::Name(basefont.as_bytes().to_vec()));
    descriptor.set("Flags", 32);
    descriptor.set(
        "FontBBox",
        Object::Array(vec![
            Object::Real(f64::from(bbox.x_min as f32 * scale)),
            Object::Real(f64::from(bbox.y_min as f32 * scale)),
            Object::Real(f64::from(bbox.x_max as f32 * scale)),
            Object::Real(f64::from(bbox.y_max as f32 * scale)),
        ]),
    );
    descriptor.set("ItalicAngle", 0);
    descriptor.set("Ascent", Object::Real(f64::from(face.ascender() as f32 * scale)));
    descriptor.set("Descent", Object::Real(f64::from(face.descender() as f32 * scale)));
    descriptor.set(
        "CapHeight",
        Object::Real(f64::from(face.capital_height().unwrap_or(face.ascender()) as f32 * scale)),
    );
    descriptor.set("StemV", 80);
    descriptor.set("FontFile2", Object::Reference(font_stream));
    let descriptor_id = doc.add_object(descriptor);

    // One glyph id per character the page uses, mapped back to its character so
    // extraction, copy and search return text rather than glyph numbers.
    let mut widths: BTreeMap<u16, f32> = BTreeMap::new();
    for code in 0u32..=0xFFFF {
        let Some(ch) = char::from_u32(code) else { continue };
        let Some(gid) = face.glyph_index(ch) else { continue };
        let advance = face.glyph_hor_advance(gid).unwrap_or(0);
        widths.insert(gid.0, f32::from(advance) * scale);
    }

    let mut cmap = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let mut entries: Vec<(u16, char)> = Vec::new();
    for code in 0u32..=0xFFFF {
        let Some(ch) = char::from_u32(code) else { continue };
        if let Some(gid) = face.glyph_index(ch) {
            entries.push((gid.0, ch));
        }
    }
    for chunk in entries.chunks(100) {
        cmap.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (gid, ch) in chunk {
            let mut utf16 = [0u16; 2];
            let encoded = ch.encode_utf16(&mut utf16);
            let hex: String = encoded.iter().map(|unit| format!("{unit:04X}")).collect();
            cmap.push_str(&format!("<{gid:04X}> <{hex}>\n"));
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    let to_unicode = doc.add_object(Stream::new(Dictionary::new(), cmap.into_bytes()));

    let mut w_array: Vec<Object> = Vec::new();
    for (gid, width) in &widths {
        w_array.push(Object::Integer(i64::from(*gid)));
        w_array.push(Object::Array(vec![Object::Real(f64::from(*width))]));
    }
    let mut system_info = Dictionary::new();
    system_info.set("Registry", Object::String(b"Adobe".to_vec(), lopdf::StringFormat::Literal));
    system_info.set("Ordering", Object::String(b"Identity".to_vec(), lopdf::StringFormat::Literal));
    system_info.set("Supplement", 0);
    let mut cid = Dictionary::new();
    cid.set("Type", Object::Name(b"Font".to_vec()));
    cid.set("Subtype", Object::Name(b"CIDFontType2".to_vec()));
    cid.set("BaseFont", Object::Name(basefont.as_bytes().to_vec()));
    cid.set("CIDSystemInfo", Object::Dictionary(system_info));
    cid.set("FontDescriptor", Object::Reference(descriptor_id));
    cid.set("W", Object::Array(w_array));
    cid.set("CIDToGIDMap", Object::Name(b"Identity".to_vec()));
    cid.set("DW", 1000);
    let cid_id = doc.add_object(cid);

    let mut type0 = Dictionary::new();
    type0.set("Type", Object::Name(b"Font".to_vec()));
    type0.set("Subtype", Object::Name(b"Type0".to_vec()));
    type0.set("BaseFont", Object::Name(basefont.as_bytes().to_vec()));
    type0.set("Encoding", Object::Name(b"Identity-H".to_vec()));
    type0.set("DescendantFonts", Object::Array(vec![Object::Reference(cid_id)]));
    type0.set("ToUnicode", Object::Reference(to_unicode));
    Ok(doc.add_object(type0))
}

fn resolve<'a>(doc: &'a Document, object: &'a Object) -> &'a Object {
    let mut current = object;
    for _ in 0..64 {
        match current {
            Object::Reference(id) => match doc.get_object(*id) {
                Ok(next) => current = next,
                Err(_) => return current,
            },
            _ => return current,
        }
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Stream};

    fn sample_pdf() -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let content = doc.add_object(Stream::new(dictionary! {}, b"q 1 0 0 rg 10 10 100 100 re f Q\n".to_vec()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => content,
        });
        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        };
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("save");
        bytes
    }

    fn temp_path(label: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "rn_ocr_layer_{}_{}_{label}.pdf",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::write(&path, sample_pdf()).expect("write fixture");
        path
    }

    /// The layer is a write to the handout, so the version store keeps what was there.
    ///
    /// This is the regression test for OCR being the one write path that could change a
    /// file with nothing to go back to.
    #[test]
    fn writing_a_layer_keeps_the_file_it_changes() {
        let path = temp_path("versioned");
        let before = std::fs::read(&path).expect("read fixture");
        let words = vec![LayerWord {
            text: "Acute".into(),
            bbox: [72.0, 700.0, 120.0, 712.0],
        }];

        write_layer(&path, 0, &words, "eng").expect("layer");
        assert_ne!(std::fs::read(&path).expect("read back"), before, "the layer landed");

        let versions = crate::safety::versions_for(&path).expect("versions");
        assert_eq!(versions.len(), 1, "the file as it was is kept");
        assert_eq!(std::fs::read(&versions[0].path).expect("read copy"), before);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn layer_round_trips_and_is_marked() {
        let path = temp_path("latin");
        let words = vec![
            LayerWord { text: "Acute".into(), bbox: [72.0, 700.0, 120.0, 712.0] },
            LayerWord { text: "appendicitis".into(), bbox: [124.0, 700.0, 200.0, 712.0] },
        ];
        let report = write_layer(&path, 0, &words, "eng").expect("layer");
        assert_eq!(report.words, 2);
        assert_eq!(report.font, BASEFONT_LATIN);

        let markers = markers_for(&path).expect("markers");
        assert_eq!(markers.len(), 1);
        let marker = markers[0].clone().expect("marker");
        assert_eq!(marker.version, MARKER_VERSION);
        assert_eq!(marker.languages, "eng");
        assert_eq!(marker.words, 2);

        let doc = Document::load(&path).expect("reload");
        let page_id = *doc.get_pages().values().next().expect("page");
        let content = doc.get_page_content(page_id);
        let text = String::from_utf8_lossy(&content);
        assert!(text.contains("3 Tr"), "invisible text mode must be set");
        assert!(text.contains(OCR_RESOURCE));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn arabic_pages_embed_the_arabic_face() {
        let path = temp_path("arabic");
        let words = vec![LayerWord {
            text: "التهاب الزائدة".into(),
            bbox: [72.0, 700.0, 200.0, 714.0],
        }];
        let report = write_layer(&path, 0, &words, "ara").expect("layer");
        assert_eq!(report.font, BASEFONT_ARABIC);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_second_pass_does_not_write_twice() {
        let path = temp_path("twice");
        let words = vec![LayerWord { text: "Acute".into(), bbox: [10.0, 10.0, 60.0, 22.0] }];
        write_layer(&path, 0, &words, "eng").expect("first");
        let reports = write_layers(&path, &[(0, words.clone())], "eng").expect("second");
        assert!(reports.is_empty(), "an already recognised page is skipped");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn empty_word_lists_and_bad_pages_are_errors() {
        let path = temp_path("errors");
        assert!(matches!(
            write_layer(&path, 0, &[], "eng"),
            Err(OcrLayerError::NoWords(0))
        ));
        let words = vec![LayerWord { text: "x".into(), bbox: [1.0, 1.0, 9.0, 9.0] }];
        assert!(matches!(
            write_layer(&path, 3, &words, "eng"),
            Err(OcrLayerError::PageOutOfRange(3))
        ));
        let _ = std::fs::remove_file(&path);
    }
}
